//! Covers `src/repo_select.rs`: what a caller of each org is answered, and what they are not.

use nest_rs_authz::{Create, Delete, Read, with_ability};
use nest_rs_database::__private::{Condition, Entity};
use nest_rs_database::after_commit;
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{condition, entity};
use nest_rs_testing::printed;
use tokio::sync::oneshot;

use crate::BLOG;
use crate::accounts::{ACCOUNTS, Account, Badge, ExternalAccount, Session};
use crate::blog::{Author, Comment, Failed, For, Post, ability, unit, unknown};
use crate::countries::{COUNTRIES, Country, Customer, NewCustomer};
use crate::lab::Lab;

/// One who reads and deletes the posts of `org`.
fn of(org: i64) -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(org);
        org.can((Read, Delete), Post);
        org.can(Read, Author);
    }))
}

async fn ids(lab: &Lab, of: For, select: RepoSelect<Post>) -> Vec<i64> {
    let read = unit(lab.pool(), of, select.order_by(Post::id.asc()).all()).await;
    read.expect("rows").iter().map(|post| post.id).collect()
}

#[tokio::test]
async fn each_org_reads_its_own_rows_and_the_deleted_ones_where_it_says_so() {
    let lab = Lab::holding(BLOG).await;
    let live = [0, 10, 20, 30, 40, 50];
    for org in [1, 2] {
        let live = live.map(|by| 100 * org + by);
        let every: Vec<i64> = live.iter().flat_map(|id| [*id, id + 1]).collect();
        assert_eq!(ids(&lab, of(org), Repo::scoped(Read)).await, live);
        assert_eq!(ids(&lab, of(org), Repo::with_tombstones(Read)).await, every);
        assert_eq!(ids(&lab, of(org), Repo::scoped(Delete)).await, every);
        assert_eq!(
            ids(&lab, of(org), Repo::unscoped().limit(None)).await.len(),
            12
        );
        let everyones = ids(&lab, of(org), Repo::unscoped().with_tombstones()).await;
        assert_eq!(everyones.len(), 24);
    }
}

#[tokio::test]
async fn a_row_its_caller_may_not_read_is_answered_as_one_that_is_not_there() {
    let lab = Lab::holding(BLOG).await;
    let read = unit(lab.pool(), of(1), async {
        let own = Repo::<Post>::find_by_id(110).await?;
        let mut others = Vec::new();
        for id in [210, 111, 999] {
            others.push(Repo::<Post>::find_by_id(id).await?.map(|post| post.slug));
        }
        let of_eve = Repo::scoped(Read).filter(Post::author.has(Author::name.eq("eve")));
        let all_but_eves = Repo::scoped(Read).filter(!Post::author.has(Author::name.eq("eve")));
        Ok((own, others, of_eve.one().await?, all_but_eves.all().await?))
    })
    .await;
    let (own, others, of_eve, all_but_eves) = read.expect("answers");
    assert_eq!(own.expect("its own").slug, "p110");
    assert_eq!(others, [const { None::<String> }; 3]);
    // 130 is a post of org 1 by `eve`, of org 2: its reader learns nothing of her.
    assert!(of_eve.is_none(), "{of_eve:?}");
    assert_eq!(all_but_eves.len(), 6);
}

/// A country's code is no key of it: what finds one, what a write asks for and what holds a delete
/// back go by it all the same.
#[tokio::test]
async fn a_row_is_found_by_the_column_its_relation_points_to() {
    let mut lab = Lab::new().await;
    lab.execute(COUNTRIES).await;
    let of = || {
        For::Caller(ability(|rules| {
            rules.can((Create, Read), Customer);
            rules
                .can((Read, Delete), Country)
                .when(Country::code.ne("it"));
        }))
    };
    let kept = unit(lab.pool(), of(), async {
        let read = Repo::<Country>::scoped(Read).all().await?;
        let read: Vec<_> = read
            .iter()
            .map(|it| (it.id, &*it.code, &*it.name))
            .collect();
        assert_eq!(read, [(1, "fr", "France")]);
        let french = Repo::<Customer>::scoped(Read)
            .filter(Customer::country.has(Country::name.eq("France")))
            .all();
        assert_eq!(ids_of(&french.await?), [10]);
        let each = Repo::<Customer>::scoped(Read).order_by(Customer::id.asc());
        let each = each.with(Customer::country).all().await?;
        let each: Vec<_> = each
            .iter()
            .map(|(it, of)| (it.id, of.as_ref().map(|of| &*of.name)))
            .collect();
        assert_eq!(each, [(10, Some("France")), (11, None), (12, None)]);
        assert_eq!(named("fr").await?.country_code.as_deref(), Some("fr"));
        Ok(())
    });
    kept.await.expect("what stands");
    for code in ["it", "zz"] {
        let Err(Failed::Repo(met)) = unit(lab.pool(), of(), named(code)).await else {
            panic!("a country its caller does not read: {code}");
        };
        assert_eq!(unknown::<()>(Err(met)), ["country_code"], "{code}");
    }
    let held = unit(lab.pool(), of(), Repo::<Country>::delete(1)).await;
    assert!(
        matches!(held, Err(Failed::Repo(RepoError::ForeignKeyViolation(_)))),
        "{held:?}"
    );
}

/// The posts of org 1 are one by each author and one by nobody, and their reader reads two of
/// these authors: `bob` and `dan` are deleted, and `eve` is of org 2.
#[tokio::test]
async fn a_related_row_out_of_reach_takes_no_row_away() {
    let lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), of(1), async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.desc());
        let alone = |posts: Vec<Post>| -> Vec<i64> { posts.iter().map(|post| post.id).collect() };
        type Named = Vec<(i64, Option<String>)>;
        let named = |posts: Vec<(Post, Option<Author>)>| -> Named {
            let name = |(post, author): (Post, Option<Author>)| (post.id, author.map(|it| it.name));
            posts.into_iter().map(name).collect()
        };
        let every = named(posts().with(Post::author).all().await?);
        let (ada, mal) = (Some("ada".to_owned()), Some("mal".to_owned()));
        assert_eq!(
            every,
            [
                (150, mal),
                (140, None),
                (130, None),
                (120, None),
                (110, ada),
                (100, None),
            ]
        );
        assert_eq!(
            alone(posts().all().await?),
            every.iter().map(|it| it.0).collect::<Vec<_>>()
        );
        for page in 0..4 {
            let of = |posts: RepoSelect<Post>| posts.limit(2).offset(2 * page);
            let with = named(of(posts()).with(Post::author).all().await?);
            let ids: Vec<i64> = with.iter().map(|it| it.0).collect();
            assert_eq!(alone(of(posts()).all().await?), ids, "page {page}");
        }
        // Whose name she asks for is asked of the related row alone.
        let ada = || Post::author.filter(Author::name.eq("ada"));
        let with = named(posts().with(ada()).all().await?);
        assert_eq!((with.len(), with[0].1.as_deref()), (6, None));
        let one = posts().filter(ada().exists()).with(ada()).one().await?;
        assert_eq!(one.expect("hers").1.expect("herself").name, "ada");
        let by_id = Repo::<Post>::scoped(Read)
            .with(Post::author)
            .find_by_id(130);
        assert!(matches!(by_id.await?, Some((_, None))));
        Ok(())
    });
    kept.await.expect("what stands");
}

/// Each member of a row, and what is read beside it, are told apart where they are missing.
#[tokio::test]
async fn a_row_is_read_with_each_it_points_to_and_what_these_do() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, reply_to, pinned_by, body) VALUES
             (1, 1, 110, NULL, 5, 'first'), (2, 1, 210, 1, NULL, 'second'),
             (3, 1, 120, 2, 1, 'third'), (4, 1, 150, 1, 1, 'fourth')",
    )
    .await;
    let kept = unit(lab.pool(), of_all(1), async {
        let comments = Repo::<Comment>::scoped(Read)
            .filter(Comment::id.lt(5))
            .order_by(Comment::id.asc())
            .with(Comment::post.with(Post::author))
            .with(Comment::replied.with(Comment::replied.with(Comment::pinner)))
            .with(Comment::pinner);
        let said: Vec<_> = comments.all().await?;
        let author = |it: &Option<Author>| it.as_ref().map(|it| it.name.clone());
        let said: Vec<_> = said
            .iter()
            .map(|(comment, post, replied, pinner)| {
                let post = post.as_ref().map(|(post, by)| (post.id, author(by)));
                let replied = replied.as_ref().map(|(first, before)| {
                    let before = before.as_ref();
                    (first.id, before.map(|(it, pinner)| (it.id, author(pinner))))
                });
                (comment.id, post, replied, author(pinner))
            })
            .collect();
        let named = |name: &str| Some(name.to_owned());
        assert_eq!(
            said,
            [
                (1, Some((110, named("ada"))), None, named("mal")),
                // Its post is of org 2.
                (2, None, Some((1, None)), None),
                (
                    3,
                    Some((120, None)),
                    Some((2, Some((1, named("mal"))))),
                    named("ada")
                ),
                (4, Some((150, named("mal"))), Some((1, None)), named("ada")),
            ]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// The deleted ones a select reads are its own, whatever reaches the others.
#[tokio::test]
async fn what_a_relation_reaches_is_live_whatever_the_select_reads() {
    let lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), of(1), async {
        let three = || {
            let ids = Post::id.eq(111) | Post::id.eq(120) | Post::id.eq(121);
            let posts = Repo::<Post>::with_tombstones(Read).filter(ids);
            posts.order_by(Post::id.asc())
        };
        let with = three().with(Post::author).all().await?;
        let with = with
            .iter()
            .map(|(post, by)| (post.id, by.as_ref().map(|it| &*it.name)));
        assert_eq!(
            with.collect::<Vec<_>>(),
            [(111, Some("ada")), (120, None), (121, None)]
        );
        let kept = three().filter(Post::author.exists()).all().await?;
        assert_eq!(kept.iter().map(|post| post.id).collect::<Vec<_>>(), [111]);
        Ok(())
    });
    kept.await.expect("what stands");
}

/// The keys of the rows of `E` meeting each of `conditions` that the caller `of` says reads.
async fn meeting<E: Entity, const N: usize>(
    lab: &Lab,
    of: impl Fn() -> For,
    conditions: [Condition<E>; N],
    key: impl Fn(&E) -> i64,
) -> [Vec<i64>; N] {
    let mut met = [const { Vec::new() }; N];
    for (condition, met) in conditions.into_iter().zip(&mut met) {
        let read = unit(
            lab.pool(),
            of(),
            Repo::<E>::scoped(Read).filter(condition).all(),
        );
        met.extend(read.await.expect("rows").iter().map(&key));
        met.sort_unstable();
    }
    met
}

/// `zoe` has no post, and `yan` one deleted and one of another org: to one of org 1, neither has
/// any. `ada` has two, the last of which is not the one published.
const MORE_AUTHORS: &str = "\
    INSERT INTO author (id, org_id, name) VALUES (6, 1, 'zoe'), (7, 1, 'yan');
    INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at, deleted_at) VALUES
        (112, 1, 1, 'p112', 'Post 112', now(), now(), NULL),
        (113, 1, 1, 'p113', 'Post 113', now(), now(), now()),
        (170, 1, 7, 'p170', 'Post 170', now(), now(), now()),
        (270, 2, 7, 'p270', 'Post 270', now(), now(), NULL),
        (280, 2, 1, 'p280', 'Post 280', now(), now(), NULL);
    UPDATE post SET status = 'published' WHERE id IN (110, 170, 270, 280)";

#[tokio::test]
async fn rows_are_kept_by_what_points_to_them() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let first = || Author::posts.order_by(Post::id.asc());
    let id = |id: i64| Post::id.eq(id);
    let asked = [
        (Author::posts.exists(), &[1, 5][..]),
        (!Author::posts.exists(), &[6, 7]),
        (Author::posts.has(id(110)), &[1]),
        (!Author::posts.has(id(110)), &[5, 6, 7]),
        // One of an org its caller does not read, and one deleted.
        (Author::posts.has(id(280) | id(170)), &[]),
        (Author::published_posts.exists(), &[1]),
        (Author::published_posts.has(id(112)), &[]),
        (Author::posts.filter(id(112)).has(id(110)), &[]),
        // The latest she may read is asked, and none before it.
        (Author::latest_post.has(id(112)), &[1]),
        (Author::latest_post.has(id(110)), &[]),
        (!Author::latest_post.has(id(110)), &[1, 5, 6, 7]),
        (Author::latest_post.filter(id(110)).has(id(110)), &[1]),
        (Author::latest_post.exists(), &[1, 5]),
        (first().limit(1).has(id(110)), &[1]),
        (first().limit(1).has(id(112)), &[]),
        (first().limit(1).offset(1).has(id(112)), &[1]),
        (Author::posts.offset(1).exists(), &[1]),
        (Author::posts.limit(5).exists(), &[1, 5]),
        (Author::posts.limit(0).exists(), &[]),
        // Of a relation of a relation, by either end.
        (
            Author::posts.has(Post::comments.has(Comment::id.eq(1500))),
            &[5],
        ),
        (
            Author::posts.has(Post::author.has(Author::latest_post.has(id(112)))),
            &[1],
        ),
    ];
    for (place, (condition, expected)) in asked.into_iter().enumerate() {
        let [met] = meeting(&lab, || of_all(1), [condition], |author: &Author| author.id).await;
        assert_eq!(met, expected, "case {place}");
    }
}

/// One who reads all of `org`.
fn of_all(org: i64) -> For {
    For::Caller(ability(|rules| {
        rules.tenant(org).can(Read, (Author, Post, Comment));
    }))
}

/// Two entities read the accounts, and what points to them goes by the key of the one or of the
/// other: what one calls the id of an account is another's.
#[tokio::test]
async fn what_points_to_a_row_goes_by_the_column_it_points_to() {
    let mut lab = Lab::new().await;
    lab.execute(ACCOUNTS).await;
    let of = || {
        For::Caller(ability(|rules| {
            rules.can(Read, (Account, ExternalAccount, Session, Badge));
        }))
    };
    let by_id = [
        Account::sessions.has(Session::id.eq(10)),
        Account::badges.has(Badge::id.eq(11)),
        Account::badges.exists(),
    ];
    let met = meeting(&lab, of, by_id, |account: &Account| account.id).await;
    assert_eq!(met, [vec![1], vec![1], vec![1, 2]]);
    let external = [ExternalAccount::badges.has(Badge::id.eq(11))];
    let met = meeting(&lab, of, external, |it: &ExternalAccount| it.external_id).await;
    assert_eq!(met, [vec![2]]);
}

/// A policy says what it opens by the live rows that point there, and what it bars by the deleted
/// ones too, whosever they are: each policy asks its own.
#[tokio::test]
async fn a_rule_reads_what_points_to_a_row_whosever_it_is() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let by = |id: i64| Author::posts.has(Post::id.eq(id));
    let opens = |condition: Condition<Author>| {
        ability(move |rules| {
            rules.tenant(1).can(Read, Author).when(condition);
        })
    };
    let bars = |condition: Condition<Author>| {
        ability(move |rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Author);
            org.cannot(Read, Author).when(condition);
        })
    };
    // 280 is of org 2, 113 and 170 are deleted, and their reader reads no post.
    let policies = [
        (vec![opens(by(280))], &[1][..]),
        (vec![opens(by(113))], &[]),
        (vec![opens(!by(113))], &[5, 6, 7]),
        (vec![opens(Author::latest_post.has(Post::id.eq(280)))], &[1]),
        (vec![bars(by(280))], &[5, 6, 7]),
        (vec![bars(by(113) | by(170))], &[5, 6]),
        (
            vec![opens(by(110) | by(150)), bars(by(170) | by(113))],
            &[5],
        ),
    ];
    for (place, (policies, expected)) in policies.into_iter().enumerate() {
        let read = async {
            let rows = Repo::<Author>::scoped(Read).order_by(Author::id.asc());
            let rows = rows.all().await?;
            Ok::<Vec<i64>, RepoError>(rows.iter().map(|author| author.id).collect())
        };
        let mut policies = policies.into_iter();
        let first = policies.next().expect("a policy");
        let met = match policies.next() {
            None => unit(lab.pool(), For::Caller(first), read).await,
            Some(other) => {
                let both = with_ability(other.into(), read);
                unit(lab.pool(), For::Caller(first), both).await
            }
        };
        assert_eq!(met.expect("rows"), expected, "case {place}");
    }
}

/// `replies` and `latest_reply` reach their own entity, whose rows stand twice in the statement.
#[tokio::test]
async fn a_relation_to_its_own_entity_answers_as_sql_by_hand() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, reply_to, body, deleted_at) VALUES
             (1, 1, 110, NULL, 'first', NULL), (2, 1, 110, 1, 'yes', NULL),
             (3, 1, 110, 1, 'no', NULL), (4, 1, 110, 1, 'gone', now()),
             (5, 2, 110, 1, 'elsewhere', NULL), (6, 1, 110, 2, 'no', NULL)",
    )
    .await;
    let said = |body: &str| Comment::body.eq(body);
    let conditions = [
        Comment::replies.exists(),
        Comment::replies.has(said("yes")),
        Comment::latest_reply.has(said("no")),
        Comment::latest_reply.has(said("yes")),
        Comment::replies.has(Comment::replies.exists()),
        Comment::replied.has(Comment::replied.exists()),
    ];
    let met = meeting(
        &lab,
        || of_all(1),
        conditions,
        |comment: &Comment| comment.id,
    )
    .await;
    assert_eq!(
        met,
        [vec![1, 2], vec![1], vec![1, 2], vec![], vec![1], vec![6]]
    );
}

async fn named(code: &str) -> Result<Customer, RepoError> {
    let customer = NewCustomer {
        country_code: Some(code.into()),
    };
    Repo::insert(customer).await
}

fn ids_of(customers: &[Customer]) -> Vec<i64> {
    customers.iter().map(|customer| customer.id).collect()
}

/// Its caller branches on the class, and an operator reads the server's own code, never its words,
/// which quote the row.
#[tokio::test]
async fn what_the_server_refuses_is_answered_by_its_class() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "CREATE FUNCTION refused(code text) RETURNS boolean LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'zzqx' USING ERRCODE = code, DETAIL = 'zzqx'; END $$",
    )
    .await;
    for (code, class) in [
        ("23505", "a unique key"),
        ("23503", "a foreign key"),
        ("40001", "a conflict"),
        ("40P01", "a conflict"),
        ("57014", "given up on"),
        ("23514", "a value"),
        ("22003", "a value"),
        ("42501", "any other"),
    ] {
        let read = Repo::<Post>::scoped(Read).filter(condition!("refused({code})"));
        let read = unit(lab.pool(), of(1), read.all()).await;
        let Err(Failed::Repo(met)) = read else {
            panic!("{code} is refused");
        };
        let (named, said) = match &met {
            RepoError::UniqueViolation(said) => ("a unique key", said.sqlstate()),
            RepoError::ForeignKeyViolation(said) => ("a foreign key", said.sqlstate()),
            RepoError::SerializationFailure(said) => ("a conflict", said.sqlstate()),
            RepoError::QueryCanceled(said) => ("given up on", said.sqlstate()),
            RepoError::Rejected(said) => ("a value", said.sqlstate()),
            _ => ("any other", code),
        };
        assert_eq!((named, said), (class, code));
        let printed = printed(&met);
        assert!(
            printed.contains(code) && !printed.contains("zzqx"),
            "{printed}"
        );
    }
}

/// The table of the posts, by a key it does not hold unique.
#[entity(table = "post")]
struct Shelf {
    #[column(key)]
    org_id: i64,
    title: String,
}

#[tokio::test]
async fn one_row_is_the_first_and_a_key_several_rows_hold_finds_none() {
    let lab = Lab::holding(BLOG).await;
    let read = unit(lab.pool(), of(2), async {
        let last = Repo::scoped(Read).order_by(Post::id.desc());
        let last = last.one().await?.map(|post| post.id);
        let none = Repo::<Post>::scoped(Read).limit(0).one().await?;
        Ok((last, none.is_none()))
    })
    .await;
    assert_eq!(read.expect("answers"), (Some(250), true));

    let found = unit(
        lab.pool(),
        For::Job,
        Repo::<Shelf>::unscoped().find_by_id(2),
    )
    .await;
    let Err(Failed::Repo(refused)) = found else {
        let one = found.map(|shelf| shelf.map(|shelf| (shelf.org_id, shelf.title)));
        panic!("one of them: {one:?}");
    };
    let said = "several rows of `Shelf` hold the key it is found by";
    assert_eq!(refused.to_string(), said);
}

/// It runs once its unit ended, and still as the caller of that unit.
#[tokio::test]
async fn what_a_commit_held_reads_the_rows_of_who_held_it() {
    let lab = Lab::holding(BLOG).await;
    let (answer, answered) = oneshot::channel();
    let kept = unit(lab.pool(), of(2), async {
        let held = async {
            let _heard = answer.send(Repo::<Post>::all().await);
        };
        after_commit(held).await;
        Ok(())
    });
    kept.await.expect("nothing failed in it");
    let read = answered.await.expect("it ran").expect("rows");
    assert_eq!(read.len(), 6);
    assert!(read.iter().all(|post| post.org_id == 2));
}
