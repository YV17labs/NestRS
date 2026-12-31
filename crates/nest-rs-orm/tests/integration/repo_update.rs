//! Covers `src/repo_update.rs` and `src/repo_update_many.rs`: the rows an update reaches for its
//! caller, what it asks of those it leaves, and what is refused before anything is sent.

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Manage, Read, Update};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{Condition, Expression, Statement, Value};
use nest_rs_orm::__private::{Repo, RepoError, RepoUpdate, RepoUpdateMany, Set, unqualified};
use nest_rs_orm_macros::expression;
use nest_rs_testing::LogCapture;

use crate::blog::{Author, Failed, For, Post, PostStatus, PostTag, Tag, ability};
use crate::unserved;

/// One of org 7, `rules` being those of its people.
fn of_seven(rules: impl FnOnce(&mut RowRules<'_>)) -> For {
    For::Caller(ability(rules))
}

async fn one(of: For, update: RepoUpdate<Post, Set>) -> Result<Option<Statement>, Failed> {
    unserved(of, async { update.statement() }).await
}

async fn many(of: For, update: RepoUpdateMany<Post, Set>) -> String {
    let sent = unserved(of, async { update.statement() }).await;
    let sent = sent.expect("a statement").expect("its rows");
    unqualified(sent.text())
}

/// What `statement` asks of the rows it finds, then of those it leaves.
fn asked(statement: Option<Statement>) -> (String, String) {
    let statement = statement.expect("its rows");
    let text = unqualified(statement.text());
    let (_, past) = text.split_once(" WHERE ").expect("a filter");
    let (found, left) = past.split_once(" RETURNING ").expect("an answer");
    let columns = r#""status", t1."created_at", t1."updated_at", t1."deleted_at""#;
    let (_, left) = left.split_once(columns).expect("its columns");
    (found.to_owned(), left.to_owned())
}

const LIVE: &str = r#"t1."deleted_at" IS NULL"#;

#[tokio::test]
async fn an_update_reaches_its_callers_rows_and_asks_the_same_of_those_it_leaves() {
    let title = || Repo::<Post>::update(9).set(Post::title, "B");
    let author = of_seven(|rules| {
        let unbanned = Post::author.has(Author::banned.eq(false));
        rules.tenant(7).can(Update, Post).when(unbanned);
    });
    let related = |row: &str, at: u8| {
        format!(
            r#"(t1."org_id" = ${at}::int8 AND EXISTS (SELECT 1 FROM "author" AS {row} WHERE {row}."id" = t1."author_id" AND {row}."deleted_at" IS NULL AND {row}."banned" = ${}::bool) IS TRUE)"#,
            at + 1
        )
    };
    let sent = one(author, title()).await.expect("a statement");
    let (found, left) = (related("t2", 3), related("t3", 6));
    assert_eq!(
        asked(sent),
        (
            format!(r#"{LIVE} AND {found} AND t1."id" = $5::int8"#),
            format!(", ({left}) IS TRUE"),
        )
    );
    // One no rule narrows is asked nothing more, and so is nobody's.
    for (of, update) in [
        (of_seven(|rules| drop(rules.can(Manage, Post))), title()),
        (
            For::Job,
            Repo::<Post>::unscoped().update(9).set(Post::title, "B"),
        ),
    ] {
        let sent = one(of, update).await.expect("a statement");
        let found = format!(r#"{LIVE} AND t1."id" = $3::int8"#);
        assert_eq!(asked(sent), (found, String::new()));
    }
}

#[tokio::test]
async fn what_a_rule_says_from_is_asked_of_the_row_before_alone() {
    let rules = of_seven(|rules| {
        rules
            .can(Update, Post)
            .from(Post::status.eq(PostStatus::Draft));
        // No draft of author 5's is written, nor given to them.
        rules
            .cannot(Update, Post)
            .when(Post::author_id.eq(5))
            .from(Post::status.eq(PostStatus::Draft));
        rules.cannot(Update, Post).when(Post::id.eq(2));
    });
    let sent = one(rules, Repo::update(9).set(Post::title, "B")).await;
    let (found, left) = asked(sent.expect("a statement"));
    assert_eq!(
        found,
        format!(
            r#"{LIVE} AND (t1."status" = $3::text AND NOT (((t1."author_id" = $4::int8 AND t1."status" = $5::text) OR t1."id" = $6::int8))) AND t1."id" = $7::int8"#
        )
    );
    assert_eq!(
        left,
        r#", ((old."status" = $8::text AND NOT (((t1."author_id" = $9::int8 AND old."status" = $10::text) OR t1."id" = $11::int8)))) IS TRUE"#
    );
}

#[tokio::test]
async fn a_row_meets_for_each_column_set_a_grant_that_permits_it() {
    let rules = || {
        of_seven(|rules| {
            let own = rules.can(Update, Post).when(Post::author_id.eq(3));
            drop(own.fields((Post::title, Post::slug, Post::author_id)));
            let draft = rules.can(Update, Post);
            let draft = draft.when(Post::status.eq(PostStatus::Draft));
            drop(draft.fields((Post::title, Post::status)));
        })
    };
    let (own, draft) = (r#"t1."author_id" = $"#, r#"t1."status" = $"#);
    let post = || Repo::<Post>::update(9);
    let either = [own, draft];
    for (update, met) in [
        (post().set(Post::title, "B"), vec![&either[..]]),
        (post().set(Post::slug, "b"), vec![&[own]]),
        // Two that one grant permits ask it once.
        (
            post().set(Post::slug, "b").set(Post::author_id, 3),
            vec![&[own]],
        ),
        (
            post().set(Post::title, "B").set(Post::slug, "b"),
            vec![&either, &[own]],
        ),
        (
            post()
                .set(Post::slug, "b")
                .set(Post::status, PostStatus::Draft),
            vec![&[own], &[draft]],
        ),
        // Nothing set: whichever reaches it.
        (
            post().set_if_some(Post::title, None::<String>),
            vec![&either],
        ),
    ] {
        let sent = one(rules(), update).await.expect("a statement");
        let sent = sent.expect("its rows");
        let text = unqualified(sent.text());
        let (_, past) = text.split_once(LIVE).expect("the live rows");
        let (found, _) = past.split_once(r#" AND t1."id" ="#).expect("the key");
        let told: Vec<String> = met.iter().map(|any| any.join("|")).collect();
        let mut asked = found.replace(" OR ", "|");
        for said in ["::int8", "::text", "(", ")"] {
            asked = asked.replace(said, "");
        }
        let asked = asked.split(" AND ").skip(1).map(|any| {
            let any = any
                .split('|')
                .map(|one| one.trim_end_matches(char::is_numeric));
            any.collect::<Vec<_>>().join("|")
        });
        assert_eq!(asked.collect::<Vec<_>>(), told, "{found}");
    }
}

#[tokio::test]
async fn an_update_its_caller_may_not_do_sends_nothing_and_only_a_refusal_ends_its_unit() {
    let titled = || of_seven(|rules| drop(rules.can(Update, Post).fields(Post::title)));
    let none = || of_seven(|_| {});
    let denied = || {
        of_seven(|rules| {
            rules.can(Update, Post);
            rules.cannot(Update, Post);
        })
    };
    let logs = LogCapture::install();
    // No server is there to have been asked.
    for (told, of) in [none(), denied(), For::Nobody].into_iter().enumerate() {
        let kept = unserved(of, async {
            let refused = Repo::<Post>::update(9).set(Post::slug, "b").await;
            assert!(matches!(refused, Err(RepoError::NotFound)), "{refused:?}");
            let said = "access denied — no row of the entity is in the caller's scope";
            let said = logs.find(ORM, said);
            assert_eq!(said.len(), told + 1);
            assert_eq!(said[told].field("action").as_deref(), Some("update"));
            Repo::<Post>::update_many(Post::id.gt(0))
                .set(Post::slug, "b")
                .await
        });
        assert_eq!(kept.await.expect("a unit that goes on"), 0);
    }
    for whole in [false, true] {
        let kept = unserved(titled(), async {
            let slug = Repo::<Post>::update(9).set(Post::slug, "b");
            let every = Repo::<Post>::update_many(Post::id.gt(0));
            let refused = match whole {
                true => every.set(Post::slug, "b").await.map(drop),
                false => slug.set(Post::title, "B").await.map(drop),
            };
            let refused = refused.expect_err("no grant permits it");
            assert_eq!(refused.to_string(), "the caller's grants do not cover slug");
            Ok(())
        });
        let kept = kept.await;
        assert!(matches!(kept, Err(Failed::Unit(_))), "{kept:?}");
    }
    let job = unserved(For::Job, async {
        Repo::<Post>::update(9).set(Post::slug, "b").await
    });
    let refused = job.await.map(drop).expect_err("a job works for no one");
    let Failed::Repo(refused) = refused else {
        panic!("its own refusal: {refused:?}");
    };
    assert!(
        refused.to_string().contains("`Repo::<Post>::unscoped()`"),
        "{refused}"
    );
}

#[tokio::test]
async fn many_rows_are_changed_by_one_statement_that_counts_those_it_may_not_leave() {
    let own = || of_seven(|rules| drop(rules.tenant(7).can(Update, Post)));
    let every = || Repo::<Post>::update_many(Post::id.gt(9)).set(Post::title, "B");
    let first = every().order_by(Post::id.desc()).limit(3);
    let set = r#"UPDATE "post" AS t1 SET "title" = $"#;
    let sent = many(own(), every()).await;
    assert_eq!(
        sent,
        format!(
            r#"WITH nestrs_left (nestrs_kept) AS ({set}1::text, "updated_at" = $2::timestamptz WHERE {LIVE} AND t1."org_id" = $3::int8 AND t1."id" > $4::int8 RETURNING (t1."org_id" = $5::int8) IS TRUE) SELECT count(*), count(*) FILTER (WHERE NOT nestrs_kept) FROM nestrs_left"#
        )
    );
    let sent = many(own(), first).await;
    assert_eq!(
        sent,
        format!(
            r#"WITH nestrs_met (nestrs_k0) AS MATERIALIZED (SELECT t1."id" FROM "post" AS t1 WHERE {LIVE} AND t1."org_id" = $1::int8 AND t1."id" > $2::int8 ORDER BY t1."id" DESC LIMIT $3::int8 FOR NO KEY UPDATE), nestrs_left (nestrs_kept) AS ({set}4::text, "updated_at" = $5::timestamptz FROM nestrs_met WHERE t1."id" = nestrs_met.nestrs_k0 RETURNING (t1."org_id" = $6::int8) IS TRUE) SELECT count(*), count(*) FILTER (WHERE NOT nestrs_kept) FROM nestrs_left"#
        )
    );
    let every = || {
        Repo::<Post>::unscoped()
            .update_many(Post::id.gt(9))
            .set(Post::title, "B")
    };
    let sent = many(For::Job, every()).await;
    let plain = format!(r#", "updated_at" = $2::timestamptz WHERE {LIVE} AND t1."id" > $3::int8"#);
    assert_eq!(sent, format!("{set}1::text{plain}"));
    let sent = many(For::Job, every().limit(3)).await;
    assert_eq!(
        sent,
        format!(
            r#"WITH nestrs_met (nestrs_k0) AS MATERIALIZED (SELECT t1."id" FROM "post" AS t1 WHERE {LIVE} AND t1."id" > $1::int8 LIMIT $2::int8 FOR NO KEY UPDATE) {set}3::text, "updated_at" = $4::timestamptz FROM nestrs_met WHERE t1."id" = nestrs_met.nestrs_k0"#
        )
    );
}

/// The why of each value of `statement` that keeps it from being sent.
fn refusals(statement: &Statement) -> Vec<&'static str> {
    let refused = statement.values().iter().filter_map(|value| match value {
        Value::Refused(_, why) => Some(*why),
        _ => None,
    });
    refused.collect()
}

/// A `None` that leaves a filter out finds more rows, or fewer: a write of many asks which was meant.
#[tokio::test]
async fn a_write_of_many_goes_by_no_filter_left_out() {
    type Asked = fn(Option<Condition<Author>>) -> Condition<Post>;
    let ways: [(&str, Asked); 20] = [
        ("one of", |named| {
            let authors = Repo::<Author>::scoped(Read).filter(named);
            Post::author_id.is_in(authors.select(Author::id))
        }),
        ("none of everyone's", |named| {
            let authors = Repo::<Author>::unscoped().filter(named);
            Post::author_id.not_in(authors.select(Author::id))
        }),
        ("one of those another points to", |named| {
            let post = Repo::<Author>::scoped(Read).of(Post::author.filter(named), 1);
            Post::author_id.is_in(post.select(Author::id))
        }),
        ("compared", |named| {
            let authors = Repo::<Author>::scoped(Read).filter(named);
            Post::author_id.eq(authors.aggregate(Author::id.max()))
        }),
        ("groups", |named| {
            let authors = Repo::<Author>::scoped(Read).filter(named);
            Post::id.is_in(authors.group_by(Author::org_id))
        }),
        ("a relation", |named| Post::author.filter(named).exists()),
        ("a relation no row meets", |named| {
            !Post::author.filter(named).has(Author::banned.eq(true))
        }),
        ("a relation that chooses", |named| {
            let posts = Post::author.filter(named).has(Author::latest_post.exists());
            Post::id.gt(1) & (posts | Post::id.eq(1))
        }),
        ("a select in a relation", |named| {
            let authors = Repo::<Author>::scoped(Read).filter(named);
            Post::author.has(Author::id.is_in(authors.select(Author::id)))
        }),
        ("a relation in a select", |named| {
            let posts = Repo::<Post>::scoped(Read).filter(Post::author.filter(named).exists());
            Post::id.is_in(posts.select(Post::id))
        }),
        ("a value of a relation", |named| {
            Post::author.filter(named).select(Author::id).is_null()
        }),
        ("how many a relation reaches", |named| {
            let posts = Author::posts.filter(Post::author.filter(named).exists());
            Post::author.has(posts.count().eq(0))
        }),
        ("a value a relation chooses", |named| {
            let posts = Author::posts.order_by(Post::id.asc()).limit(1);
            let posts = posts.filter(Post::author.filter(named).exists());
            Post::author.select(posts.count()).lt(1)
        }),
        ("a value of a relation in a slot", |named| {
            let author = Post::author.filter(named).select(Author::id);
            Post::id.gt(expression!("coalesce({author}, 0)" as i64))
        }),
        ("a value of a relation in a select", |named| {
            let ids =
                Repo::<Post>::scoped(Read).select(Post::author.filter(named).select(Author::id));
            Post::author_id.is_in(ids)
        }),
        ("what is linked", |named| {
            let named = named.map(|_| Condition::<Tag>::always());
            Post::tags.filter(named).exists()
        }),
        ("the links", |named| {
            let named = named.map(|_| Condition::<PostTag>::always());
            !Post::tags.filter(named).has(Tag::name.eq("a"))
        }),
        ("how many links", |named| {
            let named = named.map(|_| Condition::<Tag>::always());
            Post::tags.filter(named).limit(2).count().eq(0)
        }),
        ("one of what is linked", |named| {
            let named = named.map(|_| Condition::<Tag>::always());
            let tags = Repo::<Tag>::scoped(Read).of(Post::tags.filter(named), 1);
            Post::id.is_in(tags.select(Tag::id))
        }),
        ("one of what links reach", |named| {
            let named = named.map(|_| Condition::<PostTag>::always());
            let tags = Repo::<Tag>::scoped(Read).of(Post::tags.filter(named), 1);
            Post::id.is_in(tags.select(Tag::id))
        }),
    ];
    let own = || of_seven(|rules| rules.tenant(7).can(Manage, (Post, Author, Tag, PostTag)));
    for (said, asked) in ways {
        for (named, left_out) in [(None, true), (Some(Condition::always()), false)] {
            let asked = || asked(named.clone());
            let sent = unserved(own(), async {
                let title = Repo::<Post>::update_many(asked()).set(Post::title, "B");
                let read = Repo::<Post>::scoped(Read).filter(asked()).statement()?;
                assert_eq!(refusals(&read), [""; 0], "{said}");
                // Which of them it writes goes by an order too.
                let first = Repo::<Post>::delete_many(Condition::always());
                let first = first.order_by(asked().desc()).limit(1);
                Ok([
                    title.statement()?.expect("its rows"),
                    Repo::<Post>::delete_many(asked()).statement()?,
                    Repo::<Post>::soft_delete_many(asked()).statement()?,
                    Repo::<Post>::restore_many(asked()).statement()?,
                    first.statement()?,
                ])
            });
            for sent in sent.await.expect("statements") {
                let refused = refusals(&sent);
                assert_eq!(!refused.is_empty(), left_out, "{said}: {}", sent.text());
                let meant =
                    |why: &&str| why.contains("put `Condition::always()` in place of the `None`");
                assert!(refused.iter().all(meant), "{refused:?}");
            }
        }
    }
    // The order it takes the first of them in is what it finds them by too.
    for (named, left_out) in [(None, true), (Some(Condition::always()), false)] {
        let by = || {
            let authors = Repo::<Author>::scoped(Read).filter(named.clone()).count();
            let by: Expression<Post, i64> = expression!("{Post::id} * {authors}" as i64);
            by.asc()
        };
        let any = || Post::id.gt(1);
        let sent = unserved(own(), async {
            let title = Repo::<Post>::update_many(any()).set(Post::title, "B");
            let title = title.order_by(by()).limit(1);
            Ok([
                title.statement()?.expect("its rows"),
                Repo::<Post>::delete_many(any())
                    .order_by(by())
                    .limit(1)
                    .statement()?,
            ])
        });
        for sent in sent.await.expect("statements") {
            assert_eq!(!refusals(&sent).is_empty(), left_out, "{}", sent.text());
        }
    }
    // What it sets is no condition of it, and what a rule asks is the policy's.
    let sent = unserved(
        of_seven(|rules| {
            let any = Post::author.filter(None).exists();
            rules.tenant(7).can(Manage, Post).when(any);
        }),
        async {
            let many = Repo::<Author>::unscoped().filter(None).count();
            let many = expression!("{many}::text" as String);
            let set = Repo::<Post>::update_many(Post::id.gt(1)).set(Post::title, many);
            set.statement()
        },
    );
    let sent = sent.await.expect("a statement").expect("its rows");
    assert_eq!(refusals(&sent), [""; 0]);
}
