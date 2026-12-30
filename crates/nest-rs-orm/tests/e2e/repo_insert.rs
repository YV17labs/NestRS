//! Covers `src/repo_insert.rs`, `src/repo_insert_or_existing.rs` and
//! `src/repo_insert_or_update.rs`: what an insert keeps for its caller, and which row it meets.

use nest_rs_authz::{Ability, Action, Create, Manage, Read, Update};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{BelongsTo, Decimal, Timestamp};
use nest_rs_database::TransactionPolicy;
use nest_rs_orm::__private::{Insertion, Repo, RepoError, RepoInsert, Upsertion};
use nest_rs_orm_macros::{column_enum, column_group, entity, expression};
use nest_rs_testing::LogCapture;

use crate::BLOG;
use crate::accounts::{self, ACCOUNTS, ExternalAccount};
use crate::blog::{
    Author, Comment, Failed, For, GROUPS, Lot, NewComment, NewLot, NewPost, NewVote, Owner, Post,
    PostStatus, Vote, Zone, ability, coded, forbidden, unit, unit_under, unknown,
};
use crate::lab::Lab;

/// One of org 1, who writes the posts of its authors no one banned.
pub(crate) fn ada() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Post, Author));
        org.can((Create, Update), Post)
            .when(Post::author.has(Author::banned.eq(false)));
    }))
}

/// A post of the caller's org by `author`.
fn post(slug: &str, author: i64) -> RepoInsert<Post> {
    let new = NewPost {
        slug: slug.into(),
        title: "New".into(),
    };
    let new = Repo::insert(new).set(Post::author_id, author);
    new.set(Post::status, PostStatus::Draft)
}

/// How many posts bear the title an insert here gives.
async fn news(lab: &mut Lab) -> i64 {
    let news: Vec<(i64,)> = lab
        .rows("SELECT count(*) FROM post WHERE title = 'New'")
        .await;
    news[0].0
}

#[tokio::test]
async fn a_row_is_kept_where_its_caller_may_create_it() {
    let mut lab = Lab::holding(BLOG).await;
    let own = unit(lab.pool(), ada(), async { post("own", 1).await }).await;
    let own = own.expect("a row");
    assert_eq!((own.org_id, own.author_id), (1, Some(1)));
    assert_eq!(news(&mut lab).await, 1);
    for (insert, refused) in [
        (post("a", 5), &["author_id"][..]),
        (post("c", 1).set(Post::org_id, 2), &["org_id", "author_id"]),
    ] {
        let kept = unit(lab.pool(), ada(), async {
            post("lost", 1).await?;
            let mut said = forbidden(insert.await);
            said.sort_unstable_by_key(|column| refused.iter().position(|one| one == column));
            assert_eq!(said, refused);
            Ok(())
        });
        assert!(matches!(kept.await, Err(Failed::Unit(_))));
    }
    assert_eq!(news(&mut lab).await, 1);
    // Where no transaction holds them, it is refused alone.
    let kept = unit_under(TransactionPolicy::Pool, lab.pool(), ada(), async {
        assert_eq!(forbidden(post("d", 5).await), ["author_id"]);
        post("beside", 1).await
    });
    kept.await.expect("a row");
    assert_eq!(news(&mut lab).await, 2);
    let everyones = unit(lab.pool(), For::Job, async {
        let new = NewPost {
            slug: "job".into(),
            title: "New".into(),
        };
        let new = Repo::<Post>::unscoped().insert(new).set(Post::org_id, 2);
        new.set(Post::id, 1).set(Post::author_id, None).await
    });
    let everyones = everyones.await.expect("a row");
    assert_eq!((everyones.id, everyones.org_id), (1, 2));
}

#[tokio::test]
async fn a_key_out_of_reach_is_answered_as_one_that_is_not_there() {
    let logs = LogCapture::install();
    let mut lab = Lab::holding(BLOG).await;
    // An author of org 2, a deleted one, and none.
    for author in [3, 2, 999] {
        // One no post holds, and one a post of org 2 does.
        for slug in ["free", "p210"] {
            let kept = unit(lab.pool(), ada(), async {
                post("lost", 1).await?;
                let refused = post(slug, author).await.map(drop);
                let said = refused
                    .as_ref()
                    .expect_err("it is out of reach")
                    .to_string();
                assert_eq!(said, "author_id points to no row the caller may read");
                assert_eq!(unknown(refused), ["author_id"]);
                Ok(())
            });
            assert!(matches!(kept.await, Err(Failed::Unit(_))));
        }
    }
    assert_eq!(news(&mut lab).await, 0);
    // The operator is told of the one that stands.
    let said = "access denied — a key the write gives points outside the caller's scope";
    let said = logs.find(ORM, said);
    assert_eq!(said.len(), 2);
    for (field, holds) in [
        ("entity", "post"),
        ("action", "create"),
        ("columns", "author_id"),
        ("points_to", "author"),
    ] {
        assert_eq!(said[0].field(field).as_deref(), Some(holds));
    }
    assert_eq!(said[0].field("hint"), None);
}

/// What a rule asks of the author of the post a key points to is asked of the one it has once the
/// insert that waited for it goes on, never of the one it had.
#[tokio::test]
async fn a_key_to_a_row_waited_for_is_judged_on_the_row_as_it_is() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO author (id, org_id, name) VALUES (6, 1, 'zoe'), (7, 1, 'kim');
         UPDATE author SET banned = id = 5; ANALYZE author; ANALYZE post",
    )
    .await;
    let mut other = lab.session().await;
    let banned = |banned: bool| Post::author.has(Author::banned.eq(banned));
    let mut wrong = Vec::new();
    for asked in ["opened by one", "opened by none", "barred by one"] {
        // To one who is banned, or to another who is not.
        for (many, to) in [(false, 5), (false, 7), (true, 5), (true, 7)] {
            lab.execute("UPDATE post SET author_id = 6 WHERE id = 140")
                .await;
            let rules = ability(|rules| {
                rules.tenant(1).can(Create, Comment);
                match asked {
                    "opened by one" => drop(rules.tenant(1).can(Read, Post).when(banned(false))),
                    "opened by none" => drop(rules.tenant(1).can(Read, Post).when(!banned(true))),
                    _ => {
                        rules.can(Read, Post);
                        rules.cannot(Read, Post).when(banned(true));
                    }
                }
            });
            // As a soft delete holds it: what an insert takes of a row lets any other change of it by.
            let change = format!(
                "BEGIN; SELECT 1 FROM post WHERE id = 140 FOR UPDATE;
                 UPDATE post SET author_id = {to} WHERE id = 140"
            );
            crate::lab::run(&mut other, &change).await;
            let given = unit(lab.pool(), For::Caller(rules), async {
                let new = || NewComment {
                    post_id: 140,
                    reply_to: None,
                    pinned_by: None,
                    body: "New".into(),
                };
                match many {
                    false => Repo::<Comment>::insert(new()).await.map(drop),
                    true => {
                        let both = Repo::<Comment>::insert_many([new(), new()]);
                        both.await.map(drop)
                    }
                }
            });
            let commits = async {
                lab.until_true(crate::repo_chunks::WAITS_FOR_A_LOCK).await;
                crate::lab::run(&mut other, "COMMIT").await;
            };
            let (given, ()) = tokio::join!(given, commits);
            let right = match &given {
                Ok(()) => to == 7,
                Err(Failed::Repo(RepoError::UnknownReference { .. })) => to == 5,
                Err(_) => false,
            };
            if !right {
                wrong.push(format!("{asked}, {many}, to {to}: {given:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The row met is answered or updated as its caller may, and is not the one its keys are asked of.
#[tokio::test]
async fn a_row_met_that_its_caller_reads_is_answered_whatever_the_keys_said() {
    let mut lab = Lab::holding(BLOG).await;
    let met = unit(lab.pool(), ada(), async {
        post("p110", 3).or_existing(Post::slug).await
    });
    let Ok(Insertion::Existing(met)) = met.await else {
        panic!("it was there");
    };
    assert_eq!(met.author_id, Some(1));
    for slug in ["free", "p210"] {
        let refused = unit(lab.pool(), ada(), async {
            let met = post(slug, 3).or_existing(Post::slug).await;
            assert_eq!(unknown(met), ["author_id"]);
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }
    for slug in ["free", "p110", "p210"] {
        let refused = unit(lab.pool(), ada(), async {
            let met = post(slug, 3).or_update(Post::slug).set(Post::title, "New");
            assert_eq!(unknown(met.await), ["author_id"]);
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }
    assert_eq!(news(&mut lab).await, 0);
}

#[tokio::test]
async fn an_aggregate_of_the_row_inserts_none_where_its_key_is_out_of_reach() {
    let mut lab = Lab::holding(BLOG).await;
    for (author, kept) in [(3, false), (1, true)] {
        let written = unit(lab.pool(), ada(), async {
            let count = expression!("'New' || (count(*) - count(*))::text" as String);
            let written = post("count", author).set(Post::title, count).await;
            if kept {
                assert_eq!(written?.title, "New0");
            } else {
                assert_eq!(unknown(written), ["author_id"]);
            }
            Ok(())
        });
        assert_eq!(written.await.is_ok(), kept);
        let counted = "SELECT count(*) FROM post WHERE slug = 'count'";
        let counted: Vec<(i64,)> = lab.rows(counted).await;
        assert_eq!(counted, [(i64::from(kept),)]);
    }
}

#[tokio::test]
async fn a_row_a_trigger_keeps_out_is_no_success() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "CREATE FUNCTION nothing() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NULL; END';
         CREATE TRIGGER nothing BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION nothing()",
    )
    .await;
    // One that asks for its author, and one that asks for nothing.
    for author in [Some(1), None] {
        let of = || For::Caller(ability(|rules| rules.tenant(1).can(Manage, (Author, Post))));
        let kept = unit(lab.pool(), of(), async {
            let out = post("out", 1).set(Post::author_id, author).await.map(drop);
            let said = out.expect_err("no row stands").to_string();
            assert!(said.contains("a trigger of its table kept"), "{said}");
            assert!(said.ends_with("nothing it wrote is kept"), "{said}");
            Ok(())
        });
        assert!(matches!(kept.await, Err(Failed::Unit(_))));
    }
}

#[column_enum(type = "mood")]
enum Mood {
    Calm,
}

/// Apart from the blog, whose every deletion reads the tables pointing to its own.
#[expect(dead_code, reason = "none of its rows is read")]
#[entity]
struct Diarist {
    id: i64,
}

#[entity]
struct Journal {
    id: i64,
    diarist_id: i64,
    diarist: BelongsTo<Diarist>,
    mood: Mood,
}

/// What a source writes takes the type of its column beside a key as it does without one.
#[tokio::test]
async fn a_text_of_the_source_goes_into_a_column_of_another_type_beside_a_key() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TYPE mood AS ENUM ('calm'); CREATE TABLE diarist (id bigint PRIMARY KEY); \
         CREATE TABLE journal (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         diarist_id bigint NOT NULL REFERENCES diarist, mood mood NOT NULL); \
         INSERT INTO diarist VALUES (1)",
    )
    .await;
    let writer = For::Caller(ability(|rules| {
        rules.can(Create, Journal);
        rules.can(Read, Diarist);
    }));
    let kept = unit(lab.pool(), writer, async {
        let new = NewJournal {
            diarist_id: 1,
            mood: Mood::Calm,
        };
        let new = Repo::<Journal>::insert(new);
        new.set(Journal::mood, expression!("'calm'" as Mood)).await
    });
    let kept = kept.await.expect("a journal");
    assert_eq!((kept.id, kept.diarist_id, kept.mood), (1, 1, Mood::Calm));
}

/// The comments of the blog, whose relations another entity says.
#[entity(table = "comment")]
struct Note {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    post_id: i64,
    body: String,
}

#[tokio::test]
async fn a_key_is_asked_for_whichever_entity_of_its_table_says_what_it_points_to() {
    let lab = Lab::holding(BLOG).await;
    let member = || {
        For::Caller(ability(|rules| {
            rules.can(Create, Vote);
            let mut org = rules.tenant(1);
            org.can(Read, (Post, Author));
            org.can((Create, Read), Note);
        }))
    };
    let note = |post_id| {
        Repo::<Note>::insert(NewNote {
            post_id,
            body: "said".into(),
        })
    };
    let vote = |post_id, author_id| Repo::<Vote>::insert(NewVote { post_id, author_id });
    let kept = unit(lab.pool(), member(), async {
        let vote = vote(110, 1).await?;
        assert_eq!((vote.post_id, vote.author_id), (110, 1));
        note(110).await
    });
    let kept = kept.await.expect("a post of theirs");
    assert_eq!((kept.org_id, kept.post_id, &*kept.body), (1, 110, "said"));
    assert!(kept.id > 0);
    for post in [210, 111, 999] {
        let refused = unit(lab.pool(), member(), async {
            assert_eq!(unknown(note(post).await), ["post_id"]);
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }
    for (post, author, columns) in [
        (210, 1, &["post_id"][..]),
        (110, 2, &["author_id"]),
        (999, 3, &["post_id", "author_id"]),
    ] {
        let refused = unit(lab.pool(), member(), async {
            assert_eq!(unknown(vote(post, author).await), columns);
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }
}

/// Another reading of `post`, each by the author 2, who is deleted, where nothing else is said.
#[expect(dead_code, reason = "none of its rows is kept")]
#[entity(table = "post")]
struct Byline {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    #[column(default = 2)]
    author_id: i64,
    slug: String,
    title: String,
    created_at: Timestamp,
    updated_at: Timestamp,
}

/// A key no one is asked to read the row of, by a default of the app's, by the grant that holds it,
/// or by a unit that is no caller's, points to a live one all the same.
#[tokio::test]
async fn a_key_its_caller_does_not_answer_for_points_to_a_live_row() {
    let lab = Lab::holding(BLOG).await;
    let byline = || {
        let (slug, title) = ("byline".into(), "New".into());
        Repo::<Byline>::insert(NewByline { slug, title })
    };
    let member = || For::Caller(ability(|rules| drop(rules.tenant(1).can(Create, Byline))));
    let held_to = |author: i64| {
        For::Caller(ability(move |rules| {
            let mut org = rules.tenant(1);
            org.can(Create, Post).when(Post::author_id.eq(author));
        }))
    };
    let refused = unit(lab.pool(), member(), async {
        assert_eq!(unknown(byline().await), ["author_id"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    let refused = unit(lab.pool(), held_to(2), async {
        assert_eq!(unknown(post("pinned", 2).await), ["author_id"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    // Whoever is held to an author reads none, and is one.
    let kept = unit(lab.pool(), held_to(1), async { post("pinned", 1).await });
    assert_eq!(kept.await.expect("their own").author_id, Some(1));

    let of = |post_id| {
        let new = NewComment {
            post_id,
            reply_to: Some(7),
            pinned_by: None,
            body: "said".into(),
        };
        let new = Repo::<Comment>::unscoped().insert(new);
        new.set(Comment::org_id, 1).set(Comment::id, 7)
    };
    let refused = unit(lab.pool(), For::Job, async {
        let Err(RepoError::ForeignKeyViolation(said)) = of(111).await.map(drop) else {
            panic!("the post is deleted");
        };
        assert_eq!(
            said.to_string(),
            "`post_id` points to no live row of `post`"
        );
        assert_eq!(
            (said.table(), said.column()),
            (Some("comment"), Some("post_id"))
        );
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    let kept = unit(lab.pool(), For::Job, async {
        // It answers itself.
        assert_eq!(of(210).await?.reply_to, Some(7));
        let gone = of(111).set(Comment::id, 8).set(Comment::reply_to, None);
        gone.set(Comment::deleted_at, Timestamp::now()).await
    });
    assert!(
        kept.await
            .expect("one that is deleted")
            .deleted_at
            .is_some()
    );
}

/// Account 1, of org 1, is the 2 of another system, and account 2, of org 2, its 1.
#[tokio::test]
async fn a_row_is_looked_for_by_the_key_its_relation_points_to() {
    let mut lab = Lab::new().await;
    lab.execute(ACCOUNTS).await;
    let holder = || {
        For::Caller(ability(|rules| {
            rules.can(Create, accounts::Badge);
            rules.tenant(1).can(Read, ExternalAccount);
        }))
    };
    let badge = |external_id| {
        let badge = accounts::NewBadge { external_id };
        // No table default numbers it.
        Repo::<accounts::Badge>::insert(badge)
    };
    lab.execute("ALTER TABLE badge ALTER id ADD GENERATED BY DEFAULT AS IDENTITY")
        .await;
    let kept = unit(lab.pool(), holder(), async { badge(2).await });
    assert_eq!(kept.await.expect("an account of theirs").external_id, 2);
    let refused = unit(lab.pool(), holder(), async {
        assert_eq!(unknown(badge(1).await), ["external_id"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
}

/// What the pages stand on. Another's delete looks for no row of theirs, the blog's holding none.
#[expect(dead_code, reason = "none is read")]
#[entity]
struct Shelf {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    deleted_at: Option<Timestamp>,
}

/// A page is met by its code, or by its slug, which its table lets no two hold, one deleted among
/// them.
#[expect(dead_code, reason = "none is read")]
#[entity]
struct Page {
    #[column(key)]
    code: String,
    #[column(tenant)]
    org_id: i64,
    shelf_id: i64,
    shelf: BelongsTo<Shelf>,
    #[column(unique)]
    slug: String,
    deleted_at: Option<Timestamp>,
}

/// Its index holds the deleted rows too: met by one, an upsert is refused as a plain insert is, and
/// running it again would change nothing.
#[tokio::test]
async fn an_upsert_met_by_a_deleted_row_is_a_key_held() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "CREATE TABLE shelf (id bigint PRIMARY KEY, org_id bigint NOT NULL, deleted_at timestamptz); \
         INSERT INTO shelf VALUES (1, 1), (2, 2); \
         CREATE TABLE page (code text PRIMARY KEY, org_id bigint NOT NULL, \
         shelf_id bigint NOT NULL REFERENCES shelf, slug text NOT NULL, deleted_at timestamptz); \
         CREATE UNIQUE INDEX page_slug ON page (slug) WHERE deleted_at IS NULL; \
         CREATE UNIQUE INDEX page_slug_ever ON page (slug); \
         INSERT INTO page VALUES ('gone', 1, 1, 'gone', now()), \
         ('theirs', 2, 2, 'theirs', NULL), ('theirs gone', 2, 2, 'theirs gone', now())",
    )
    .await;
    let member = || {
        For::Caller(ability(|rules| {
            rules.tenant(1).can(Manage, (Shelf, Page));
        }))
    };
    let page = |code: &str, slug: &str| NewPage {
        code: code.into(),
        shelf_id: 1,
        slug: slug.into(),
    };
    for there in ["gone", "theirs", "theirs gone"] {
        for write in 0..4 {
            let refused = unit(lab.pool(), member(), async {
                let of = |code, slug| Repo::<Page>::insert(page(code, slug));
                match write {
                    0 => of(there, "new").or_update(Page::code).await.map(drop),
                    1 => of(there, "new").or_existing(Page::code).await.map(drop),
                    2 => of("new", there).or_update(Page::slug).await.map(drop),
                    _ => of("new", there).or_existing(Page::slug).await.map(drop),
                }
            });
            let Err(Failed::Repo(RepoError::UniqueViolation(held))) = refused.await else {
                panic!("{there}, {write}: a key held");
            };
            if write < 2 {
                assert_eq!(held.constraint(), Some("page_pkey"));
            }
        }
    }
    for there in ["gone", "theirs gone"] {
        for write in 0..2 {
            let refused = unit(lab.pool(), For::Job, async {
                let of = |code, slug| {
                    let new = Repo::<Page>::unscoped().insert(page(code, slug));
                    new.set(Page::org_id, 1)
                };
                match write {
                    0 => of(there, "new").or_update(Page::code).await.map(drop),
                    _ => of("new", there).or_update(Page::slug).await.map(drop),
                }
            });
            let refused = refused.await;
            let held = matches!(refused, Err(Failed::Repo(RepoError::UniqueViolation(_))));
            assert!(held, "{there}, {write}: {refused:?}");
        }
    }
    let refused = unit(lab.pool(), For::Job, async {
        let again = Repo::<Comment>::unscoped().insert(NewComment {
            post_id: 110,
            reply_to: None,
            pinned_by: None,
            body: "again".into(),
        });
        let again = again.set(Comment::org_id, 1).set(Comment::id, 1101);
        again.or_update(Comment::id).await.map(drop)
    });
    let refused = refused.await;
    let held = matches!(refused, Err(Failed::Repo(RepoError::UniqueViolation(_))));
    assert!(held, "{refused:?}");
}

/// The slug of a post of org 2, of one whose author is banned, of one by a deleted author.
const UNREACHED: [&str; 3] = ["p210", "p150", "p120"];

#[tokio::test]
async fn a_row_met_is_answered_where_its_caller_reads_it_and_else_is_a_key_held() {
    let mut lab = Lab::holding(BLOG).await;
    let met = unit(lab.pool(), ada(), async {
        let met = post("p110", 1).or_existing(Post::slug).await?;
        let Insertion::Existing(met) = met else {
            panic!("it was there");
        };
        // A row by a deleted author is read, and not one of another org.
        let read = post("p120", 1).or_existing(Post::slug).await?;
        assert!(matches!(read, Insertion::Existing(_)));
        let fresh = post("p111", 1).or_existing(Post::slug).await?;
        assert!(matches!(fresh, Insertion::New(_)), "{fresh:?}");
        Ok(met)
    });
    let met = met.await.expect("the row");
    assert_eq!((met.id, &*met.title), (110, "Post 110"));
    let held = unit(lab.pool(), ada(), async {
        post("p210", 1).or_existing(Post::slug).await
    });
    let Err(Failed::Repo(RepoError::UniqueViolation(held))) = held.await.map(drop) else {
        panic!("as a plain insert says it");
    };
    assert_eq!(held.constraint(), Some("post_slug"));
    assert_eq!(news(&mut lab).await, 1);
}

/// Beside each insert of a post `met`, another caller holds its slug, and has let go of it by the
/// read: this many times.
pub(crate) const TAKEN: &str = "CREATE SEQUENCE takes;
CREATE FUNCTION taken() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
IF pg_trigger_depth() = 1 AND nextval('takes') <= TIMES THEN
INSERT INTO post SELECT (jsonb_populate_record(post, jsonb_build_object('id', 999, 'slug', 'met'))).*
FROM post WHERE id = 110;
END IF; RETURN NULL; END $$;
CREATE FUNCTION gone() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
IF pg_trigger_depth() = 1 THEN DELETE FROM post WHERE id = 999; END IF; RETURN NULL; END $$;
CREATE TRIGGER taken BEFORE INSERT ON post EXECUTE FUNCTION taken();
CREATE TRIGGER gone AFTER INSERT ON post EXECUTE FUNCTION gone();";

#[tokio::test]
async fn a_row_met_that_is_gone_by_the_read_is_asked_for_once_more() {
    for (times, new) in [("1", true), ("2", true), ("9", false)] {
        let mut lab = Lab::holding(BLOG).await;
        lab.execute(&TAKEN.replace("TIMES", times)).await;
        let met = unit(lab.pool(), ada(), async {
            post("met", 1).or_existing(Post::slug).await
        });
        let met = met.await;
        if new {
            assert!(matches!(met, Ok(Insertion::New(_))), "{met:?}");
        } else {
            // As the plain insert says it, sent last.
            let refused = matches!(met, Err(Failed::Repo(RepoError::UniqueViolation(_))));
            assert!(refused, "{met:?}");
        }
        assert_eq!(news(&mut lab).await, i64::from(new));
    }
}

#[tokio::test]
async fn an_upsert_inserts_what_its_caller_creates_and_changes_what_they_update() {
    let mut lab = Lab::holding(BLOG).await;
    let upsert = |slug, author| post(slug, author).or_update(Post::slug);
    let done = unit(lab.pool(), ada(), async {
        let fresh = upsert("fresh", 1).await?;
        assert!(matches!(fresh, Upsertion::New(_)), "{fresh:?}");
        upsert("p110", 1).await
    });
    let Upsertion::Updated(own) = done.await.expect("their own") else {
        panic!("it was there");
    };
    assert_eq!((own.id, own.author_id, &*own.title), (110, Some(1), "New"));

    for slug in UNREACHED {
        let held = unit(lab.pool(), ada(), async {
            let held = upsert(slug, 1).await.map(drop);
            assert!(
                matches!(held, Err(RepoError::UniqueViolation(_))),
                "{held:?}"
            );
            Ok(())
        });
        assert!(matches!(held.await, Err(Failed::Unit(_))));
    }
    for (upsert, refused) in [
        // The row it inserts, then the row it met.
        (upsert("other", 5), "author_id"),
        (upsert("p110", 1).set(Post::author_id, 5), "author_id"),
        (upsert("p110", 1).set(Post::org_id, 2), "org_id"),
    ] {
        let kept = unit(lab.pool(), ada(), async {
            assert_eq!(forbidden(upsert.await), [refused]);
            Ok(())
        });
        assert!(matches!(kept.await, Err(Failed::Unit(_))));
    }
    // `fresh` and 110 alone.
    assert_eq!(news(&mut lab).await, 2);

    // Who creates posts of 1's and updates those of 3's leaves 130 to its author.
    let apart = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, (Author, Post));
            org.can(Create, Post).when(Post::author_id.eq(1));
            org.can(Update, Post).when(Post::author_id.eq(3));
        }))
    };
    let done = unit(lab.pool(), apart(), async {
        let own = upsert("own", 1).await?;
        assert!(matches!(own, Upsertion::New(_)), "{own:?}");
        upsert("p130", 1).await
    });
    let Upsertion::Updated(met) = done.await.expect("each by its own grant") else {
        panic!("it was there");
    };
    assert_eq!((met.id, met.author_id, &*met.title), (130, Some(3), "New"));
    let refused = unit(lab.pool(), apart(), async { upsert("theirs", 3).await });
    let Err(Failed::Repo(refused)) = refused.await.map(drop) else {
        panic!("they create none of 3's");
    };
    assert_eq!(forbidden::<()>(Err(refused)), ["author_id"]);
    let reads = For::Caller(ability(|rules| {
        rules.tenant(1).can((Read, Create), (Author, Post));
    }));
    let held = unit(lab.pool(), reads, async { upsert("p110", 1).await });
    let held = held.await.map(drop);
    assert!(
        matches!(held, Err(Failed::Repo(RepoError::UniqueViolation(_)))),
        "{held:?}"
    );
}

/// Each write of a post by the slug `slug` that puts it in org 2.
async fn moved(write: usize, slug: &str) -> Vec<String> {
    let new = || post(slug, 1).set(Post::org_id, 2);
    let met = || post("p110", 1).or_update(Post::slug);
    match write {
        0 => forbidden(new().await),
        1 => forbidden(new().or_existing(Post::slug).await),
        2 => forbidden(met().set(Post::slug, slug).set(Post::org_id, 2).await),
        3 => {
            let own = Repo::<Post>::update(110).set(Post::slug, slug);
            forbidden(own.set(Post::org_id, 2).await)
        }
        _ => {
            let own = Repo::<Post>::update_many(Post::id.eq(110)).set(Post::slug, slug);
            forbidden(own.set(Post::org_id, 2).await)
        }
    }
}

/// Refused before it is sent, or the unique key the whole blog shares would tell of org 2's posts.
#[tokio::test]
async fn a_row_put_out_of_its_callers_scope_tells_no_key_held_there() {
    let lab = Lab::holding(BLOG).await;
    let one = || ability(|rules| drop(rules.tenant(1).can((Create, Update), Post)));
    let several = || {
        ability(|rules| {
            for org in [1, 3] {
                rules.tenant(org).can((Create, Update), Post);
            }
            let any = rules.can((Create, Update), Post);
            drop(any.when(Post::org_id.is_in([1, 4])));
        })
    };
    for caller in [one as fn() -> Ability, several] {
        for slug in ["p210", "free"] {
            for write in 0..5 {
                let kept = unit(lab.pool(), For::Caller(caller()), async {
                    assert_eq!(moved(write, slug).await, ["org_id"], "{write}, {slug}");
                    Ok(())
                });
                assert!(matches!(kept.await, Err(Failed::Unit(_))));
            }
        }
    }
}

#[entity]
struct Badge {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    #[column(unique)]
    slug: String,
    title: String,
    locale: Option<String>,
    #[column(default)]
    tone: Option<String>,
    #[column(default = "plain")]
    look: Option<String>,
}

fn badge(slug: &str, locale: Option<&str>) -> NewBadge {
    NewBadge {
        slug: slug.into(),
        title: "New".into(),
        locale: locale.map(Into::into),
    }
}

/// Left `None`, it is a null on a new row, whatever the table's default, and asks no grant. A default
/// the entity says is a new row's too: brought into the row it meets, it would write over it.
#[tokio::test]
async fn a_column_an_insert_leaves_unsaid_stands_in_the_row_it_meets() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE badge (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         org_id bigint NOT NULL, slug text NOT NULL UNIQUE, title text NOT NULL, \
         locale text DEFAULT 'en', tone text DEFAULT 'calm', look text); \
         INSERT INTO badge VALUES (7, 1, 'met', 'Old', 'fr', 'loud', 'bold')",
    )
    .await;
    let titles = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can((Create, Read), Badge);
            org.can(Update, Badge).fields(Badge::title);
        }))
    };
    let upsert = |slug, locale| Repo::insert(badge(slug, locale)).or_update(Badge::slug);
    let done = unit(lab.pool(), titles(), async {
        let met = upsert("met", None).await?;
        Ok((met, upsert("free", None).await?))
    });
    let Ok((Upsertion::Updated(met), Upsertion::New(new))) = done.await else {
        panic!("one was there, and the other was not");
    };
    let held = |badge: Badge| [Some(badge.title), badge.locale, badge.tone, badge.look];
    let row = |held: [Option<&str>; 3]| {
        let [locale, tone, look] = held.map(|held| held.map(Into::into));
        [Some("New".to_owned()), locale, tone, look]
    };
    assert_eq!((met.id, met.org_id), (7, 1));
    assert_eq!(held(met), row([Some("fr"), Some("loud"), Some("bold")]));
    assert_eq!(held(new), row([None, Some("calm"), Some("plain")]));
    let refused = unit(lab.pool(), titles(), async {
        assert_eq!(forbidden(upsert("met", Some("de")).await), ["locale"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));

    // What it leaves unsaid it gives as a null, never as what fills a new row.
    for (said, locale) in [(None, "fr"), (Some("de"), "de")] {
        let kept = unit(lab.pool(), For::Job, async {
            let given = Repo::<Badge>::unscoped().insert(badge("met", said));
            let given = given.set(Badge::org_id, 1).or_update(Badge::slug);
            let locale =
                expression!("coalesce({Badge::locale.given()}, {Badge::locale})" as Option<String>);
            let tone =
                expression!("coalesce({Badge::tone.given()}, {Badge::tone})" as Option<String>);
            let look =
                expression!("coalesce({Badge::look.given()}, {Badge::look})" as Option<String>);
            let given = given.set(Badge::locale, locale).set(Badge::tone, tone);
            given.set(Badge::look, look).await
        });
        let Ok(Upsertion::Updated(met)) = kept.await else {
            panic!("it was there");
        };
        assert_eq!(held(met), row([Some(locale), Some("loud"), Some("bold")]));
    }
}

#[column_group]
#[derive(PartialEq)]
struct Address {
    street: String,
    floor: Option<i32>,
}

#[entity]
struct Shop {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    #[column(unique)]
    slug: String,
    home: Address,
    billing: Option<Address>,
}

/// A group is one value: what its table would give a member stands beside nothing a caller said, nor
/// alone in a group they left out.
#[tokio::test]
async fn a_group_is_written_whole_or_left_whole() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE shop (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         org_id bigint NOT NULL, slug text NOT NULL UNIQUE, home_street text NOT NULL, \
         home_floor int, billing_street text, billing_floor int DEFAULT 1); \
         INSERT INTO shop VALUES (7, 1, 'met', 'Old', 7, 'Old', 7)",
    )
    .await;
    let member = |of_home: bool| {
        For::Caller(ability(move |rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Shop);
            for action in [Action::Create, Action::Update] {
                let grant = org.can(action, Shop);
                match of_home {
                    true => grant.fields((Shop::slug, Shop::home)),
                    false => grant.fields((Shop::slug, Shop::home.street)),
                };
            }
        }))
    };
    let shop = |slug: &str| {
        Repo::<Shop>::insert(NewShop {
            slug: slug.into(),
            home: at("New", None),
            billing: None,
        })
    };
    let held = |shop: Shop| (shop.home, shop.billing);
    let kept = unit(lab.pool(), member(true), async {
        let new = shop("free").await?;
        Ok((new, shop("met").or_update(Shop::slug).await?))
    });
    let Ok((new, Upsertion::Updated(met))) = kept.await else {
        panic!("one was there, and the other was not");
    };
    assert_eq!((new.org_id, met.id), (1, 7));
    assert_eq!(held(new), (at("New", None), None));
    assert_eq!(held(met), (at("New", None), Some(at("Old", Some(7)))));

    // A member said says the rest of its group.
    let rue = |slug: &str| {
        let shop = Repo::<Shop>::unscoped().insert(NewShop {
            slug: slug.into(),
            home: at("New", None),
            billing: None,
        });
        shop.set(Shop::org_id, 1).set(Shop::billing.street, "Rue")
    };
    let kept = unit(lab.pool(), For::Job, async {
        let new = rue("fresh").await?;
        Ok((new, rue("met").or_update(Shop::slug).await?))
    });
    let Ok((new, Upsertion::Updated(met))) = kept.await else {
        panic!("one was there, and the other was not");
    };
    assert_eq!(new.billing, Some(at("Rue", None)));
    assert_eq!(met.billing, Some(at("Rue", None)));

    // Its grant is asked whole.
    let refused = unit(lab.pool(), member(false), async {
        assert_eq!(forbidden(shop("other").await), ["home_floor"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
}

fn at(street: &str, floor: Option<i32>) -> Address {
    Address {
        street: street.into(),
        floor,
    }
}

/// A column, a group that may be none and one that may not, each with no default, with its table's,
/// which none of them says, and with its own over its table's.
#[entity]
#[derive(PartialEq)]
struct Stand {
    id: i64,
    #[column(unique)]
    slug: String,
    one: Option<i32>,
    one_kept: Option<i32>,
    #[column(default = 4)]
    one_filled: Option<i32>,
    #[column(default)]
    one_left: Option<i32>,
    may: Option<Address>,
    may_kept: Option<Address>,
    #[column(default = at("Filled", Some(4)))]
    may_filled: Option<Address>,
    must: Address,
    must_kept: Address,
    #[column(default = at("Filled", Some(4)))]
    must_filled: Address,
}

/// What an insert says of every column of a [`Stand`] but its key, past its `New…`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Said {
    Nothing,
    Whole,
    Street,
    Null,
}

/// On a new row, on the one it meets, and on a copy of it.
#[tokio::test]
async fn a_column_and_a_group_become_what_is_said_of_them_whole_else_what_their_entity_fills() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE stand (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         slug text NOT NULL UNIQUE, one int, one_kept int DEFAULT 9, one_filled int DEFAULT 9, \
         one_left int DEFAULT 9, may_street text, may_floor int, \
         may_kept_street text DEFAULT 'T', may_kept_floor int DEFAULT 9, \
         may_filled_street text DEFAULT 'T', may_filled_floor int DEFAULT 9, \
         must_street text NOT NULL, must_floor int, \
         must_kept_street text NOT NULL DEFAULT 'T', must_kept_floor int DEFAULT 9, \
         must_filled_street text NOT NULL DEFAULT 'T', must_filled_floor int DEFAULT 9)",
    )
    .await;
    let home = || at("Home", Some(6));
    let rue = |floor| at("Rue", floor);
    let stand = |slug: &str, one: i32, group: Address| Stand {
        id: 0,
        slug: slug.into(),
        one: Some(one),
        one_kept: Some(one),
        one_filled: Some(one),
        one_left: Some(one),
        may: Some(group.clone()),
        may_kept: Some(group.clone()),
        may_filled: Some(group.clone()),
        must: group.clone(),
        must_kept: group.clone(),
        must_filled: group,
    };
    let filled = |row: Stand| Stand {
        one_filled: Some(4),
        one_left: Some(9),
        may_filled: Some(at("Filled", Some(4))),
        must_filled: at("Filled", Some(4)),
        ..row
    };
    let new = |slug: &str| NewStand {
        slug: slug.into(),
        one: None,
        one_kept: None,
        may: None,
        may_kept: None,
        must: home(),
        must_kept: home(),
    };
    let fresh = |slug: &str| Stand {
        one: None,
        one_kept: None,
        may: None,
        may_kept: None,
        ..filled(stand(slug, 6, home()))
    };
    let each = |insert: RepoInsert<Stand, ()>, one: i32, group: Address| {
        let insert = insert.set(Stand::one, one).set(Stand::one_kept, one);
        let insert = insert.set(Stand::one_filled, one).set(Stand::one_left, one);
        let insert = insert.set(Stand::may, group.clone());
        let insert = insert.set(Stand::may_kept, group.clone());
        let insert = insert.set(Stand::may_filled, group.clone());
        let insert = insert.set(Stand::must, group.clone());
        let insert = insert.set(Stand::must_kept, group.clone());
        insert.set(Stand::must_filled, group)
    };
    let insert = |said: Said, new: NewStand| {
        let insert = Repo::<Stand>::unscoped().insert(new);
        match said {
            Said::Nothing => insert,
            Said::Whole => each(insert, 3, rue(Some(3))),
            Said::Street => {
                let insert = insert.set(Stand::may.street, "Rue");
                let insert = insert.set(Stand::may_kept.street, "Rue");
                let insert = insert.set(Stand::may_filled.street, "Rue");
                let insert = insert.set(Stand::must.street, "Rue");
                let insert = insert.set(Stand::must_kept.street, "Rue");
                insert.set(Stand::must_filled.street, "Rue")
            }
            Said::Null => {
                let insert = insert.set(Stand::one, None).set(Stand::one_kept, None);
                let insert = insert.set(Stand::one_filled, None);
                let insert = insert.set(Stand::one_left, None);
                let insert = insert.set(Stand::may, None).set(Stand::may_kept, None);
                insert.set(Stand::may_filled, None)
            }
        }
    };
    // Over what a row held, or was filled with.
    let written = |said: Said, held: Stand| match said {
        Said::Nothing => held,
        Said::Whole => stand(&held.slug, 3, rue(Some(3))),
        Said::Street => Stand {
            may: Some(rue(None)),
            may_kept: Some(rue(None)),
            may_filled: Some(rue(None)),
            // Their floor is said by the `New…`.
            must: rue(Some(6)),
            must_kept: rue(Some(6)),
            must_filled: rue(None),
            ..held
        },
        Said::Null => Stand {
            one: None,
            one_kept: None,
            one_filled: None,
            one_left: None,
            may: None,
            may_kept: None,
            may_filled: None,
            ..held
        },
    };
    for said in [Said::Nothing, Said::Whole, Said::Street, Said::Null] {
        let of = |way: &str| format!("{said:?}, {way}");
        let bare = |row: Stand| Stand { id: 0, ..row };
        let done = unit(lab.pool(), For::Job, async {
            let slug = of("met");
            let met = each(insert(Said::Nothing, new(&slug)), 6, home()).await?;
            assert_eq!(bare(met.clone()), stand(&slug, 6, home()));

            let slug = of("inserted");
            let row = insert(said, new(&slug)).await?;
            assert_eq!(bare(row), written(said, fresh(&slug)));

            let slug = of("free of any to read");
            let row = insert(said, new(&slug)).or_existing(Stand::slug).await?;
            let Insertion::New(row) = row else {
                panic!("the key is free");
            };
            assert_eq!(bare(row), written(said, fresh(&slug)));

            let slug = of("free of any to update");
            let row = insert(said, new(&slug)).or_update(Stand::slug).await?;
            let Upsertion::New(row) = row else {
                panic!("the key is free");
            };
            assert_eq!(bare(row), written(said, fresh(&slug)));

            // Every column the `New…` holds is said by the copy.
            let slug = of("copied");
            let copy = NewStand {
                slug: slug.clone(),
                ..met.clone().into()
            };
            let row = insert(said, copy).await?;
            let mut copied = written(said, filled(stand(&slug, 6, home())));
            if said == Said::Street {
                copied.may = Some(rue(Some(6)));
                copied.may_kept = Some(rue(Some(6)));
            }
            assert_eq!(bare(row), copied);

            let slug = of("met");
            let row = insert(said, new(&slug)).or_existing(Stand::slug).await?;
            let Insertion::Existing(row) = row else {
                panic!("one holds the key");
            };
            assert_eq!(row, met);
            let row = insert(said, new(&slug)).or_update(Stand::slug).await?;
            let Upsertion::Updated(row) = row else {
                panic!("one holds the key");
            };
            assert_eq!(bare(row), written(said, stand(&slug, 6, home())));
            Ok(())
        });
        done.await.expect("each is written");
    }

    // The floor left out is what the insert gives too, never the one that fills a group unsaid.
    let kept = unit(lab.pool(), For::Job, async {
        let met = each(insert(Said::Nothing, new("given")), 6, home()).await?;
        let floor = expression!(
            "coalesce({Stand::may_filled.floor.given()}, {Stand::may_filled.floor})" as Option<i32>
        );
        let given = insert(Said::Street, new("given")).or_update(Stand::slug);
        Ok((met, given.set(Stand::may_filled.floor, floor).await?))
    });
    let (met, row) = kept.await.expect("it is written");
    assert_eq!(row, Upsertion::Updated(met));
}

/// Saying one member of a group marked `granted` leaves the other to the grant holding it.
#[tokio::test]
async fn a_grant_fills_what_its_caller_leaves_out_of_a_group() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE lot (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         slug text NOT NULL UNIQUE, owner_region text NOT NULL, owner_code text, \
         zone_name text, zone_code text, site_region text, site_code text); \
         INSERT INTO lot (slug, owner_region) SELECT 'met ' || place, 'us' \
         FROM generate_series(0, 2) place",
    )
    .await;
    let european = || {
        For::Caller(ability(|rules| {
            rules.can((Read, Update), Lot);
            let create = rules.can(Create, Lot).when(Lot::owner.region.eq("eu"));
            let create = create.when(Lot::zone.name.eq("eu"));
            create.when(Lot::site.region.eq("eu"));
        }))
    };
    for place in 0..GROUPS.len() {
        let slug = |way: &str| format!("{way} {place}");
        let lot = |way| coded(Repo::insert(NewLot { slug: slug(way) }), place);
        let code = |of: usize| Some(if of == place { "b" } else { "a" }.to_owned());
        let owner = |of| Owner {
            region: "eu".into(),
            code: code(of),
        };
        let written = |way: &str| Lot {
            id: 0,
            slug: slug(way),
            owner: owner(0),
            zone: Zone {
                name: Some("eu".into()),
                code: code(1),
            },
            site: Some(owner(2)),
        };
        let bare = |lot: Lot| Lot { id: 0, ..lot };
        let done = unit(lab.pool(), european(), async {
            assert_eq!(bare(lot("alone").await?), written("alone"));
            let read = lot("free to read").or_existing(Lot::slug).await?;
            let Insertion::New(read) = read else {
                panic!("the key is free");
            };
            assert_eq!(bare(read), written("free to read"));
            let updated = lot("free to update").or_update(Lot::slug).await?;
            let Upsertion::New(updated) = updated else {
                panic!("the key is free");
            };
            assert_eq!(bare(updated), written("free to update"));
            let Insertion::Existing(read) = lot("met").or_existing(Lot::slug).await? else {
                panic!("one holds the key");
            };
            assert_eq!((read.owner.region, read.site), ("us".into(), None));
            let Upsertion::Updated(updated) = lot("met").or_update(Lot::slug).await? else {
                panic!("one holds the key");
            };
            // Whose a row met is stays, unless it is said.
            assert_eq!((updated.owner.region, updated.site), ("us".into(), None));
            let region = Lot::owner.region;
            let updated = lot("met").or_update(Lot::slug).set(region, region.given());
            let Upsertion::Updated(updated) = updated.await? else {
                panic!("one holds the key");
            };
            assert_eq!(updated.owner.region, "eu");
            Ok(())
        });
        done.await.expect("each is what the grant says");
    }
}

#[entity]
struct Setting {
    #[column(key, tenant)]
    org_id: i64,
    #[column(key)]
    name: String,
    value: String,
}

#[entity]
struct Seat {
    #[column(key, granted)]
    org_id: i64,
    #[column(key)]
    place: i64,
    holder: String,
}

/// By each verb that inserts, the row met being another's where another's was said.
#[tokio::test]
async fn a_granted_column_of_the_key_is_its_callers_to_say_and_no_other() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE seat (org_id bigint, place bigint, holder text NOT NULL, PRIMARY KEY (org_id, place)); \
         INSERT INTO seat VALUES (1, 7, 'one'), (2, 7, 'two'), (3, 7, 'three')",
    )
    .await;
    let member = || {
        For::Caller(ability(|rules| {
            let of_theirs = || Seat::org_id.is_in([1, 2]);
            rules.can((Read, Update), Seat).when(of_theirs());
            // The rest of the key addresses the row, and is asked of no grant.
            let create = rules.can(Create, Seat).when(of_theirs());
            drop(create.fields((Seat::org_id, Seat::holder)));
        }))
    };
    let seat = |org: Option<i64>, place| {
        let new = NewSeat {
            place,
            holder: "ada".into(),
        };
        Repo::<Seat>::insert(new).set_if_some(Seat::org_id, org)
    };
    let key = || (Seat::org_id, Seat::place);
    let kept = unit(lab.pool(), member(), async {
        let new = seat(Some(2), 8).await?;
        let met = seat(Some(1), 7).or_existing(key()).await?;
        let changed = seat(Some(2), 7).or_update(key()).await?;
        Ok((new, met, changed))
    });
    let (new, met, changed) = kept.await.expect("each of an org of theirs");
    let held = |seat: Seat| (seat.org_id, seat.place, seat.holder);
    assert_eq!(held(new), (2, 8, "ada".into()));
    let (Insertion::Existing(met), Upsertion::Updated(changed)) = (met, changed) else {
        panic!("both were there");
    };
    assert_eq!(held(met), (1, 7, "one".into()));
    assert_eq!(held(changed), (2, 7, "ada".into()));
    for (org, place) in [(Some(3), 7), (Some(3), 8), (None, 7), (None, 8)] {
        let refused = unit(lab.pool(), member(), async {
            assert_eq!(forbidden(seat(org, place).await), ["org_id"]);
            let met = seat(org, place).or_existing(key()).await;
            assert_eq!(forbidden(met), ["org_id"]);
            let changed = seat(org, place).or_update(key()).await;
            assert_eq!(forbidden(changed), ["org_id"]);
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }
    let rows: Vec<(i64, i64, String)> = lab.rows("SELECT * FROM seat ORDER BY org_id, place").await;
    let expected = [(1, 7, "one"), (2, 7, "ada"), (2, 8, "ada"), (3, 7, "three")];
    assert_eq!(
        rows,
        expected.map(|(org, place, holder)| (org, place, holder.to_owned()))
    );
}

/// Whose a row is may be part of its key, and is said where its caller's grants leave it open.
#[tokio::test]
async fn a_tenant_in_the_key_is_said_by_a_caller_of_several() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE setting (org_id bigint, name text, value text NOT NULL, PRIMARY KEY (org_id, name))",
    )
    .await;
    let member = |orgs: &'static [i64]| {
        For::Caller(ability(move |rules| {
            for org in orgs {
                rules.tenant(*org).can(Create, Setting);
            }
        }))
    };
    let new = || {
        Repo::<Setting>::insert(NewSetting {
            name: "theme".into(),
            value: "dark".into(),
        })
    };
    let own = unit(lab.pool(), member(&[1]), async { new().await });
    assert_eq!(own.await.expect("their one org's").org_id, 1);
    let said = unit(lab.pool(), member(&[1, 2]), async {
        new().set(Setting::org_id, 2).await
    });
    assert_eq!(said.await.expect("one of theirs").org_id, 2);
    let refused = unit(lab.pool(), member(&[1, 2]), async {
        assert_eq!(forbidden(new().await), ["org_id"]);
        assert_eq!(forbidden(new().set(Setting::org_id, 3).await), ["org_id"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
}

#[entity]
#[derive(PartialEq)]
struct Jar {
    #[column(key)]
    id: i64,
    #[column(unique, length = 8)]
    label: String,
    #[column(precision = 6, scale = 2)]
    price: Decimal,
}

/// The same table, whose fields say no size.
#[entity(table = "jar")]
struct Pot {
    #[column(key)]
    id: i64,
    #[column(unique)]
    label: String,
    price: Decimal,
}

#[tokio::test]
async fn a_size_changes_no_statement_nor_what_a_row_holds() {
    let mut lab = Lab::new().await;
    // Held to more than its fields say, as a table is between two releases.
    lab.execute(
        "CREATE TABLE jar (id bigint PRIMARY KEY, label text NOT NULL UNIQUE, price numeric NOT NULL); \
         INSERT INTO jar VALUES (1, 'longer than eight', 12345.678)",
    )
    .await;
    let price = |held: &str| held.parse::<Decimal>().expect("a number");
    let kept = unit(lab.pool(), For::Job, async {
        let (id, label) = (2, String::from("eight ok"));
        let jar = Repo::<Jar>::unscoped().insert(NewJar {
            id,
            label: label.clone(),
            price: price("1.500"),
        });
        let pot = Repo::<Pot>::unscoped().insert(NewPot {
            id,
            label: label.clone(),
            price: price("1.500"),
        });
        assert_eq!(jar.statement()?.text(), pot.statement()?.text());
        let inserted = jar.await?;
        assert_eq!((&*inserted.label, inserted.price), (&*label, price("1.5")));
        let by = |label: &str| Repo::<Jar>::unscoped().filter(Jar::label.eq(label));
        let past = by("longer than eight").one().await?.expect("a row");
        assert_eq!(
            (&*past.label, past.price),
            ("longer than eight", price("12345.678"))
        );
        // It is written again as it is asked, and what is not said of it stays.
        let changed = Repo::<Jar>::unscoped()
            .update(1)
            .set(Jar::price, price("2"));
        assert_eq!(changed.await?.label, past.label);
        assert_eq!(by("no jar is said so long").all().await?, []);
        assert_eq!(by("longer than eight").all().await?.len(), 1);
        Ok(())
    });
    kept.await.expect("each is sent");
}
