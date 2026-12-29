//! Covers `src/repo_insert.rs`, `src/repo_insert_or_existing.rs` and
//! `src/repo_insert_or_update.rs`: what an insert keeps for its caller, and which row it meets.

use nest_rs_authz::{Ability, Action, Create, Manage, Read, Update};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{BelongsTo, Timestamp};
use nest_rs_database::TransactionPolicy;
use nest_rs_orm::__private::{Insertion, Repo, RepoError, RepoInsert, Upsertion};
use nest_rs_orm_macros::{column_enum, column_group, entity, expression};
use nest_rs_testing::LogCapture;

use crate::BLOG;
use crate::accounts::{self, ACCOUNTS, ExternalAccount};
use crate::blog::{
    Author, Comment, Failed, For, NewComment, NewPost, NewVote, Post, PostStatus, Vote, ability,
    forbidden, unit, unit_under, unknown,
};
use crate::lab::Lab;

/// One of org 1, who writes the posts of its authors no one banned.
fn ada() -> For {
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
    ] {
        assert_eq!(said[0].field(field).as_deref(), Some(holds));
    }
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
    for (author, since) in [
        (
            Some(1),
            ", or a row it points to came into reach only since",
        ),
        (None, ""),
    ] {
        let of = || For::Caller(ability(|rules| rules.tenant(1).can(Manage, (Author, Post))));
        let kept = unit(lab.pool(), of(), async {
            let out = post("out", 1).set(Post::author_id, author).await.map(drop);
            let said = "a trigger of its table kept the row of `Post` out";
            assert_eq!(
                out.expect_err("no row stands").to_string(),
                format!("{said}{since}, so nothing it wrote is kept")
            );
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
const TAKEN: &str = "CREATE SEQUENCE takes;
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
            org.can(Read, Author);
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
            org.can(Create, Badge);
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
            for action in [Action::Create, Action::Update] {
                let grant = org.can(action, Shop);
                match of_home {
                    true => grant.fields((Shop::slug, Shop::home)),
                    false => grant.fields((Shop::slug, Shop::home.street)),
                };
            }
        }))
    };
    let at = |street: &str, floor| Address {
        street: street.into(),
        floor,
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
