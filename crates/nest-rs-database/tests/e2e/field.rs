//! What a row holds of a group, all of it, some of it or none.

use nest_rs_database::__private::Condition;
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::{column_group, entity};

use crate::harness::{OnLease as _, empty, execute, pool};

#[column_group]
#[derive(PartialEq)]
struct Address {
    street: String,
    city: String,
    floor: Option<i32>,
}

#[entity]
struct Customer {
    id: i64,
    billing: Option<Address>,
}

#[tokio::test]
async fn a_group_is_read_whole_or_absent() {
    let database = empty().await;
    execute(
        &database,
        "CREATE TABLE customer (
             id bigint PRIMARY KEY, billing_street text, billing_city text, billing_floor integer
         );
         INSERT INTO customer VALUES
             (1, NULL, NULL, NULL), (2, 'Rue Bleue', 'Lyon', NULL), (3, 'Rue Bleue', 'Lyon', 2),
             (4, NULL, 'Lyon', NULL)",
    )
    .await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let address = || Address {
        street: "Rue Bleue".into(),
        city: "Lyon".into(),
        floor: None,
    };
    let readable = || Customer::id.ne(4);
    let select = |condition: Condition<Customer>| {
        let select = Repo::unscoped().filter(readable() & condition);
        select.order_by(Customer::id.asc())
    };

    let rows = select(Condition::always()).all_on(&mut lease).await;
    let held: Vec<_> = rows
        .expect("it reads")
        .into_iter()
        .map(|row| row.billing)
        .collect();
    let above = Address {
        floor: Some(2),
        ..address()
    };
    assert_eq!(held, [None, Some(address()), Some(above)]);

    let refused = Repo::unscoped()
        .filter(!readable())
        .all_on(&mut lease)
        .await;
    assert_eq!(
        refused.expect_err("a part of a group").to_string(),
        "`Customer.billing.street` reads text, and its column holds null"
    );

    let conditions: [(Condition<Customer>, &[i64]); 4] = [
        (Customer::billing.eq(address()), &[2]),
        (!Customer::billing.eq(address()), &[1, 3]),
        (Customer::billing.is_null(), &[1]),
        (Customer::billing.is_not_null(), &[2, 3]),
    ];
    for (place, (condition, ids)) in conditions.into_iter().enumerate() {
        let rows = select(condition)
            .all_on(&mut lease)
            .await
            .expect("it reads");
        let kept: Vec<i64> = rows.iter().map(|row| row.id).collect();
        assert_eq!(kept, ids, "condition {place}");
    }
}
