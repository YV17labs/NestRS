//! Covers `src/repo_update.rs`, `src/repo_update_many.rs` and `src/repo_write.rs`: what an update
//! changes for its caller, what it refuses to leave, and what becomes of its unit.

use std::time::Duration;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Create, Manage, Read, Update};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::{TransactionPolicy, atomic};
use nest_rs_orm::__private::{Repo, RepoError};
use nest_rs_orm_macros::expression;
use nest_rs_testing::LogCapture;

use crate::BLOG;
use crate::blog::{
    Author, Failed, For, NewPost, Post, PostStatus, ability, forbidden, unit, unit_under, unknown,
};
use crate::lab::Lab;

/// One of org 1, who writes the posts of its authors no one banned.
fn ada() -> For {
    For::Caller(ability(rules))
}

fn rules(rules: &mut RowRules<'_>) {
    let mut org = rules.tenant(1);
    org.can(Read, (Post, Author));
    org.can(Update, Post)
        .when(Post::author.has(Author::banned.eq(false)));
}

/// The title of each of `ids`, in their order.
async fn titles(lab: &mut Lab, ids: &str) -> Vec<String> {
    let titles = format!("SELECT title FROM post WHERE id IN ({ids}) ORDER BY id");
    let titles: Vec<(String,)> = lab.rows(&titles).await;
    titles.into_iter().map(|(title,)| title).collect()
}

#[tokio::test]
async fn an_update_changes_a_row_of_its_callers_and_says_nothing_of_any_other() {
    let logs = LogCapture::install();
    let mut lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), ada(), async {
        let own = Repo::<Post>::update(110).set(Post::title, "Own").await?;
        assert_eq!((own.id, &*own.title), (110, "Own"));
        // One of org 2, one by a deleted author, one deleted, and one that never was: the operator
        // is told of the two that stand.
        for (id, stands) in [(210, true), (120, true), (111, false), (999, false)] {
            let said = |logs: &LogCapture| {
                let said = logs.find(ORM, "access denied — row outside the caller's scope");
                said.iter()
                    .filter_map(|line| line.field("id"))
                    .filter(|of| *of == id.to_string())
                    .count()
            };
            let none = Repo::<Post>::update(id).set(Post::title, "Over").await;
            assert!(matches!(none, Err(RepoError::NotFound)), "{id}: {none:?}");
            assert_eq!(said(&logs), usize::from(stands), "{id}");
            let none = Repo::<Post>::update(id).set_if_some(Post::title, None::<String>);
            let none = none.await;
            assert!(matches!(none, Err(RepoError::NotFound)), "{id}: {none:?}");
        }
        let still = Repo::<Post>::update(110).set_if_some(Post::slug, None::<String>);
        assert_eq!(still.await?.updated_at, own.updated_at);
        Ok(())
    });
    kept.await.expect("a row not found ends no unit");
    let told = titles(&mut lab, "110, 111, 120, 210").await;
    assert_eq!(told, ["Own", "Post 111", "Post 120", "Post 210"]);
}

#[tokio::test]
async fn a_row_leaving_its_callers_scope_is_refused_and_its_unit_keeps_nothing() {
    let logs = LogCapture::install();
    let mut lab = Lab::holding(BLOG).await;
    let own = || Repo::<Post>::update(110).set(Post::title, "Lost");
    // Given to another org, to an author who is banned, and to no one.
    for (given, column) in [
        (own().set(Post::org_id, 2), "org_id"),
        (own().set(Post::author_id, 5), "author_id"),
        (own().set(Post::author_id, None::<i64>), "author_id"),
    ] {
        let kept = unit(lab.pool(), ada(), async {
            own().await?;
            assert_eq!(forbidden(given.await), [column]);
            Ok(())
        });
        assert!(matches!(kept.await, Err(Failed::Unit(_))));
        assert_eq!(titles(&mut lab, "110").await, ["Post 110"]);
    }
    // The operator is told of every column the rules read, and of no value.
    let said = "access denied — the row as written is outside the caller's scope";
    let said = logs.find(ORM, said);
    assert_eq!(said.len(), 3);
    for line in said {
        for (field, holds) in [
            ("entity", "post"),
            ("action", "update"),
            ("columns", "org_id,author_id"),
        ] {
            assert_eq!(line.field(field).as_deref(), Some(holds));
        }
    }
    // What a null leaves unknown is no yes.
    let author = ability(|rules| drop(rules.can(Update, Post).when(Post::author_id.eq(1))));
    let kept = unit(lab.pool(), For::Caller(author), async {
        let none = own().set(Post::author_id, None::<i64>).await;
        assert_eq!(forbidden(none), ["author_id"]);
        Ok(())
    });
    assert!(matches!(kept.await, Err(Failed::Unit(_))));

    let kept = unit(lab.pool(), ada(), async {
        Repo::<Post>::update(110).set(Post::title, "Kept").await?;
        let banned = atomic(async {
            let post = Repo::<Post>::update(110).set(Post::author_id, 5);
            post.set(Post::title, "Over").await
        });
        // Its caller is told of the column that a rule reads, and that they set.
        assert_eq!(forbidden(banned.await), ["author_id"]);
        Ok(())
    });
    kept.await.expect("a block's refusal is undone alone");
    assert_eq!(titles(&mut lab, "110").await, ["Kept"]);

    // What the table writes itself is judged too, and is not its caller's word.
    lab.execute(
        "CREATE FUNCTION moved() RETURNS trigger LANGUAGE plpgsql AS
             'BEGIN NEW.org_id := 2; RETURN NEW; END';
         CREATE TRIGGER moved BEFORE UPDATE ON post FOR EACH ROW EXECUTE FUNCTION moved()",
    )
    .await;
    let refused = unit(lab.pool(), ada(), async {
        let left = Repo::<Post>::update(110).set(Post::title, "Moved").await;
        assert_eq!(forbidden(left), [""; 0]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    assert_eq!(titles(&mut lab, "110").await, ["Kept"]);
}

#[tokio::test]
async fn a_row_leaves_a_state_a_rule_says_from_of_and_no_other_enters_it() {
    let lab = Lab::holding(BLOG).await;
    let editor = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Update, Post)
                .from(Post::status.eq(PostStatus::Draft));
        }))
    };
    let publish = |id| Repo::<Post>::update(id).set(Post::status, PostStatus::Published);
    let kept = unit(lab.pool(), editor(), async {
        publish(110).await?;
        // It is a draft no more.
        let again = Repo::<Post>::update(110).set(Post::title, "Again").await;
        assert!(matches!(again, Err(RepoError::NotFound)), "{again:?}");
        Ok(())
    });
    kept.await.expect("a draft is published");
    let kept = unit(lab.pool(), editor(), async {
        assert_eq!(
            forbidden(publish(100).set(Post::org_id, 2).await),
            ["org_id"]
        );
        Ok(())
    });
    assert!(matches!(kept.await, Err(Failed::Unit(_))));

    // Asked of a relation, or of a select, it is asked of the author the post had.
    let of = |banned: bool| {
        let these = Repo::<Author>::unscoped().filter(Author::banned.eq(banned));
        these.select(Author::id)
    };
    let grants = [
        Post::author.has(Author::banned.eq(false)),
        Post::author_id.is_in(of(false)),
        Post::author_id.not_in(of(true)),
    ];
    let movers = grants.map(|unbanned| {
        ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Author);
            org.can(Update, Post).from(unbanned);
        })
    });
    let denied = ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Author);
        org.can(Update, Post);
        org.cannot(Update, Post)
            .from(Post::author_id.is_in(of(true)));
    });
    for mover in movers.into_iter().chain([denied]) {
        let lab = Lab::holding(BLOG).await;
        let given = unit(lab.pool(), For::Caller(mover), async {
            Repo::<Post>::update(110).set(Post::author_id, 5).await?;
            let again = Repo::<Post>::update(110).set(Post::title, "Again").await;
            assert!(matches!(again, Err(RepoError::NotFound)), "{again:?}");
            Ok(())
        });
        given.await.expect("a post is given to anyone");
    }
}

/// The post `write` gives to `author`, beside the slug `slug` where one is said.
async fn given(write: usize, author: i64, slug: Option<&str>) -> Result<(), RepoError> {
    let slug = slug.map(str::to_owned);
    match write {
        0 => {
            let one = Repo::<Post>::update(110).set(Post::author_id, author);
            one.set_if_some(Post::slug, slug).await.map(drop)
        }
        1 | 2 => {
            let rows = Repo::<Post>::update_many(Post::id.eq(110)).set(Post::author_id, author);
            let rows = rows.set_if_some(Post::slug, slug);
            let rows = match write {
                1 => rows,
                _ => rows.order_by(Post::id.asc()).limit(1),
            };
            rows.await.map(drop)
        }
        _ => {
            let new = NewPost {
                slug: "p110".into(),
                title: "New".into(),
            };
            let new = Repo::insert(new).set(Post::author_id, 1);
            let met = new.or_update(Post::slug).set(Post::author_id, author);
            met.set_if_some(Post::slug, slug).await.map(drop)
        }
    }
}

#[tokio::test]
async fn an_update_gives_no_key_out_of_reach() {
    let logs = LogCapture::install();
    let mut lab = Lab::holding(BLOG).await;
    let writer = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, (Post, Author));
            org.can((Create, Update), Post);
        }))
    };
    for write in 0..4 {
        // An author of org 2, a deleted one, and none.
        for author in [3, 2, 999] {
            // Its own, and one a post of org 2 holds.
            for slug in [None, Some("p210")] {
                let kept = unit(lab.pool(), writer(), async {
                    let refused = unknown(given(write, author, slug).await);
                    assert_eq!(refused, ["author_id"], "{write}, {author}, {slug:?}");
                    Ok(())
                });
                assert!(matches!(kept.await, Err(Failed::Unit(_))));
            }
        }
        let held = "SELECT author_id FROM post WHERE id = 110";
        assert_eq!(lab.rows::<(i64,)>(held).await, [(1,)]);
        // One their caller reads, and `p210` is then held.
        let held = unit(lab.pool(), writer(), async {
            let held = given(write, 5, Some("p210")).await;
            assert!(
                matches!(held, Err(RepoError::UniqueViolation(_))),
                "{held:?}"
            );
            Ok(())
        });
        assert!(matches!(held.await, Err(Failed::Unit(_))));
    }
    // The operator is told of the one that stands.
    let said = "access denied — a key the write gives points outside the caller's scope";
    let said = logs.find(ORM, said);
    let by = |action: &str| {
        let said = said
            .iter()
            .filter(|line| line.field("action").as_deref() == Some(action));
        said.count()
    };
    assert_eq!((by("update"), by("create")), (6, 2));

    let kept = unit(lab.pool(), writer(), async {
        // A key at fault is said whatever row was asked for, and one that is not says nothing.
        let none = || Repo::<Post>::update_many(Post::id.eq(999));
        assert_eq!(none().set(Post::author_id, 1).await?, 0);
        let gone = Repo::<Post>::update(999).set(Post::author_id, 1).await;
        assert!(matches!(gone, Err(RepoError::NotFound)), "{gone:?}");
        assert_eq!(unknown(none().set(Post::author_id, 3).await), ["author_id"]);
        Ok(())
    });
    assert!(matches!(kept.await, Err(Failed::Unit(_))));
}

/// On the pool nothing is around a write but the transaction it opens for itself.
#[tokio::test]
async fn a_write_refused_on_the_pool_leaves_nothing_of_it_and_those_before_it() {
    let mut lab = Lab::holding(BLOG).await;
    let kept = unit_under(TransactionPolicy::Pool, lab.pool(), ada(), async {
        Repo::<Post>::update(110).set(Post::title, "Kept").await?;
        let lost = Repo::<Post>::update(110).set(Post::title, "Lost");
        assert_eq!(forbidden(lost.set(Post::author_id, 5).await), ["author_id"]);
        let lost = Repo::<Post>::update_many(Post::id.gt(0)).set(Post::title, "Lost");
        assert_eq!(forbidden(lost.set(Post::org_id, 2).await), ["org_id"]);
        Ok(())
    });
    kept.await.expect("there is nothing around them to undo");
    assert_eq!(titles(&mut lab, "110, 130").await, ["Kept", "Post 130"]);

    // A block commits its own, and answers by its class what the server says of it then.
    lab.execute("ALTER TABLE post ADD UNIQUE (title) DEFERRABLE INITIALLY DEFERRED")
        .await;
    let taken = unit_under(TransactionPolicy::Pool, lab.pool(), ada(), async {
        let taken = atomic(
            Repo::<Post>::update(110)
                .set(Post::title, "Post 130")
                .into_future(),
        );
        let Err(RepoError::UniqueViolation(why)) = taken.await else {
            panic!("no two titles alike");
        };
        assert_eq!(why.constraint(), Some("post_title_key"));
        let swallowed = atomic(async {
            let lost = Repo::<Post>::update(110).set(Post::author_id, 5);
            assert_eq!(forbidden(lost.await), ["author_id"]);
            Ok::<_, RepoError>(())
        });
        assert!(matches!(swallowed.await, Err(RepoError::Other { .. })));
        Ok(())
    });
    taken.await.expect("each block answers for its own");
    assert_eq!(titles(&mut lab, "110, 130").await, ["Kept", "Post 130"]);
}

#[tokio::test]
async fn many_rows_are_changed_or_none_and_as_many_as_are_asked() {
    let mut lab = Lab::holding(BLOG).await;
    let every = || Repo::<Post>::update_many(Post::id.gt(0));
    let changed = unit(lab.pool(), ada(), async {
        let all = every().set(Post::title, "All").await?;
        let last = every().order_by(Post::id.desc()).limit(1);
        let last = last.set(Post::title, "Last").await?;
        let none = every().set_if_some(Post::title, None::<String>).await?;
        Ok((all, last, none))
    });
    // 110 and 130 have an author who stands, of whatever org.
    assert_eq!(changed.await.expect("counts"), (2, 1, 0));
    let told = "110, 111, 120, 130, 210";
    let changed = ["All", "Post 111", "Post 120", "Last", "Post 210"];
    assert_eq!(titles(&mut lab, told).await, changed);

    let one_leaves = unit(lab.pool(), ada(), async {
        let org = expression!("CASE WHEN {Post::id} = 130 THEN 2 ELSE {Post::org_id} END" as i64);
        let moved = every().set(Post::title, "Moved").set(Post::org_id, org);
        assert_eq!(forbidden(moved.await), ["org_id"]);
        Ok(())
    });
    assert!(matches!(one_leaves.await, Err(Failed::Unit(_))));
    assert_eq!(titles(&mut lab, told).await, changed);

    let every_org = unit(lab.pool(), For::Job, async {
        let every = Repo::<Post>::unscoped().update_many(Post::author_id.eq(3));
        every.set(Post::title, "Eve").await
    });
    assert_eq!(every_org.await.expect("a count"), 2);
}

/// What `update` of the post 110 answers `of`, another session having `moved` that post while it
/// waited for it.
async fn met_moved(
    moved: &str,
    of: For,
    update: impl Future<Output = Result<Post, RepoError>> + Send + 'static,
) -> Result<Post, Failed> {
    let mut lab = Lab::holding(BLOG).await;
    let mut other = lab.session().await;
    let first = format!("BEGIN; UPDATE post SET {moved} WHERE id = 110");
    crate::lab::run(&mut other, &first).await;
    let waits = tokio::spawn(unit(lab.pool(), of, update));
    lab.until_true(
        "SELECT count(*) = 1 FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock'",
    )
    .await;
    crate::lab::run(&mut other, "COMMIT").await;
    let answer = tokio::time::timeout(Duration::from_secs(20), waits).await;
    answer.expect("it is let go").expect("it runs")
}

/// A row another session changes under an update that waits for it is judged as it then stands.
#[tokio::test]
async fn a_row_another_session_moves_is_judged_as_it_leaves_it() {
    for (moved, answers) in [
        ("org_id = 2", false),
        ("author_id = 5", false),
        ("deleted_at = now()", false),
        ("title = 'Theirs'", true),
    ] {
        let mine = async { Repo::<Post>::update(110).set(Post::slug, "mine").await };
        match (met_moved(moved, ada(), mine).await, answers) {
            (Ok(post), true) => assert_eq!((&*post.slug, &*post.title), ("mine", "Theirs")),
            (Err(Failed::Repo(RepoError::NotFound)), false) => {}
            (other, _) => panic!("{moved}: {other:?}"),
        }
    }

    // And what it was is what the other session left: a draft no more, it is not made one again.
    let editor = ability(|rules| {
        let mut org = rules.tenant(1);
        let of = |status| Post::status.eq(status);
        org.can(Update, Post).from(of(PostStatus::Draft));
        org.can(Update, Post).when(of(PostStatus::Published));
    });
    let back = async {
        let post = Repo::<Post>::update(110).set(Post::status, PostStatus::Draft);
        post.await
    };
    let met = met_moved("status = 'published'", For::Caller(editor), back).await;
    let Err(Failed::Repo(RepoError::Forbidden { columns, .. })) = met else {
        panic!("a published post is made a draft: {met:?}");
    };
    assert_eq!(columns, ["status"]);
}

/// As each write of a post ends, another caller has its author back.
const BACK: &str = "CREATE FUNCTION back() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
UPDATE author SET deleted_at = NULL WHERE id = 2; RETURN NULL; END $$;
CREATE TRIGGER back AFTER INSERT OR UPDATE ON post EXECUTE FUNCTION back();";

/// Nothing says any more what kept it from the row, and it is not sent a second time.
#[tokio::test]
async fn a_write_whose_key_came_back_since_is_to_run_again() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(BACK).await;
    // One deleted that bore the slug of a live one says nothing of it.
    lab.execute(
        "INSERT INTO post SELECT (jsonb_populate_record(post, '{\"id\": 9110, \"slug\": \"p110\"}')).* \
         FROM post WHERE id = 111",
    )
    .await;
    let of = || For::Caller(ability(|rules| rules.tenant(1).can(Manage, (Author, Post))));
    let new = |slug: &str| {
        let (slug, title) = (slug.into(), "New".into());
        Repo::insert(NewPost { slug, title }).set(Post::author_id, 2)
    };
    for write in 0..5 {
        lab.execute("UPDATE author SET deleted_at = now() WHERE id = 2")
            .await;
        let kept = unit(lab.pool(), of(), async {
            let lost = match write {
                0 => new("insert").await.map(drop),
                1 => new("upsert").or_update(Post::slug).await.map(drop),
                2 => new("p110").or_update(Post::slug).await.map(drop),
                3 => given(0, 2, None).await,
                _ => given(1, 2, None).await,
            };
            let Err(RepoError::SerializationFailure(said)) = lost else {
                panic!("{write}: {lost:?}");
            };
            assert!(said.to_string().ends_with("nothing it wrote is kept"));
            Ok(())
        });
        let Err(Failed::Unit(why)) = kept.await else {
            panic!("{write}: it is kept");
        };
        assert!(why.retryable, "{write}: {why:?}");
    }
    let kept =
        "SELECT id FROM post WHERE author_id = 2 AND slug NOT IN ('p120', 'p121', 'p220', 'p221')";
    assert!(lab.rows::<(i64,)>(kept).await.is_empty());
}

/// Each update of posts, said as it ends.
const SAID: &str = "CREATE TABLE said (id bigint GENERATED ALWAYS AS IDENTITY);
CREATE FUNCTION say() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
INSERT INTO said DEFAULT VALUES; RETURN NULL; END $$;
CREATE TRIGGER say AFTER UPDATE ON post EXECUTE FUNCTION say();";

#[tokio::test]
async fn an_update_that_finds_no_row_is_sent_once() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(SAID).await;
    let kept = unit(lab.pool(), ada(), async {
        let none = || Repo::<Post>::update_many(Post::id.eq(999)).set(Post::author_id, 1);
        assert_eq!(none().await?, 0);
        let own = Repo::<Post>::update_many(Post::id.eq(110)).set(Post::author_id, 1);
        assert_eq!(own.limit(0).await?, 0);
        let gone = Repo::<Post>::update(999).set(Post::author_id, 1).await;
        assert!(matches!(gone, Err(RepoError::NotFound)), "{gone:?}");
        Ok(())
    });
    kept.await.expect("a unit that goes on");
    let said: Vec<(i64,)> = lab.rows("SELECT count(*) FROM said").await;
    assert_eq!(said, [(3,)]);
}

/// A form that sends every field gives back the author it read, who has left since.
#[tokio::test]
async fn a_key_a_row_holds_already_is_given_back_to_it_wherever_it_points() {
    let mut lab = Lab::holding(BLOG).await;
    let writer = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Author);
            org.can(Update, Post);
        }))
    };
    let form = |id: i64, author: i64| {
        let form = Repo::<Post>::update(id).set(Post::title, "Kept");
        form.set(Post::author_id, author)
    };
    for of in [writer(), For::Job] {
        let job = matches!(of, For::Job);
        let kept = unit(lab.pool(), of, async {
            let form = |id, author| match job {
                true => {
                    let form = Repo::<Post>::unscoped().update(id).set(Post::title, "Kept");
                    form.set(Post::author_id, author)
                }
                false => form(id, author),
            };
            // 120 is by `bob`, who is deleted, and 110 by `ada`.
            assert_eq!(form(120, 2).await?.title, "Kept");
            let moved = form(110, 2).await;
            match job {
                true => assert!(matches!(moved, Err(RepoError::ForeignKeyViolation(_)))),
                false => assert_eq!(unknown(moved), ["author_id"]),
            }
            Ok(())
        });
        assert!(matches!(kept.await, Err(Failed::Unit(_))));
    }
    let kept = unit(lab.pool(), writer(), async { form(120, 2).await });
    assert_eq!(kept.await.expect("theirs").author_id, Some(2));

    // Given to another, and its author gone, by one who ends as it waits.
    let mut other = lab.session().await;
    let moved = "BEGIN; UPDATE post SET author_id = 5 WHERE id = 110; \
                 SELECT FROM author WHERE id = 1 FOR UPDATE; \
                 UPDATE author SET deleted_at = now() WHERE id = 1";
    crate::lab::run(&mut other, moved).await;
    let pool = lab.pool();
    let late = tokio::spawn(async move {
        let late = unit(pool, writer(), async {
            assert_eq!(unknown(form(110, 1).await), ["author_id"]);
            Ok(())
        });
        late.await
    });
    lab.until_true(
        "SELECT count(*) = 1 FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock'",
    )
    .await;
    crate::lab::run(&mut other, "COMMIT").await;
    let late = late.await.expect("it runs");
    assert!(matches!(late, Err(Failed::Unit(_))), "{late:?}");
}
