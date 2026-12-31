//! Covers `src/repo_aggregate.rs`: how many rows a select finds, and what they add up to.

use nest_rs_authz::{Create, Read, Update};
use nest_rs_database::__private::{
    Condition, DatabaseConfig, DatabasePool, Date, Decimal, Entity, Expression,
};
use nest_rs_orm::__private::{Repo, RepoAggregate, RepoError, RepoSelect, Upsertion};
use nest_rs_orm_macros::{condition, expression};
use nest_rs_testing::printed;

use crate::BLOG;
use crate::blog::{Author, Failed, For, NewPost, Post, PostStatus, ability, forbidden, unit};
use crate::lab::Lab;
use crate::repo_select::of;
use crate::sales::{Grams, SALES, Sale, Shop};

/// One who reads the sales of org 1, by a grant on a column of theirs.
pub(crate) fn seller() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Sale);
        org.can(Read, Shop);
    }))
}

/// One who reads the sales of the shops of org 1, by a grant on a relation of theirs.
pub(crate) fn shopkeeper() -> For {
    For::Caller(ability(|rules| {
        rules.can(Read, Shop);
        rules
            .can(Read, Sale)
            .when(Sale::shop.has(Shop::org_id.eq(1)));
    }))
}

pub(crate) fn sales() -> RepoSelect<Sale> {
    Repo::scoped(Read)
}

async fn sale(id: i64) -> Result<Sale, RepoError> {
    Ok(sales().find_by_id(id).await?.expect("a sale"))
}

pub(crate) fn decimal(text: &str) -> Decimal {
    text.parse().expect("a number")
}

/// How many rows `select` answers, which a count and whether there is one agree on.
async fn counted<E: Entity, R: Send + 'static>(
    select: RepoSelect<E, R>,
) -> Result<usize, RepoError> {
    let rows = select.clone().all().await?.len();
    assert_eq!(select.clone().count().await?, rows as u64);
    assert_eq!(select.exists().await?, rows > 0);
    Ok(rows)
}

#[tokio::test]
async fn a_count_is_how_many_rows_the_same_select_answers() {
    let lab = Lab::holding(BLOG).await;
    let read = unit(lab.pool(), of(1), async {
        let posts = || Repo::<Post>::scoped(Read);
        let last = || posts().order_by(Post::id.desc());
        let drafts = Post::status.eq(PostStatus::Draft);
        let by_ada = Post::author.has(Author::name.eq("ada"));
        let title = expression!("upper({Post::title})" as String);
        Ok([
            counted(posts()).await?,
            counted(posts().filter(Post::id.gt(110))).await?,
            counted(posts().filter(by_ada)).await?,
            counted(posts().filter(drafts & Post::id.eq(0))).await?,
            counted(Repo::<Post>::with_tombstones(Read)).await?,
            counted(last().with(Post::author).with(Post::author)).await?,
            counted(last().select((Post::title, Post::id)).with(title)).await?,
            counted(last().limit(4)).await?,
            counted(last().limit(4).offset(3)).await?,
            counted(posts().offset(4)).await?,
            counted(last().offset(6)).await?,
            counted(last().limit(0)).await?,
            counted(last().of(Author::posts, 1)).await?,
            counted(Repo::<Post>::unscoped().limit(None)).await?,
        ])
    });
    let read = read.await.expect("rows");
    assert_eq!(read, [6, 4, 1, 0, 12, 6, 6, 4, 3, 2, 0, 0, 1, 12]);
}

#[tokio::test]
async fn nothing_is_asked_where_no_rule_opens_the_rows_counted() {
    // A port no server listens on.
    let nowhere = DatabasePool::new(&DatabaseConfig {
        url: "postgres://app@127.0.0.1:1/app?sslmode=disable".into(),
        ..Default::default()
    });
    let none = For::Caller(ability(|rules| {
        rules.can(Read, Author);
    }));
    let read = unit(nowhere.expect("a URL it takes"), none, async {
        let posts = || Repo::<Post>::scoped(Read);
        let titles = posts().group_by(Post::title).all().await?;
        Ok((posts().count().await?, posts().exists().await?, titles))
    });
    assert_eq!(read.await.expect("no row"), (0, false, Vec::new()));
}

/// Neither changes how many rows there are.
#[tokio::test]
async fn a_count_asks_for_no_order_and_for_nothing_beside_its_rows() {
    let lab = Lab::holding(BLOG).await;
    let titled = For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Post).fields((Post::id, Post::title));
    }));
    let read = unit(lab.pool(), titled, async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::slug.asc());
        let beside = || posts().with(Post::author).limit(4);
        assert_eq!(forbidden(posts().all().await), ["slug"]);
        assert_eq!(forbidden(beside().all().await), ["slug", "author_id"]);
        let told = (posts().count().await?, beside().count().await?);
        assert_eq!(told, (6, 4));
        assert!(posts().exists().await? && beside().exists().await?);
        let drafts = posts().filter(Post::status.eq(PostStatus::Draft));
        assert_eq!(forbidden(drafts.count().await), ["status"]);
        let sent = Repo::<Post>::unscoped().order_by(Post::slug.asc()).limit(4);
        let sent = [sent.clone().count(), sent.limit(None).count()];
        Ok(sent.map(|count| {
            count
                .statement()
                .map(|sent| sent.text().contains("ORDER BY"))
        }))
    });
    let ordered = read.await.expect("how many");
    assert!(matches!(ordered, [Ok(false), Ok(false)]));
}

/// The sum, the average, the least and the greatest of `$column`, over the sales, over none, and
/// over the last three.
macro_rules! adds_up {
    ($column:ident: $sum:expr, $avg:expr, $least:expr, $most:expr, $last:expr) => {{
        let column = Sale::$column;
        let of_four = (column.sum(), column.avg(), column.min(), column.max());
        let told = sales().aggregate(of_four.clone()).await?;
        assert_eq!(told, (Some($sum), Some($avg), Some($least), Some($most)));
        let none = sales().filter(Sale::id.eq(0)).aggregate(of_four).await?;
        assert_eq!(none, (None, None, None, None));
        let last = sales().order_by(Sale::id.desc()).limit(3);
        assert_eq!(last.aggregate(column.sum()).await?, Some($last));
    }};
}

/// The least and the greatest of `$column`, which the first sale and the fourth hold.
macro_rules! ends_with {
    ($($column:ident),+) => {$(
        let (first, last) = (sale(1).await?.$column, sale(4).await?.$column);
        let ends = (Sale::$column.min(), Sale::$column.max());
        let told = sales().aggregate(ends.clone()).await?;
        assert_eq!(told, (Some(first), Some(last)));
        let none = sales().filter(Sale::id.eq(0)).aggregate(ends).await?;
        assert_eq!(none, (None, None));
    )+};
}

#[tokio::test]
async fn what_rows_add_up_to_is_answered_in_its_type() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let read = unit(lab.pool(), seller(), async {
        adds_up!(tiny: 10_i64, decimal("2.5"), 1_i8, 4_i8, 9);
        adds_up!(small: 100_i64, decimal("25"), 10_i16, 40_i16, 90);
        adds_up!(medium: 1000_i64, decimal("250"), 100_i32, 400_i32, 900);
        adds_up!(big: 10_000_i64, decimal("2500"), 1000_i64, 4000_i64, 9000);
        adds_up!(near: 5.0_f32, 1.25_f64, 0.5_f32, 2.0_f32, 4.5);
        adds_up!(exact: 2.5_f64, 0.625_f64, 0.25_f64, 1.0_f64, 2.25);
        adds_up!(price: decimal("15"), decimal("3.75"), decimal("1.5"), decimal("6"), decimal("13.5"));
        adds_up!(refund: decimal("6"), decimal("3"), decimal("2"), decimal("4"), decimal("6"));
        adds_up!(weight: 10_i64, decimal("2.5"), Grams(1), Grams(4), 9);
        ends_with!(note, host, day, hour, local, sold_at, bytes);

        // The nulls are none of what is counted, and nothing but nulls adds up to none.
        let counts = (
            Sale::id.count(),
            Sale::refund.count(),
            Sale::shop_id.count_distinct(),
            Sale::paid.count_distinct(),
            Sale::token.count_distinct(),
        );
        assert_eq!(sales().aggregate(counts.clone()).await?, (4, 2, 2, 2, 4));
        let none = sales().filter(Sale::id.eq(0));
        assert_eq!(none.aggregate(counts).await?, (0, 0, 0, 0, 0));
        let refunds = (Sale::refund.sum(), Sale::refund.avg(), Sale::refund.max());
        let unpaid = sales().filter(Sale::paid.eq(false));
        assert_eq!(unpaid.aggregate(refunds).await?, (None, None, None));

        // What is computed of a row adds up, and a sum is computed with in its turn.
        let (each, all) = (
            (Sale::price * Decimal::from(2)).sum(),
            Sale::price.sum() - Sale::refund.sum(),
        );
        let told = sales().aggregate((each, all, 10 - Sale::big.min())).await?;
        assert_eq!(told, (Some(decimal("30")), Some(decimal("9")), Some(-990)));
        let paid = expression!("sum({Sale::price}) FILTER (WHERE {Sale::paid})" as Option<Decimal>);
        sales().aggregate(paid).await
    });
    assert_eq!(read.await.expect("their sales"), Some(decimal("9")));
}

#[tokio::test]
async fn a_sum_past_its_range_is_refused() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    lab.execute("UPDATE sale SET big = 9223372036854775807 WHERE id = 1")
        .await;
    lab.execute("UPDATE sale SET price = 7e27 WHERE id < 3")
        .await;
    let summed = unit(lab.pool(), seller(), async {
        sales().aggregate(Sale::big.sum()).await
    });
    let summed = summed.await.expect_err("past an i64");
    assert!(
        matches!(summed, Failed::Repo(RepoError::Rejected(_))),
        "{summed:?}"
    );
    let summed = unit(lab.pool(), seller(), async {
        sales()
            .aggregate(Sale::price.sum() * Decimal::from(1000))
            .await
    });
    let Err(Failed::Repo(met)) = summed.await else {
        panic!("28 digits are held at most");
    };
    assert!(!format!("{met:?} {met}").contains("14000"), "{met:?}");
}

/// A text written by hand may add nothing up, and a sum of one is each row's.
#[tokio::test]
async fn what_rows_add_up_to_is_one_answer_or_none() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let each = || expression!("{Sale::big}" as i64);
    let several = || expression!("generate_series(1::int8, 3)" as i64);
    let (some, none) = ("several rows", "nothing");
    for (rows, asked, holds) in [
        (sales(), each(), some),
        (sales().filter(Sale::id.eq(0)), each(), none),
        (sales(), several(), some),
    ] {
        let told = unit(lab.pool(), seller(), async { rows.aggregate(asked).await });
        let Err(Failed::Repo(met)) = told.await else {
            panic!("no one answer is of them all");
        };
        let said = printed(&met);
        let holds = format!("what the statement computes holds {holds}");
        assert!(said.contains(&holds), "{said}");
        assert!(!said.contains("000"), "{said}");
    }
}

/// A count of no row is 0, and what is computed of it and of a sum is as missing as the sum.
#[tokio::test]
async fn what_is_computed_of_an_aggregate_is_missing_where_it_is() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let read = unit(lab.pool(), seller(), async {
        let (count, sum) = (|| Sale::id.count(), || Sale::big.sum());
        let after = (count() + sum(), count() - sum(), count() * sum());
        let before = (sum() + count(), sum() - count(), sum() * count());
        let none = || sales().filter(Sale::id.eq(0));
        assert_eq!(none().aggregate(after.clone()).await?, (None, None, None));
        assert_eq!(none().aggregate(before.clone()).await?, (None, None, None));
        let told = sales().aggregate(after).await?;
        assert_eq!(told, (Some(10_004), Some(-9996), Some(40_000)));
        let told = sales().aggregate(before).await?;
        assert_eq!(told, (Some(10_004), Some(9996), Some(40_000)));
        // So is what a method computes of one.
        let day = || Sale::sold_at.max().date_in("UTC");
        assert_eq!(none().aggregate(day()).await?, None);
        assert!(sales().aggregate(day()).await?.is_some());
        let day_of_each = sales().group_by(Sale::org_id).with(day()).all().await?;
        assert!(matches!(day_of_each[..], [(1, Date { .. })]));
        // Of two counts, and of a group, which holds a row, nothing is missing.
        assert_eq!(none().aggregate(count() + count()).await?, 0);
        let by_org = sales().group_by(Sale::org_id).with(count() + sum());
        let by_org: Vec<(i64, i64)> = by_org.all().await?;
        assert_eq!(by_org, [(1, 10_004)]);
        let refund = || Sale::refund.max();
        let refunded = sales().filter(Sale::paid.eq(false)).group_by(Sale::org_id);
        let refunded: Vec<(i64, Option<Decimal>)> =
            refunded.with(Sale::price.sum() + refund()).all().await?;
        assert_eq!(refunded, [(1, None)]);
        Ok(())
    });
    read.await.expect("their sales");
}

/// What makes a server read a few rows by each of its plans, in parallel first.
pub(crate) const PLANS: [&str; 6] = [
    "parallel_setup_cost = 0",
    "parallel_tuple_cost = 0",
    "min_parallel_table_scan_size = 0",
    "enable_hashjoin = off",
    "enable_nestloop = off",
    "debug_parallel_query = on",
];

/// Have each session opened from now on run under `setting`.
pub(crate) async fn set(lab: &mut Lab, setting: &str) {
    let set = format!("ALTER DATABASE %I SET {setting}");
    let set = format!("DO $$ BEGIN EXECUTE format('{set}', current_database()); END $$");
    lab.execute(&set).await;
}

#[tokio::test]
async fn a_row_out_of_reach_fails_no_aggregate() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    // The sales of org 2 weigh nothing.
    let share = || expression!("100 / {Sale::weight}" as i64);
    for plan in PLANS {
        set(&mut lab, plan).await;
        for (who, rows, sum) in [(seller as fn() -> For, 4, 208), (shopkeeper, 3, 183)] {
            let told = unit(lab.pool(), who(), async {
                let two = sales().order_by(share().desc()).limit(2);
                assert_eq!(two.aggregate(share().sum()).await?, Some(150));
                assert_eq!(sales().filter(share().gt(30)).count().await?, 3);
                let of_all = (
                    share().sum(),
                    share().max(),
                    share().count(),
                    share().count_distinct(),
                );
                sales().aggregate(of_all).await
            });
            let told = told.await.expect(plan);
            assert_eq!(told, (Some(sum), Some(100), rows, rows), "{plan}");
        }
    }
}

/// The greatest name of a select, or `none`: a title is never null.
fn titled<E>(name: RepoAggregate<Option<String>>) -> Expression<E, String> {
    expression!("coalesce({name}, 'none')" as String)
}

#[tokio::test]
async fn the_value_of_a_select_stands_wherever_one_does() {
    let lab = Lab::holding(BLOG).await;
    let who = For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Author, Post));
        org.can((Create, Update), Post);
    }));
    let read = unit(lab.pool(), who, async {
        // `ada` and `mal` are its authors, 1 and 5; 110 is by the one and 150 by the other.
        let authors = || Repo::<Author>::scoped(Read);
        let posts = || Repo::<Post>::scoped(Read);
        let ids = async |by: Condition<Post>| {
            let posts = posts().filter(by).order_by(Post::id.asc());
            posts.select(Post::id).all().await
        };
        let last = || authors().aggregate(Author::id.max());
        let none = || {
            authors()
                .filter(Author::id.lt(0))
                .aggregate(Author::id.max())
        };
        // Compared with, and on each side of a `!`: one of no row is a null, which nothing equals.
        assert_eq!(ids(Post::author_id.eq(last())).await?, [150]);
        assert_eq!(ids(Post::author_id.lt(authors().count())).await?, [110]);
        assert!(ids(Post::author_id.eq(none())).await?.is_empty());
        assert!(ids(!Post::author_id.eq(none())).await?.is_empty());
        let one = posts().filter(Post::id.eq(110));
        let banned = authors().filter(Author::banned.eq(one.clone().exists()));
        assert_eq!(banned.select(Author::id).all().await?, [5]);
        // In a slot, twice, computed with and chosen.
        let last_id = last();
        let between = condition!("{Post::author_id} BETWEEN {last_id} - 1 AND {last_id} + 1");
        assert_eq!(ids(between).await?, [140, 150]);
        let ahead = one.select((Post::id, Post::id + authors().count()));
        assert_eq!(ahead.one().await?, Some((110, 112)));
        // Of the groups of a select.
        let groups = posts().group_by(Post::author_id);
        let groups = groups.having(Post::author_id.max().lt(last())).all();
        assert_eq!(groups.await?, [Some(1), Some(2), Some(3), Some(4)]);
        // Set by each write.
        let first = || authors().filter(Author::id.lt(5));
        let name = || first().aggregate(Author::name.max());
        let set = Repo::<Post>::update(110).set(Post::title, titled(name()));
        assert_eq!(set.await?.title, "ada");
        let new = |slug: &str| {
            let (slug, title) = (slug.into(), "New".into());
            Repo::insert(NewPost { slug, title }).set(Post::author_id, 1)
        };
        let made = new("made").set(Post::title, titled(name())).await?;
        assert_eq!(made.title, "ada");
        let met = new("p120").or_update(Post::slug);
        let met = met.set(Post::title, titled(name())).await?;
        assert!(matches!(met, Upsertion::Updated(met) if met.title == "ada"));
        // A key is checked as the value given: what is computed is not known to be theirs.
        let key = nest_rs_database::atomic(async {
            Repo::<Post>::update(110).set(Post::author_id, last()).await
        });
        let key = format!("{:?}", key.await.expect_err("a refusal"));
        assert!(key.contains("a key is checked as the value given"), "{key}");
        Ok(())
    });
    read.await.expect("answers");
}
