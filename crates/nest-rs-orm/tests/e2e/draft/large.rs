//! Covers `src/draft/drafting.rs` on an app of hundreds of tables, whose first migration is drafted
//! whole.

use std::any::TypeId;
use std::sync::OnceLock;
use std::time::Duration;

use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    ColumnInfo, ColumnName, EntityInfo, IndexInfo, OnDelete, RelationInfo, SqlType, Table,
};
use nest_rs_testing::LogCapture;
use tokio::time::timeout;

use super::Bench;

/// The tables the others point to.
static POINTED: OnceLock<Vec<&'static EntityInfo>> = OnceLock::new();

fn pointed<const N: usize>() -> &'static EntityInfo {
    POINTED.get().expect("the entities are made")[N]
}

const TARGETS: [fn() -> &'static EntityInfo; 4] =
    [pointed::<0>, pointed::<1>, pointed::<2>, pointed::<3>];

fn leak<T>(held: Vec<T>) -> &'static [T] {
    Box::leak(held.into_boxed_slice())
}

fn column(name: &'static str, sql: SqlType) -> ColumnInfo {
    ColumnInfo {
        field: name,
        name: ColumnName::new(name),
        sql,
        size: None,
        nullable: false,
        generated: false,
        granted: false,
        filled: name == "id",
        given: name != "id",
    }
}

/// `count` entities of nine columns, four indexes and one relation each.
fn entities(count: usize) -> Vec<&'static EntityInfo> {
    const PLAIN: [&str; 7] = ["name", "slug", "city", "street", "phone", "mail", "note"];
    let columns = PLAIN.map(|name| column(name, SqlType::Text));
    let ids = ["id", "by_id"].map(|name| column(name, SqlType::BigInt));
    let columns = leak([&ids[..], &columns].concat());
    let made = (0..count).map(|at| {
        let name = Box::leak(format!("t{at}").into_boxed_str());
        let index = |columns, unique| IndexInfo { columns, unique };
        let relation = RelationInfo {
            key: 1,
            target: TARGETS[at % TARGETS.len()],
            to: None,
            on_delete: OnDelete::Restrict,
        };
        let entity = EntityInfo {
            id: TypeId::of::<OnceLock<()>>(),
            name,
            origin: module_path!(),
            table: Table::new(name),
            columns,
            key: &[0],
            created_at: None,
            updated_at: None,
            deleted_at: None,
            tenant: None,
            indexes: leak(vec![
                index(&[3], true),
                index(&[2, 4], false),
                index(&[5, 6], false),
                index(&[7], false),
            ]),
            relations: leak(vec![relation]),
            inverses: &[],
            constants: |_| {},
        };
        &*Box::leak(Box::new(entity))
    });
    let made: Vec<_> = made.collect();
    POINTED.get_or_init(|| made[..TARGETS.len()].to_vec());
    made
}

/// An app that comes from another tool drafts all of its tables at once: one more costs what
/// stands, never what is missing beside it.
#[tokio::test]
async fn three_hundred_tables_are_drafted_in_a_bounded_time_and_it_says_how_far_it_is() {
    const BOUND: Duration = Duration::from_secs(120);
    let logs = LogCapture::install_global();
    let entities = entities(300);
    let mut bench = Bench::new("").await;
    let drawn = timeout(BOUND, bench.drawn(&entities)).await;
    let (files, said) = drawn.expect("the time a table takes grows with what is missing");
    assert_eq!((files.len(), said.len()), (1, entities.len()), "{said:#?}");
    let told = logs.find(ORM, "drafting");
    assert!(!told.is_empty(), "nothing said it was at work");
}
