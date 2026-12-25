//! What a field standing over several columns says of each, and asks of them together.

use nest_rs_database::__private::{BelongsTo, Condition, Entity as _, IndexInfo, Timestamp, Value};
use nest_rs_orm::__private::{Repo, unqualified};
use nest_rs_orm_macros::{column_enum, column_group, column_type, entity};

#[column_group]
struct Address {
    street: String,
    city: String,
    floor: Option<i32>,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Customer {
    id: i64,
    shipping: Address,
    #[column(name = "bill")]
    billing: Option<Address>,
}

#[test]
fn a_group_is_its_columns() {
    let columns = Customer::info().columns.iter();
    let columns: Vec<_> = columns
        .map(|column| (column.name.to_string(), column.nullable))
        .collect();
    let columns: Vec<_> = columns
        .iter()
        .map(|(name, null)| (&**name, *null))
        .collect();
    assert_eq!(
        columns,
        [
            ("id", false),
            ("shipping_street", false),
            ("shipping_city", false),
            ("shipping_floor", true),
            ("bill_street", true),
            ("bill_city", true),
            ("bill_floor", true),
        ]
    );

    let address = |floor| Address {
        street: "Rue Bleue".into(),
        city: "Lyon".into(),
        floor,
    };
    let text = |text: &str| Value::Text(text.into());
    let whole = || vec![text("Rue Bleue"), text("Lyon")];
    let ground = address(None);
    let conditions: [(Condition<Customer>, &str, Vec<Value>); 4] = [
        (
            Customer::shipping.city.eq("Lyon"),
            r#"t1."shipping_city" = $1::text"#,
            vec![text("Lyon")],
        ),
        (
            Customer::shipping.eq(&ground),
            r#"(t1."shipping_street" = $1::text AND t1."shipping_city" = $2::text AND t1."shipping_floor" IS NULL)"#,
            whole(),
        ),
        (
            Customer::billing.eq(address(Some(3))),
            r#"(t1."bill_street" = $1::text AND t1."bill_street" IS NOT NULL AND t1."bill_city" = $2::text AND t1."bill_city" IS NOT NULL AND t1."bill_floor" = $3::integer AND t1."bill_floor" IS NOT NULL)"#,
            [whole(), vec![Value::Int(3)]].concat(),
        ),
        (
            Customer::billing.is_null(),
            r#"(t1."bill_street" IS NULL AND t1."bill_city" IS NULL AND t1."bill_floor" IS NULL)"#,
            vec![],
        ),
    ];
    for (condition, operand, values) in conditions {
        let select = Repo::unscoped().order_by(Customer::billing.city.asc().nulls_last());
        let statement = select.filter(condition).statement().unwrap();
        let text = unqualified(statement.text());
        let (_, written) = text.split_once(" WHERE ").expect("a filter");
        let (written, _) = written.split_once(" ORDER BY ").expect("an order");
        assert_eq!((written, statement.values()), (operand, &*values));
    }
}

/// The names a macro would give its own parameters.
mod named_as_a_parameter {
    use super::{column_enum, column_group, column_type};

    #[column_type(String)]
    pub(super) struct E(String);

    impl From<String> for E {
        fn from(text: String) -> Self {
            Self(text)
        }
    }

    #[column_enum]
    pub(super) enum N {
        North,
    }

    #[column_group]
    pub(super) struct T {
        pub(super) east: E,
        pub(super) north: N,
    }
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Place {
    id: i64,
    at: named_as_a_parameter::T,
}

#[test]
fn a_member_s_type_bears_any_name() {
    let north = Place::at.north.eq(named_as_a_parameter::N::North);
    let east = Place::at.east.contains("st");
    let statement = Repo::unscoped().filter(north & east).statement().unwrap();
    let text = unqualified(statement.text());
    let (_, written) = text.split_once(" WHERE ").expect("a filter");
    assert_eq!(
        written,
        r#"(t1."at_north" = $1::text AND t1."at_east" ~~ $2::text)"#
    );
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(index(customer_id, email))]
struct Order {
    shipping: Address,
    #[column(key)]
    number: i64,
    #[column(unique)]
    email: String,
    customer_id: i64,
    customer: BelongsTo<Customer>,
    deleted_at: Option<Timestamp>,
}

#[test]
fn a_field_after_a_group_is_still_its_own_column() {
    let order = Order::info();
    let named = |places: &[usize]| -> Vec<_> {
        let names = places.iter().map(|place| order.columns[*place].name);
        names.map(|name| name.to_string()).collect()
    };
    assert_eq!(named(order.key), ["number"]);
    assert_eq!(named(&[order.relations[0].key]), ["customer_id"]);
    let indexes = order.indexes.iter();
    let indexes: Vec<_> = indexes
        .map(|IndexInfo { columns, unique }| (named(columns), *unique))
        .collect();
    assert_eq!(
        indexes,
        [
            (vec!["email".into()], true),
            (vec!["customer_id".into(), "email".into()], false),
        ]
    );

    let orders = Repo::<Order>::unscoped().order_by(Order::email.asc());
    let statement = orders.statement().unwrap();
    let text = unqualified(statement.text());
    let (_, written) = text.split_once(" WHERE ").expect("a filter");
    assert_eq!(
        written,
        r#"t1."deleted_at" IS NULL ORDER BY t1."email" ASC, t1."number" ASC"#
    );
}
