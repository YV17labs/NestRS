//! Covers `RowJudge` against the server: a reply shows a row where its caller may read it, whatever
//! found it.

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::future::poll_fn;
use std::sync::Arc;

use futures_util::future::Either;
use nest_rs_authz::__private::{RowJudge, RowRules, install_ability};
use nest_rs_authz::{Create, Delete, Manage, Read, Update, with_ability};
use nest_rs_core::__private::as_pushed;
use nest_rs_core::{Continuation, RequestContinuation, TaskContext};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{DatabasePool, Entity, InstalledSavepoint};
use nest_rs_database::{
    ExecutorScope, TransactionPolicy, UnitSpec, after_commit, atomic, current_unit_of_work,
    run_unit,
};
use nest_rs_orm::__private::{Insertion, Repo, RepoError, Upsertion};
use nest_rs_orm_macros::condition;
use nest_rs_testing::LogCapture;
use tokio::sync::{Notify, oneshot};

use crate::BLOG;
use crate::blog::{
    Author, Comment, For, NewPost, Post, PostStatus, REQUEST, Vote, ability, unit, unit_under,
};
use crate::lab::{Lab, run};
use crate::repo_chunks::WAITS_FOR_A_LOCK;

/// Whether a reply shows `row` at all to the caller running this.
fn shown<E: Entity>(row: &E) -> bool {
    let key = E::info().columns[E::info().key[0]].name;
    RowJudge::installed()
        .judge(row)
        .shows(E::info(), key.field())
}

/// Check that of the live rows of either org a reply shows those a read finds and no other, pushed or
/// not.
async fn compared<E>(of: &str, id: fn(&E) -> i64) -> Result<(), RepoError>
where
    E: Entity + Debug,
{
    let every = Repo::<E>::unscoped().limit(None).all().await?;
    let found = Repo::<E>::scoped(Read).limit(None).all().await?;
    let found: BTreeSet<i64> = found.iter().map(id).collect();
    for row in &every {
        let found = found.contains(&id(row));
        let said = (shown(row), as_pushed(|| shown(row)));
        assert_eq!(said, (found, found), "{of}: {row:?}");
    }
    Ok(())
}

type Rules = fn(&mut RowRules<'_>);

/// What no row says of its own.
fn by_a_relation(rules: &mut RowRules<'_>) {
    let mut org = rules.tenant(1);
    org.can(Read, Author);
    org.can(Read, Post)
        .when(Post::author.has(Author::banned.eq(false)));
    org.can(Read, Comment)
        .when(Comment::post.has(Post::author_id.ne(1)));
}

/// What people may read, by rules a row decides alone and by rules it does not.
const POLICIES: &[(&str, Rules)] = &[
    ("nothing", |_| {}),
    ("everything", |rules| {
        rules.can(Read, (Author, Post, Comment))
    }),
    ("their org", |rules| {
        rules.tenant(1).can(Manage, (Author, Post, Comment));
    }),
    ("two grants and a denial", |rules| {
        rules.tenant(1).can(Read, (Author, Post, Comment));
        rules.can(Read, Post).when(Post::author_id.eq(3));
        // It drops those of no one too, which it leaves unknown.
        rules.cannot(Manage, Post).when(Post::author_id.eq(5));
    }),
    ("lists and nulls", |rules| {
        rules
            .can(Read, Post)
            .when(Post::author_id.is_in([1, 3]) | Post::author_id.is_null() | Post::id.gt(240));
        rules.can(Read, Author).when(!Author::id.is_in([1, 2]));
        let answers = Comment::reply_to.not_in(Vec::<i64>::new()) & Comment::post_id.lte(200);
        rules.can(Read, Comment).when(answers);
        rules.cannot(Read, Author).when(Author::banned.eq(true));
        rules
            .cannot(Read, Post)
            .when(Post::status.ne(PostStatus::Draft));
    }),
    ("a relation", by_a_relation),
    ("a denial by a relation", |rules| {
        rules.can(Read, (Author, Post, Comment));
        rules
            .cannot(Read, Post)
            .when(Post::author.has(Author::banned.eq(true)));
        rules.cannot(Read, Author).when(Author::posts.exists());
    }),
    ("a select", |rules| {
        let banned = Repo::<Author>::unscoped().filter(Author::banned.eq(true));
        rules.can(Read, (Author, Comment));
        rules
            .can(Read, Post)
            .when(Post::author_id.not_in(banned.select(Author::id)));
    }),
    ("a text and an order of texts", |rules| {
        rules
            .can(Read, Post)
            .when(condition!("{Post::id} % 20 = 0"));
        rules.can(Read, Post).when(Post::author_id.eq(1));
        rules.can(Read, Author).when(Author::name.gt("b"));
        rules
            .can(Read, Comment)
            .when(Comment::body.starts_with("s"));
    }),
];

#[tokio::test]
async fn a_judgement_is_what_the_filter_says() {
    let lab = Lab::holding(BLOG).await;
    for &(of, rules) in POLICIES {
        let every = || async {
            compared::<Author>(of, |it| it.id).await?;
            compared::<Post>(of, |it| it.id).await?;
            compared::<Comment>(of, |it| it.id).await
        };
        // Alone, then held to a second policy beside it.
        let read = unit(lab.pool(), For::Caller(ability(rules)), async {
            every().await?;
            with_ability(Arc::new(ability(by_a_relation)), every()).await
        });
        read.await.expect("the rows of either org");
    }
}

/// One of org 1, who changes any of its posts and reads those of an author no one banned, which no
/// post says of its own.
const BANNED: &[(&str, Rules)] = &[
    ("a grant", |rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Author, Comment));
        org.can((Create, Update, Delete), Post);
        org.can(Read, Post)
            .when(Post::author.has(Author::banned.eq(false)));
    }),
    ("a denial", |rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Author, Comment));
        org.can((Create, Read, Update, Delete), Post);
        rules
            .cannot(Read, Post)
            .when(Post::author.has(Author::banned.eq(true)));
    }),
];

/// Each way they come to hold a post, and what a reply then says of it: where it is of author 1, whom no
/// one banned, and where it is of author 5, whom someone did. Those that answer none find it by what
/// its caller may not read.
const WAYS: &[(&str, [&[bool]; 2])] = &[
    ("found by its author", [&[true], &[]]),
    ("joined", [&[true], &[]]),
    ("beside its author", [&[true], &[]]),
    ("loaded", [&[true], &[]]),
    ("united", [&[true, true], &[]]),
    ("united with another's", [&[true; 3], &[false; 2]]),
    ("found by its key", [&[true], &[false]]),
    ("found deleted", [&[true], &[false]]),
    ("locked", [&[true], &[false]]),
    ("locked to be read", [&[true], &[]]),
    ("locked deleted", [&[true], &[false]]),
    ("in chunks", [&[true], &[false]]),
    ("updated", [&[true], &[false]]),
    ("given to them", [&[true], &[false]]),
    ("restored", [&[true], &[false]]),
    ("restored live", [&[true], &[false]]),
    ("inserted", [&[true], &[false]]),
    ("inserted beside others", [&[true], &[false]]),
    ("met", [&[true], &[]]),
    ("met beside others", [&[true], &[]]),
    ("met and updated", [&[true], &[]]),
    ("met and updated beside others", [&[true], &[]]),
    ("met and given to them", [&[], &[false]]),
    ("met and given to them beside others", [&[], &[false]]),
];

/// The posts of `author` they hold by `way`: `other` is the one of author 5 where this is 1, and of 1
/// where this is 5.
async fn held(way: &str, author: i64) -> Result<Vec<Post>, RepoError> {
    let (live, deleted, other) = (100 + 10 * author, 101 + 10 * author, 160 - 10 * author);
    let new = |id| NewPost {
        slug: format!("p{id}"),
        title: "New".into(),
    };
    let one = |id| Repo::insert(new(id)).set(Post::author_id, author);
    let many = |id| Repo::insert_many([new(id)]).set(Post::author_id, author);
    let to_change = || Repo::<Post>::scoped(Update);
    let authors = || Repo::<Author>::scoped(Read).filter(Author::id.eq(author));
    let held = match way {
        "found by its author" => return to_change().filter(Post::author_id.eq(author)).all().await,
        "joined" => {
            let said = Repo::<Comment>::scoped(Read).filter(Comment::post_id.eq(live));
            let said = said.with(Comment::post).one().await?;
            said.and_then(|(_, post)| post)
        }
        "beside its author" => {
            let beside = authors().with(Author::posts).one().await?;
            return Ok(beside.expect("one of the org").1);
        }
        "loaded" => {
            let loaded = Repo::load(authors().all().await?, Author::posts).await?;
            return Ok(loaded.into_iter().flat_map(|(_, posts)| posts).collect());
        }
        "united" => {
            let read = || Repo::<Post>::scoped(Read).filter(Post::id.eq(live));
            return read().union_all(read()).all().await;
        }
        "united with another's" => {
            let everyones = Repo::<Post>::unscoped().filter(Post::id.eq(live));
            let read = Repo::<Post>::scoped(Read).filter(Post::id.eq(live));
            let united = read.union_all(to_change().filter(Post::id.eq(live)));
            return united.union_all(everyones).all().await;
        }
        "found by its key" => to_change().find_by_id(live).await?,
        "found deleted" => Repo::with_tombstones(Update).find_by_id(deleted).await?,
        "locked" => to_change().for_update().find_by_id(live).await?,
        "locked to be read" => {
            let to_read = Repo::<Post>::scoped(Read).for_update();
            to_read.find_by_id(live).await?
        }
        "locked deleted" => {
            let every = Repo::with_tombstones(Update).for_update();
            every.find_by_id(deleted).await?
        }
        "in chunks" => {
            let mut chunks = to_change().filter(Post::id.eq(live)).chunks(1);
            return Ok(chunks.next().await?.expect("one"));
        }
        "updated" => Some(Repo::update(live).set(Post::title, "New").await?),
        "given to them" => Some(Repo::update(other).set(Post::author_id, author).await?),
        "restored" => Some(Repo::restore(deleted).await?),
        "restored live" => Some(Repo::restore(live).await?),
        "inserted" => Some(one(0).await?),
        "inserted beside others" => return many(0).await,
        "met" => existing(one(live).or_existing(Post::slug).await?),
        "met beside others" => existing(many(live).or_existing(Post::slug).await?.remove(0)),
        "met and updated" => updated(one(live).or_update(Post::slug).await?),
        "met and updated beside others" => {
            updated(many(live).or_update(Post::slug).await?.remove(0))
        }
        "met and given to them" => {
            let given = one(other).or_update(Post::slug);
            updated(given.set(Post::author_id, author).await?)
        }
        "met and given to them beside others" => {
            let given = many(other).or_update(Post::slug);
            updated(given.set(Post::author_id, author).await?.remove(0))
        }
        other => panic!("a way: {other}"),
    };
    Ok(Vec::from_iter(held))
}

fn existing(met: Insertion<Post>) -> Option<Post> {
    match met {
        Insertion::Existing(post) => Some(post),
        Insertion::New(_) => None,
    }
}

fn updated(met: Upsertion<Post>) -> Option<Post> {
    match met {
        Upsertion::Updated(post) => Some(post),
        Upsertion::New(_) => None,
    }
}

/// What a unit under `rules` says of each post of `author` it comes to hold by `way`, undone after.
async fn said(pool: DatabasePool, rules: Rules, way: &str, author: i64) -> Vec<bool> {
    let mut said = Vec::new();
    let undone = unit(pool, For::Caller(ability(rules)), async {
        said.extend(held(way, author).await?.iter().map(shown));
        Err::<(), _>(RepoError::NotFound)
    });
    undone.await.expect_err("nothing is kept");
    said
}

/// How many statements asked again who may read the posts of another.
fn asked_again(logs: &LogCapture) -> usize {
    let sent = logs.find(ORM, "statement");
    let texts = sent.iter().filter_map(|line| line.field("text"));
    let again = |text: &String| text.starts_with("SELECT t1.\"id\" FROM \"post\"");
    texts.filter(again).count()
}

#[tokio::test]
async fn a_row_is_shown_where_its_caller_may_read_it_whatever_found_it() {
    let lab = Lab::holding(BLOG).await;
    let logs = LogCapture::install();
    for (of, rules) in BANNED {
        for (way, shows) in WAYS {
            for (author, shows) in [1, 5].into_iter().zip(shows) {
                let said = said(lab.pool(), *rules, way, author).await;
                assert_eq!(said, *shows, "{of}: {way}, of {author}");
            }
        }
    }
    let again = asked_again(&logs);
    assert_eq!(again, 0, "a statement says it of the rows no other changed");
}

/// Another transaction, which writes the posts of both authors, bans author 1 and pardons author 5.
const MEANWHILE: &str = "\
BEGIN; UPDATE post SET title = 'Written since' WHERE id IN (110, 111, 150, 151);
UPDATE author SET banned = (id = 1)";

/// The ways that wait for a post it holds, and whether a statement asks again who may read it: one that
/// is read once it is restored is read as it stands.
const WAITS: &[(&str, &[i64], usize)] = &[
    ("locked", &[1, 5], 1),
    ("locked to be read", &[1], 1),
    ("locked deleted", &[1, 5], 1),
    ("updated", &[1, 5], 1),
    ("given to them", &[1, 5], 1),
    ("restored", &[1, 5], 0),
    ("met and updated", &[1], 1),
    ("met and updated beside others", &[1], 1),
    ("met and given to them", &[5], 1),
    ("met and given to them beside others", &[5], 1),
];

/// What `waits` answers, for what another transaction `writes` to be committed.
async fn once_written<T>(lab: &mut Lab, writes: &str, waits: impl Future<Output = T>) -> T {
    let mut other = lab.session().await;
    run(&mut other, writes).await;
    let commits = async {
        lab.until_true(WAITS_FOR_A_LOCK).await;
        run(&mut other, "COMMIT").await;
    };
    tokio::join!(waits, commits).0
}

/// What [`said`] is of a post that waits for [`MEANWHILE`].
async fn said_since(lab: &mut Lab, rules: Rules, way: &str, author: i64) -> Vec<bool> {
    lab.execute("UPDATE author SET banned = (id = 5)").await;
    let said = said(lab.pool(), rules, way, author);
    once_written(lab, MEANWHILE, said).await
}

/// Its statement read the other tables as they were before it waited.
#[tokio::test]
async fn a_row_that_was_waited_for_is_shown_where_its_caller_may_read_it_since() {
    let mut lab = Lab::holding(BLOG).await;
    let logs = LogCapture::install();
    for (of, rules) in BANNED {
        for (way, authors, asks) in WAITS {
            for author in *authors {
                let before = asked_again(&logs);
                let said = said_since(&mut lab, *rules, way, *author).await;
                assert_eq!(said, [*author == 5], "{of}: {way}, of {author}");
                let asked = asked_again(&logs) - before;
                assert_eq!(asked, *asks, "{of}: {way}, of {author}");
            }
        }
    }
}

/// Two of one post, whose authors are the rest of their keys.
#[tokio::test]
async fn a_row_that_was_waited_for_is_asked_again_by_its_whole_key() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("INSERT INTO vote VALUES (110, 1), (110, 3)")
        .await;
    let rules: Rules = |rules| {
        rules.can(Update, Vote);
        rules
            .can(Read, Vote)
            .when(Vote::author.has(Author::banned.eq(false)));
    };
    let votes = unit(lab.pool(), For::Caller(ability(rules)), async {
        let votes = Repo::<Vote>::scoped(Update).order_by(Vote::author_id.asc());
        let votes = votes.for_update().all().await?;
        Ok(Vec::from_iter(votes.iter().map(shown)))
    });
    let writes = "BEGIN; UPDATE vote SET deleted_at = NULL; UPDATE author SET banned = (id = 1)";
    let votes = once_written(&mut lab, writes, votes).await;
    assert_eq!(votes.expect("the votes"), [false, true]);
}

/// The posts, 110 alone in its part: what another writes of it takes the place there that one of the
/// others has in theirs.
const IN_PARTS: &str = "\
CREATE TABLE parted (LIKE post INCLUDING DEFAULTS) PARTITION BY RANGE (id);
CREATE TABLE one PARTITION OF parted FOR VALUES FROM (110) TO (111);
CREATE TABLE others PARTITION OF parted DEFAULT;
INSERT INTO parted SELECT * FROM post; DROP TABLE post CASCADE; ALTER TABLE parted RENAME TO post";

#[tokio::test]
async fn a_row_of_one_part_of_a_table_is_not_told_by_its_place_in_another() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(IN_PARTS).await;
    let (_, rules) = BANNED[0];
    for way in ["locked", "updated"] {
        assert_eq!(said_since(&mut lab, rules, way, 1).await, [false], "{way}");
    }
}

/// Those a relation reaches are held to what their caller may read already, and so are those of each side
/// of a union of what they may read.
#[tokio::test]
async fn a_row_a_relation_reaches_is_asked_nothing_more() {
    let lab = Lab::holding(BLOG).await;
    let logs = LogCapture::install();
    let (_, rules) = BANNED[0];
    let asks = async |way: &str| {
        let past = logs.find(ORM, "statement").len();
        let read = unit(lab.pool(), For::Caller(ability(rules)), held(way, 1)).await;
        assert!(!read.expect("posts").is_empty(), "{way}");
        let sent = logs.find(ORM, "statement").into_iter().skip(past);
        let mut sent = sent.filter_map(|line| line.field("text"));
        sent.any(|text| text.contains(") IS TRUE"))
    };
    assert!(asks("found by its key").await);
    for way in ["joined", "beside its author", "loaded", "united"] {
        assert!(!asks(way).await, "{way}");
    }
}

/// What a rule reads of a row is its org and its author, and what says that they may read it is not
/// in it.
#[tokio::test]
async fn a_row_is_known_by_its_key_and_by_what_the_rules_read_of_it() {
    let lab = Lab::holding(BLOG).await;
    for (of, rules) in BANNED {
        let read = unit(lab.pool(), For::Caller(ability(rules)), async {
            let read = Repo::<Post>::scoped(Read).find_by_id(110).await?;
            let read = read.expect("one of theirs");
            let held = |change: fn(&mut Post)| {
                let mut row = read.clone();
                change(&mut row);
                shown(&row)
            };
            assert!(held(|_| {}), "{of}");
            assert!(held(|row| row.title = "said by no row".into()), "{of}");
            // Another of the same author, whom nothing here asked of.
            assert!(!held(|row| row.id = 111), "{of}");
            assert!(!held(|row| row.author_id = Some(5)), "{of}");
            assert!(!held(|row| row.org_id = 2), "{of}");
            Ok(())
        });
        read.await.expect("a post");
    }
}

/// The database says that one of them found it, and never which.
#[tokio::test]
async fn a_row_two_rules_it_does_not_decide_may_open_shows_the_columns_both_do() {
    let lab = Lab::holding(BLOG).await;
    let rules: Rules = |rules| {
        rules.can(Read, Author);
        rules
            .can(Read, Post)
            .when(Post::author.has(Author::banned.eq(false)))
            .fields((Post::slug, Post::title));
        rules
            .can(Read, Post)
            .when(condition!("{Post::id} > 0"))
            .fields((Post::title, Post::status));
    };
    let read = unit(lab.pool(), For::Caller(ability(rules)), async {
        let read = Repo::<Post>::scoped(Read).find_by_id(110).await?;
        let judged = RowJudge::installed().judge(&read.expect("a post"));
        let shows = |column| judged.shows(Post::info(), column);
        let shown = ["id", "slug", "title", "status"].map(shows);
        assert_eq!(shown, [true, false, true, false]);
        Ok(())
    });
    read.await.expect("a post");
}

/// It was readable where it was read, and is no more once the database says otherwise of it.
#[tokio::test]
async fn what_the_database_said_last_of_a_row_is_what_counts() {
    let lab = Lab::holding(BLOG).await;
    for (of, rules) in BANNED {
        let undone = unit(lab.pool(), For::Caller(ability(rules)), async {
            let read = Repo::<Post>::scoped(Read).find_by_id(110).await?;
            let read = read.expect("one of theirs");
            let banned = Repo::<Author>::unscoped().update(1);
            banned.set(Author::banned, true).await?;
            assert!(shown(&read), "{of}: as it was read");
            let again = Repo::<Post>::scoped(Update).find_by_id(110).await?;
            assert!(!shown(&again.expect("one of the org")), "{of}");
            assert!(!shown(&read), "{of}: the same row");
            Err::<(), _>(RepoError::NotFound)
        });
        undone.await.expect_err("nothing is kept");
    }
}

/// What can be undone inside a unit, and whether what is written in it is kept.
const BLOCKS: &[(&str, bool)] = &[
    ("a block undone", false),
    ("a block kept", true),
    ("a block over a refused statement", false),
    ("a block kept in one undone", false),
    ("an attempt undone", false),
    ("an attempt kept", true),
    ("an attempt over a refused statement", false),
];

/// Whether `work` is kept, run in that `block` of the unit running here.
async fn kept_in(block: &str, work: impl Future<Output = Result<(), RepoError>> + Send) -> bool {
    let undone = Err::<(), _>(RepoError::NotFound);
    match block {
        "a block undone" => atomic(async { work.await.and(undone) }).await.is_ok(),
        "a block kept" => atomic(work).await.is_ok(),
        "a block over a refused statement" => atomic(refused(work)).await.is_ok(),
        "a block kept in one undone" => {
            let around = atomic(async { atomic(work).await.and(undone) });
            around.await.is_ok()
        }
        "an attempt undone" => attempted(work, false).await,
        "an attempt kept" => attempted(work, true).await,
        "an attempt over a refused statement" => attempted(refused(work), true).await,
        other => panic!("a block: {other}"),
    }
}

/// `work`, then a statement the server refuses, which leaves nothing to keep.
async fn refused(work: impl Future<Output = Result<(), RepoError>>) -> Result<(), RepoError> {
    work.await?;
    let taken = NewPost {
        slug: "p110".into(),
        title: "Taken".into(),
    };
    let taken = Repo::insert(taken).await;
    taken.expect_err("a slug is one post's");
    Ok(())
}

/// Whether `work` stands, run in an attempt a policy makes, which it would `keep`.
async fn attempted(work: impl Future<Output = Result<(), RepoError>> + Send, keep: bool) -> bool {
    let attempt = InstalledSavepoint::open().expect("a transaction");
    let mut work = Box::pin(work);
    let worked = poll_fn(|cx| attempt.enter(|| work.as_mut().poll(cx))).await;
    drop(work);
    let settled = attempt.settle(keep).await;
    worked.and(settled.map_err(RepoError::from)).is_ok() && keep
}

/// Who is banned changes in it, and so who reads which.
#[tokio::test]
async fn a_block_undone_takes_back_the_row_it_opened_and_no_refusal() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    for &(block, kept) in BLOCKS {
        let undone = unit(lab.pool(), For::Caller(ability(rules)), async {
            let theirs = Repo::<Post>::scoped(Update).filter(Post::id.is_in([110, 130, 150]));
            let read = theirs.order_by(Post::id.asc()).all().await?;
            let says = || Vec::from_iter(read.iter().map(shown));
            let mut goes_on = None;
            let changed = async {
                assert_eq!(says(), [true, true, false], "{block}: read around it");
                for (author, banned) in [(1, true), (5, false)] {
                    let author = Repo::<Author>::unscoped().update(author);
                    author.set(Author::banned, banned).await?;
                }
                let again = Repo::<Post>::scoped(Update).filter(Post::id.is_in([110, 150]));
                again.all().await?;
                assert_eq!(says(), [false, true, true], "{block}: read again in it");
                goes_on = RequestContinuation::capture(Continuation::Task);
                Ok(())
            };
            assert_eq!(kept_in(block, changed).await, kept, "{block}");
            assert_eq!(says(), [false, true, kept], "{block}");
            let goes_on = goes_on.expect("captured in it");
            let said = goes_on.scope(async { says() }).await;
            assert_eq!(said, [false, true, kept], "{block}: where it goes on");
            Err::<(), _>(RepoError::NotFound)
        });
        undone.await.expect_err("nothing is kept");
    }
}

/// A loader's batch reads on the pool, beside the block that awaits it.
#[tokio::test]
async fn a_block_kept_takes_back_no_refusal_heard_after_what_it_read() {
    let mut lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    let read = unit(lab.pool(), For::Caller(ability(rules)), async {
        let found = || Repo::<Post>::scoped(Update).find_by_id(110);
        let batch = RequestContinuation::capture(Continuation::Batch).expect("a unit runs");
        let read = atomic(async {
            let read = found().await?.expect("one of the org");
            assert!(shown(&read));
            // Another's, which stands.
            lab.execute("UPDATE author SET banned = true WHERE id = 1")
                .await;
            batch.scope(found()).await?;
            assert!(!shown(&read), "in the block");
            Ok::<_, RepoError>(read)
        });
        let read = read.await?;
        assert!(!shown(&read), "once it is kept");
        Ok(())
    });
    read.await.expect("a post");
}

async fn found() -> Result<Option<Post>, RepoError> {
    Repo::<Post>::scoped(Update).find_by_id(110).await
}

/// The post, once its author is banned.
async fn closes() -> Result<Post, RepoError> {
    let author = Repo::<Author>::unscoped().update(1);
    author.set(Author::banned, true).await?;
    let closed = found().await?.expect("one of the org");
    assert!(!shown(&closed), "where it was closed");
    Ok(closed)
}

/// A read beside a block that closed a row finds it as it stood, on the pool or by a loader's batch, and
/// shows nothing of what the block did.
#[tokio::test]
async fn a_read_beside_a_block_shows_no_row_the_block_closed() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    // By a batch of the unit, whose transaction stands open, then by one of the block inside it.
    for in_a_block in [false, true] {
        let answered = unit(lab.pool(), For::Caller(ability(rules)), async {
            let work = async {
                let closed = closes().await?;
                let batch = RequestContinuation::capture(Continuation::Batch);
                batch.expect("a unit runs").scope(found()).await?;
                assert!(!shown(&closed), "in a block: {in_a_block}");
                Ok::<_, RepoError>(closed)
            };
            let closed = match in_a_block {
                true => atomic(work).await?,
                false => work.await?,
            };
            assert!(!shown(&closed), "in a block: {in_a_block}, once it ended");
            Err::<(), _>(RepoError::NotFound)
        });
        answered.await.expect_err("nothing is kept");
    }
}

/// Nor does the unit it runs in, whose statements are on the pool.
#[tokio::test]
async fn a_unit_on_the_pool_shows_no_row_beside_the_block_that_closed_it() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    let person = For::Caller(ability(rules));
    let answered = unit_under(TransactionPolicy::Pool, lab.pool(), person, async {
        let (closed, read) = (Notify::new(), Notify::new());
        let block = atomic(async {
            let row = closes().await?;
            closed.notify_one();
            read.notified().await;
            assert!(!shown(&row), "in the block");
            Ok::<_, RepoError>(row)
        });
        let beside = async {
            closed.notified().await;
            let row = found().await;
            read.notify_one();
            row
        };
        let (row, beside) = tokio::join!(block, beside);
        let (row, beside) = (row?, beside?.expect("one of the org"));
        assert_eq!((shown(&row), shown(&beside)), (false, false));
        Ok(())
    });
    answered.await.expect("the block is kept");
}

/// What is read beside a block stands, whatever becomes of the block.
#[tokio::test]
async fn a_row_read_beside_a_block_is_shown_though_the_block_is_undone() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    let found = || Repo::<Post>::scoped(Read).find_by_id(110);
    let person = For::Caller(ability(rules));
    let answered = unit_under(TransactionPolicy::Pool, lab.pool(), person, async {
        let (first, read) = (Notify::new(), Notify::new());
        let undone = atomic(async {
            found().await?;
            first.notify_one();
            read.notified().await;
            Err::<(), _>(RepoError::NotFound)
        });
        let beside = async {
            first.notified().await;
            let row = found().await;
            read.notify_one();
            row
        };
        let (undone, row) = tokio::join!(undone, beside);
        undone.expect_err("it is undone");
        assert!(shown(&row?.expect("one they may read")));
        Ok(())
    });
    answered.await.expect("a post");
}

/// `work` by a unit of its own, inside the one running where it is polled.
fn on_its_own<T: Send>(
    policy: TransactionPolicy,
    work: impl Future<Output = Result<T, RepoError>> + Send,
) -> impl Future<Output = Result<T, RepoError>> + Send {
    let binding = current_unit_of_work().expect("a unit runs");
    let spec = UnitSpec::new(REQUEST, ExecutorScope::Request, policy);
    async move {
        let unkept = |_| Err(RepoError::NotFound);
        run_unit(Some(&binding), spec, work, Result::is_ok, unkept).await
    }
}

/// A unit inside another reads nothing of what that one wrote, in it, on a task it started or on one a
/// block of it left.
#[tokio::test]
async fn a_unit_shows_no_row_it_closed_that_one_inside_it_read_as_it_stood() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    let mut shows = Vec::new();
    for policy in [TransactionPolicy::PerUnit, TransactionPolicy::Pool] {
        for from in ["the unit", "a task", "a task of a block"] {
            let answered = unit(lab.pool(), For::Caller(ability(rules)), async {
                let (closed, once_closed) = oneshot::channel();
                let read = on_its_own(policy, async {
                    let row = found().await?.expect("one of the org");
                    assert!(shown(&row), "as it stood");
                    Ok(())
                });
                let read = async move {
                    once_closed.await.expect("it is closed");
                    read.await
                };
                let on_a_task = |read| tokio::spawn(TaskContext::current().carry(read));
                let read = match from {
                    "the unit" => Either::Left(read),
                    "a task" => Either::Right(on_a_task(read)),
                    _ => {
                        let left = async { Ok::<_, RepoError>(on_a_task(read)) };
                        Either::Right(atomic(left).await?)
                    }
                };
                let row = closes().await?;
                closed.send(()).expect("it is read then");
                match read {
                    Either::Left(read) => read.await?,
                    Either::Right(read) => read.await.expect("the task")?,
                }
                shows.extend(shown(&row).then_some((policy, from)));
                Err::<(), _>(RepoError::NotFound)
            });
            answered.await.expect_err("nothing is kept");
        }
    }
    assert_eq!(shows, [], "closed, and read as it stood");
}

/// An operation of GraphQL's or MCP's is a unit inside its request's, which is on the pool; one inside a
/// transaction cannot read what that wrote.
#[tokio::test]
async fn a_row_read_around_a_unit_is_shown_in_it_once_what_read_it_is_kept() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    for around in [TransactionPolicy::Pool, TransactionPolicy::PerUnit] {
        for inside in [TransactionPolicy::Pool, TransactionPolicy::PerUnit] {
            let person = For::Caller(ability(rules));
            let answered = unit_under(around, lab.pool(), person, async {
                let row = found().await?.expect("one of the org");
                let told = on_its_own(inside, async { Ok(shown(&row)) }).await?;
                let kept = around == TransactionPolicy::Pool;
                assert_eq!(told, kept, "{inside:?} inside {around:?}");
                Ok(())
            });
            answered.await.expect("a post");
        }
    }
}

/// Two queries of a batch, inside their request, and a row the first hands to the second.
#[tokio::test]
async fn a_row_a_unit_on_the_pool_read_is_shown_beside_it_while_it_runs() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    let person = For::Caller(ability(rules));
    let answered = unit_under(TransactionPolicy::Pool, lab.pool(), person, async {
        let (hand, handed) = oneshot::channel();
        let answers = Notify::new();
        let reads = on_its_own(TransactionPolicy::Pool, async {
            let row = found().await?.expect("one of the org");
            hand.send(row).expect("the other waits for it");
            answers.notified().await;
            Ok(())
        });
        let beside = on_its_own(TransactionPolicy::Pool, async {
            let row = handed.await.expect("the first reads it");
            assert!(shown(&row));
            answers.notify_one();
            Ok(())
        });
        tokio::try_join!(reads, beside)?;
        Ok(())
    });
    answered.await.expect("a post");
}

/// A listener is a unit of its own, called once the emitter's commit is.
#[tokio::test]
async fn a_row_of_a_unit_is_shown_by_what_waited_for_its_commit() {
    let lab = Lab::holding(BLOG).await;
    let (_, rules) = BANNED[0];
    let (tell, told) = oneshot::channel();
    let answered = unit(lab.pool(), For::Caller(ability(rules)), async {
        let row = atomic(found()).await?.expect("one of the org");
        after_commit(async move {
            let said = async { Ok(shown(&row)) };
            let said = on_its_own(TransactionPolicy::PerUnit, said).await;
            tell.send((said, shown(&row))).expect("it is listened to");
        })
        .await;
        Ok(())
    });
    answered.await.expect("a post");
    let (listener, waited) = told.await.expect("the unit is kept");
    assert_eq!((listener.expect("it is kept"), waited), (true, true));
}

/// A unit keeps 65,536 of them past the statement that read them, one of a block too, and each of those
/// it just read.
#[tokio::test]
async fn a_unit_knows_every_row_of_its_last_statement() {
    let mut lab = Lab::holding(BLOG).await;
    let many = "INSERT INTO comment (id, org_id, post_id, body) \
                SELECT id, 1, 110, 'said' FROM generate_series(100001, 165538) id";
    lab.execute(many).await;
    let rules: Rules = |rules| {
        rules.can(Read, Post);
        rules.can(Read, Comment).when(Comment::post.exists());
    };
    let read = unit(lab.pool(), For::Caller(ability(rules)), async {
        let said = || Repo::<Comment>::scoped(Read).order_by(Comment::id.desc());
        for in_a_block in [false, true] {
            let every = said().limit(65_538).all().await?;
            let ends = [&every[1], &every[65_537]];
            assert!(ends.into_iter().all(shown));
            let last = said().limit(1);
            let last = match in_a_block {
                true => atomic(last.all()).await?,
                false => last.all().await?,
            };
            assert!(shown(&last[0]));
            assert!(
                !ends.into_iter().any(shown),
                "read again, each is known again"
            );
        }
        Ok(())
    });
    read.await.expect("the comments");
}

/// Where a unit goes on, and whether what it read is known there.
const GOES_ON: [(Continuation, bool); 7] = [
    (Continuation::Body, true),
    (Continuation::Batch, true),
    (Continuation::Task, true),
    (Continuation::Commit, true),
    (Continuation::Answer, true),
    (Continuation::Connection, false),
    (Continuation::Envelope, false),
];

/// `unscoped()` asks of a row nothing of who reads it: read again under the rules, it is known.
#[tokio::test]
async fn a_row_is_known_to_the_caller_it_was_read_for_in_the_unit_that_read_it() {
    let lab = Lab::holding(BLOG).await;
    for (of, rules) in BANNED {
        let [caller, alike] = [(); 2].map(|()| Arc::new(ability(rules)));
        let read = unit(lab.pool(), For::Nobody, async {
            let unasked = Repo::<Post>::unscoped().find_by_id(110).await?;
            let unasked = unasked.expect("a post");
            let read = install_ability(Arc::clone(&caller), async {
                assert!(!shown(&unasked), "{of}: a row read whoever asks");
                // A block of the unit learns for it.
                let read = atomic(Repo::<Post>::scoped(Read).find_by_id(110)).await?;
                assert!(shown(&unasked), "{of}: the same, read again");
                let goes_on = GOES_ON.map(|(into, _)| RequestContinuation::capture(into));
                Ok::<_, RepoError>((read.expect("one of theirs"), goes_on))
            });
            let (read, goes_on) = read.await?;
            let another = install_ability(alike, async { shown(&read) });
            assert!(!another.await, "{of}: another caller of the same rules");
            Ok((read, goes_on))
        });
        let (read, goes_on) = read.await.expect("a unit");
        for (goes_on, (into, known)) in goes_on.into_iter().zip(GOES_ON) {
            let goes_on = goes_on.expect("a unit ran");
            let shown = goes_on.scope(async { shown(&read) }).await;
            assert_eq!(shown, known, "{of}: {into:?}");
        }
        let later = unit(lab.pool(), For::Nobody, async {
            Ok(install_ability(caller, async { shown(&read) }).await)
        });
        assert!(!later.await.expect("a unit"), "{of}: a later unit");
    }
}
