//! Covers `src/repo_group_by.rs`: rows answered group by group.

use nest_rs_authz::{Read, Update};
use nest_rs_database::__private::{Date, Decimal, Expression, Rows, Statement};
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{condition, expression};

use crate::blog::{For, ability, unit};
use crate::lab::Lab;
use crate::repo_aggregate::{PLANS, decimal, sales, seller, set, shopkeeper};
use crate::sales::{SALES, Sale, Shop, Stage};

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
                // A sum of integers is cast of the rows it adds up alone.
                rows.group_by(Sale::stage)
                    .with(Sale::price.sum())
                    .with(Sale::weight.sum())
                    .statement(),
            ]
        };
        // The order of the rows is none of a group's.
        let theirs = of(sales().order_by(Sale::id.asc()));
        let every = || Repo::<Sale>::unscoped().order_by(Sale::id.asc());
        let asked = of(every().filter(Sale::org_id.eq(1)));
        // No shop is ever deleted.
        let shops = || Repo::<Shop>::unscoped().limit(None);
        let by_share = |shops: RepoSelect<Shop>| {
            let shops = shops.group_by(expression!("100 / {Shop::id}" as i64));
            shops.statement()
        };
        let of_shops = [
            by_share(shops()),
            by_share(shops().filter(Shop::org_id.eq(1))),
        ];
        Ok((theirs, of(every()), asked, of_shops))
    });
    let (theirs, every, asked, of_shops) = read.await.expect("statements");
    let fenced = |sent: Result<Statement, RepoError>| {
        let sent = sent.expect("a statement");
        assert!(
            !sent.text().contains(r#"ORDER BY t2."id""#),
            "{}",
            sent.text()
        );
        sent.text().contains(" OFFSET 0")
    };
    // Whoever reads: a deleted row is out of reach, and so is one their own filter leaves out.
    for sent in [theirs, every, asked] {
        assert_eq!(sent.map(fenced), [true, true, true, true, false]);
    }
    assert_eq!(of_shops.map(fenced), [false, true]);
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
        // Everyone's, by a filter of theirs alone.
        let read = unit(lab.pool(), For::Job, async {
            let of_org = Sale::shop.has(Shop::org_id.eq(1));
            let rows = Repo::<Sale>::unscoped().filter(of_org);
            let rows = rows.group_by(Sale::weight);
            let rows = rows.having(condition!("100 / {Sale::weight} > 40"));
            Ok(rows.all().await?.len())
        });
        assert_eq!(read.await.expect(plan), 2);
    }
}

/// What is true of each: neither the column, nor a computed key, is a key as the order says it.
const NO_KEY: &str = "an order of groups goes by one of their keys as `.group_by(…)` takes it, by \
                      what is computed of columns that are keys, or by what they add up to";

#[tokio::test]
async fn an_order_of_groups_goes_by_a_key_of_theirs() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let by_day = || sales().group_by((Sale::day, Sale::note));
    let lower = || Sale::note.ignore_case();
    let by_note = || sales().group_by(lower());
    let upper = || -> Expression<Sale, String> { expression!("upper({Sale::note})" as String) };
    let read = unit(lab.pool(), seller(), async {
        // What is computed of the keys alone is one of the group's.
        let lowest = by_day().order_by(lower().desc());
        assert_eq!(lowest.all().await?.len(), 4);
        // A computed key is a value of its own, which an aggregate alone is computed of.
        assert_eq!(by_note().order_by(lower().asc()).all().await?.len(), 4);
        let most = by_note().order_by(upper().max().desc());
        assert_eq!(most.all().await?.len(), 4);
        Ok(())
    });
    read.await.expect("their sales");
    let refused = unit(lab.pool(), seller(), async {
        let text: Expression<Sale, String> = expression!("{Sale::note} || {Sale::big}" as String);
        for refused in [
            by_day().order_by(Sale::id.asc()).all().await.map(drop),
            by_day().order_by(text.asc()).all().await.map(drop),
            by_note().order_by(upper().asc()).all().await.map(drop),
        ] {
            let refused = refused.expect_err("no key of theirs");
            assert!(matches!(refused, RepoError::Other { .. }), "{refused:?}");
            assert!(refused.to_string().contains(NO_KEY), "{refused}");
        }
        Ok(())
    });
    refused.await.expect("nothing was sent");
}

/// Asked inside the select, a text that reads no column of the group would add up the rows of that one.
#[tokio::test]
async fn what_a_group_adds_up_to_is_looked_for_in_a_select_as_in_a_list() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let read = unit(lab.pool(), seller(), async {
        let having = |asked| sales().group_by(Sale::stage).having(asked).all();
        let ids = || sales().filter(Sale::id.eq(3)).select(Sale::id);
        let by_hand = || -> Expression<Rows<Sale>, i64> { expression!("count(*)" as i64) };
        assert_eq!(having(by_hand().is_in(ids())).await?, [Stage::Sent]);
        assert_eq!(having(by_hand().not_in([3])).await?, [Stage::Packed]);
        let count = Sale::id.count();
        assert_eq!(having(count.not_in(ids())).await?, [Stage::Packed]);
        let some = || -> Expression<Rows<Sale>, i64> {
            expression!("count(*) FILTER (WHERE {Sale::id} > 0)" as i64)
        };
        assert_eq!(having(some().not_in(ids())).await?, [Stage::Packed]);
        for asked in [by_hand().not_in(ids()), !by_hand().is_in(ids())] {
            assert_eq!(having(asked).await?, [Stage::Packed]);
        }
        // Of none it is none, a null too: no sale of a stage packed was refunded.
        let none = || sales().filter(Sale::id.eq(0)).select(Sale::refund);
        let refund = || Sale::refund.max();
        assert_eq!(having(refund().not_in(none())).await?.len(), 2);
        let some = || sales().filter(Sale::id.gt(0)).select(Sale::refund);
        assert_eq!(having(refund().not_in(some())).await?.len(), 0);
        Ok(())
    });
    read.await.expect("their sales");
}

/// A lock looks in a select another way, which adds up nothing, and a select that groups inside leaves
/// the groups around theirs.
#[tokio::test]
async fn a_group_looks_in_a_select_wherever_it_stands() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let keeper = For::Caller(ability(|rules| {
        rules.tenant(1).can((Read, Update), Sale);
    }));
    let read = unit(lab.pool(), keeper, async {
        let three = || sales().filter(Sale::id.eq(3)).select(Sale::id);
        let by_hand = || -> Expression<Rows<Sale>, i64> { expression!("count(*)" as i64) };
        let count = || Sale::id.count();
        // Three were sent, and one was packed.
        for (asked, met) in [
            (by_hand().is_in(three()), 3),
            (!by_hand().is_in(three()), 1),
            (by_hand().not_in(three()), 1),
            (!by_hand().not_in(three()), 3),
            (count().is_in(three()), 3),
            (count().not_in(three()), 1),
        ] {
            let of_stage = Sale::stage.is_in(sales().group_by(Sale::stage).having(asked));
            let locked = sales().filter(of_stage.clone()).for_update().all();
            assert_eq!(locked.await?.len(), met);
            let shared = sales().filter(of_stage.clone()).for_share().all();
            assert_eq!(shared.await?.len(), met);
            let paid = Repo::<Sale>::update_many(of_stage).set(Sale::paid, true);
            assert_eq!(paid.await?, met as u64);
        }
        let of_a_stage = || {
            let ids = sales().group_by(Sale::id);
            ids.having(by_hand().is_in(sales().filter(Sale::id.eq(1)).select(Sale::id)))
        };
        let both = sales()
            .group_by(Sale::stage)
            .having(Sale::id.max().is_in(of_a_stage()))
            .having(by_hand().not_in(three()));
        assert_eq!(both.all().await?, [Stage::Packed]);
        Ok(())
    });
    read.await.expect("their sales");
}
