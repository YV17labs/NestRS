//! Covers `src/repo_select.rs`: what a caller of each org is answered, and what they are not.

use nest_rs_authz::{Create, Delete, Read};
use nest_rs_database::after_commit;
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{condition, entity};
use nest_rs_testing::printed;
use tokio::sync::oneshot;

use crate::BLOG;
use crate::blog::{Author, Failed, For, Post, ability, unit, unknown};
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
