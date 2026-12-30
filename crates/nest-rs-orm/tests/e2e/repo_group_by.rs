//! Covers `src/repo_group_by.rs`: rows answered group by group.

use nest_rs_database::__private::{Date, Decimal, Expression, Rows, Statement};
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{condition, expression};

use crate::blog::{For, unit};
use crate::lab::Lab;
use crate::repo_aggregate::{PLANS, decimal, sales, seller, set, shopkeeper};
use crate::sales::{SALES, Sale, Stage};

fn date(text: &str) -> Date {
    text.parse().expect("a day")
}

#[tokio::test]
async fn groups_answer_their_keys_and_what_they_add_up_to() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let read = unit(lab.pool(), seller(), async {
        // A total is never null in a group, but where its column may be.
        let by_stage: Vec<(Stage, i64, Decimal, Option<Decimal>)> = sales()
            .group_by(Sale::stage)
            .with(Sale::id.count())
            .with(Sale::price.sum())
            .with(Sale::refund.max())
            .order_by(Sale::price.sum().desc())
            .all()
            .await?;
        let sent = (Stage::Sent, 3, decimal("13.5"), Some(decimal("4")));
        assert_eq!(by_stage, [sent, (Stage::Packed, 1, decimal("1.5"), None)]);

        // A null is a key like any other.
        let shop = Sale::shop_id;
        let by_shop = sales().group_by(shop).with(Sale::big.sum());
        let by_shop = by_shop.order_by(shop.asc().nulls_first());
        let of_shops = [(None, 4000), (Some(1), 3000), (Some(2), 3000)];
        assert_eq!(by_shop.all().await?, of_shops);

        // What an order leaves equal, the keys tell apart, in its direction.
        let same = || Sale::paid.count_distinct();
        let two = || sales().group_by((shop, Sale::stage)).with(same());
        let keyed = |(shop, stage, _): &(Option<i64>, Stage, i64)| (*shop, *stage);
        let read = two().order_by(same().asc()).all().await?;
        let read: Vec<_> = read.iter().map(keyed).collect();
        let ascending = [
            (Some(1), Stage::Packed),
            (Some(1), Stage::Sent),
            (Some(2), Stage::Sent),
            (None, Stage::Sent),
        ];
        assert_eq!(read, ascending);
        let read = two().order_by(same().desc()).all().await?;
        let mut read: Vec<_> = read.iter().map(keyed).collect();
        read.reverse();
        assert_eq!(read, ascending);

        // A computed key holds a value of its own, and is told from its place.
        let day = || Sale::sold_at.date_in("Europe/Paris");
        let by_day = sales().group_by(day()).with(Sale::id.count());
        let days = [(date("2026-01-02"), 2), (date("2026-01-03"), 2)];
        assert_eq!(by_day.clone().order_by(day().asc()).all().await?, days);
        let last = by_day.clone().order_by(day().desc()).limit(1).all().await?;
        assert_eq!(last, days[1..]);
        let by_day = by_day.order_by(day().asc());
        assert_eq!(by_day.clone().one().await?.as_ref(), days.first());
        assert_eq!(by_day.offset(1).one().await?.as_ref(), days.last());

        // The bounds before it are of the rows, and so is their order.
        let last = sales().order_by(Sale::id.desc()).limit(3);
        let of_three = last.group_by(shop).with(Sale::id.max());
        let of_three = of_three.order_by(Sale::id.max().asc()).all().await?;
        assert_eq!(of_three, [(Some(1), 2), (Some(2), 3), (None, 4)]);

        // What a source writes of them is one member more, and an order, once it says whose it is.
        let paid = || expression!("count(*) FILTER (WHERE {Sale::paid})" as i64);
        let ordered: Expression<Rows<Sale>, i64> = paid();
        let by_paid = sales().group_by(Sale::stage).with(paid());
        let by_paid = by_paid.order_by(ordered.desc()).all().await?;
        assert_eq!(by_paid, [(Stage::Sent, 2), (Stage::Packed, 0)]);

        // Which groups there are is asked of them, and distinct values are groups of nothing more.
        let several = sales()
            .group_by(shop)
            .with(Sale::id.count())
            .having(condition!("count(*) FILTER (WHERE {Sale::paid}) > 0"))
            .having(Sale::id.count().gt(1));
        assert_eq!(several.all().await?, [(Some(1), 2)]);
        let stages = sales().group_by(Sale::stage);
        let stages = stages.order_by(Sale::stage.in_order_of([Stage::Sent, Stage::Packed]));
        assert_eq!(stages.all().await?, [Stage::Sent, Stage::Packed]);
        Ok(())
    });
    read.await.expect("their sales");
}

/// What one row may fail reads those within reach alone, whatever a server moves below them; what
/// none may, the table.
#[tokio::test]
async fn a_group_is_fenced_where_a_row_may_fail_it() {
    let lab = Lab::new().await;
    let read = unit(lab.pool(), seller(), async {
        let of = |rows: RepoSelect<Sale>| {
            let failing = condition!("100 / {Sale::weight} > 40");
            [
                rows.clone().group_by(share()).statement(),
                rows.clone()
                    .group_by(Sale::stage)
                    .with(share().sum())
                    .statement(),
                rows.clone()
                    .group_by(Sale::weight)
                    .having(failing)
                    .statement(),
                rows.clone()
                    .group_by(Sale::weight)
                    .order_by(share().asc())
                    .statement(),
                rows.group_by(Sale::stage)
                    .with(Sale::price.sum())
                    .statement(),
            ]
        };
        // The order of the rows is none of a group's.
        let theirs = of(sales().order_by(Sale::id.asc()));
        Ok((theirs, of(Repo::<Sale>::unscoped().limit(None))))
    });
    let (theirs, everyones) = read.await.expect("statements");
    let fenced = |sent: Result<Statement, RepoError>| {
        let sent = sent.expect("a statement");
        assert!(
            !sent.text().contains(r#"ORDER BY t2."id""#),
            "{}",
            sent.text()
        );
        sent.text().contains(" OFFSET 0")
    };
    assert_eq!(theirs.map(fenced), [true, true, true, true, false]);
    assert_eq!(everyones.map(fenced), [false; 5]);
}

/// What a sale of 100 is of each gram: a sale of org 2 weighs nothing.
fn share() -> Expression<Sale, i64> {
    expression!("100 / {Sale::weight}" as i64)
}

#[tokio::test]
async fn a_row_out_of_reach_fails_no_group() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    for plan in PLANS {
        set(&mut lab, plan).await;
        for who in [seller as fn() -> For, shopkeeper] {
            let read = unit(lab.pool(), who(), async {
                let own = || sales().filter(Sale::id.lt(4) | Sale::id.gt(5));
                let key = own().group_by(share()).with(Sale::id.max());
                let key = key.order_by(share().asc()).all().await?;
                assert_eq!(key, [(33, 3), (50, 2), (100, 1)]);
                let added = own().group_by(Sale::stage).with(share().sum());
                let added = added.order_by(share().sum().desc()).all().await?;
                assert_eq!(added, [(Stage::Packed, 100), (Stage::Sent, 83)]);
                let having = own().group_by(Sale::weight);
                let having = having.having(condition!("100 / {Sale::weight} > 40"));
                assert_eq!(having.all().await?.len(), 2);
                let order = own().group_by(Sale::weight).with(Sale::id.max());
                let order = order.order_by(share().desc()).all().await?;
                let order: Vec<i64> = order.into_iter().map(|(_, id)| id).collect();
                assert_eq!(order, [1, 2, 3]);
                Ok(())
            });
            read.await.expect(plan);
        }
    }
}

#[tokio::test]
async fn an_order_of_groups_goes_by_a_key_of_theirs() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let read = unit(lab.pool(), seller(), async {
        let by_day = || sales().group_by((Sale::day, Sale::note));
        let note = Sale::note;
        // What is computed of the keys alone is one of the group's.
        let lower = by_day().order_by(note.ignore_case().desc());
        assert_eq!(lower.all().await?.len(), 4);
        let text: Expression<Sale, String> = expression!("{Sale::note} || {Sale::big}" as String);
        for refused in [
            by_day().order_by(Sale::id.asc()),
            by_day().order_by(text.asc()),
        ] {
            let refused = refused.all().await.expect_err("no key of theirs");
            assert!(matches!(refused, RepoError::Other { .. }), "{refused:?}");
            let said = "an order of groups goes by a key of theirs, or by what they add up to";
            assert!(refused.to_string().contains(said), "{refused}");
        }
        Ok(())
    });
    read.await.expect("their sales");
}
