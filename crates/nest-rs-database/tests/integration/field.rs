//! What a field standing over several columns says of each, and asks of them together.

use nest_rs_database::__private::{Condition, Entity as _, Select, Value};
use nest_rs_orm_macros::{column_group, entity};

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
        let select = Select::unscoped().order_by(Customer::billing.city.asc().nulls_last());
        let statement = select.filter(condition).statement();
        let (_, written) = statement.text().split_once(" WHERE ").expect("a filter");
        let (written, _) = written.split_once(" ORDER BY ").expect("an order");
        assert_eq!((written, statement.values()), (operand, &*values));
    }
}
