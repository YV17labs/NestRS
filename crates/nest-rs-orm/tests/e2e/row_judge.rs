//! Covers `RowJudge` against the server: a reply shows a row where its caller may read it, whatever
//! found it.

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::sync::Arc;

use nest_rs_authz::__private::{RowJudge, RowRules, install_ability};
use nest_rs_authz::{Create, Delete, Manage, Read, Update, with_ability};
use nest_rs_core::__private::as_pushed;
use nest_rs_core::{Continuation, RequestContinuation};
use nest_rs_database::__private::Entity;
use nest_rs_database::atomic;
use nest_rs_orm::__private::{Insertion, Repo, RepoError, Upsertion};
use nest_rs_orm_macros::condition;

use crate::BLOG;
use crate::blog::{Author, Comment, For, NewPost, Post, PostStatus, ability, unit};
use crate::lab::Lab;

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
    ("found by its key", [&[true], &[false]]),
    ("found deleted", [&[true], &[false]]),
    ("locked", [&[true], &[false]]),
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
        "found by its key" => to_change().find_by_id(live).await?,
        "found deleted" => Repo::with_tombstones(Update).find_by_id(deleted).await?,
        "locked" => to_change().for_update().find_by_id(live).await?,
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

#[tokio::test]
async fn a_row_is_shown_where_its_caller_may_read_it_whatever_found_it() {
    let lab = Lab::holding(BLOG).await;
    for (of, rules) in BANNED {
        for (way, said) in WAYS {
            for (author, said) in [1, 5].into_iter().zip(said) {
                let mut answered = Vec::new();
                let undone = unit(lab.pool(), For::Caller(ability(rules)), async {
                    let held = held(way, author).await?;
                    answered.extend(held.iter().map(shown));
                    Err::<(), _>(RepoError::NotFound)
                });
                let undone = undone.await.expect_err("nothing is kept");
                assert_eq!(answered, *said, "{of}: {way}, of {author}: {undone:?}");
            }
        }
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

/// A unit keeps 65,536 of them past the statement that read them, and each of those it just read.
#[tokio::test]
async fn a_unit_knows_every_row_of_its_last_statement() {
    let mut lab = Lab::holding(BLOG).await;
    let many = "INSERT INTO comment (id, org_id, post_id, body) \
                SELECT id, 1, 110, 'said' FROM generate_series(100001, 165537) id";
    lab.execute(many).await;
    let rules: Rules = |rules| {
        rules.can(Read, Post);
        rules.can(Read, Comment).when(Comment::post.exists());
    };
    let read = unit(lab.pool(), For::Caller(ability(rules)), async {
        let said = || Repo::<Comment>::scoped(Read).order_by(Comment::id.desc());
        let every = said().limit(65_537).all().await?;
        assert!(every.iter().all(shown));
        let last = said().limit(1).all().await?;
        assert!(shown(&last[0]));
        assert!(
            !every[1..].iter().any(shown),
            "read again, each is known again"
        );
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
