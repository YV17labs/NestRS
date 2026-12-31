//! Covers `src/draft/drafting.rs` and `rehearsal.rs` on an app of many tables, whose first migration
//! is drafted whole.

use std::any::TypeId;
use std::sync::OnceLock;

use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    ColumnInfo, ColumnName, EntityInfo, IndexInfo, OnDelete, RelationInfo, SqlType, Table,
};
use nest_rs_testing::LogCapture;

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
        stored: true,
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
            name: "by",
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

/// An app that comes from another tool drafts all of its tables at once.
#[tokio::test]
async fn a_table_is_read_as_it_is_made_and_as_another_points_to_it_and_never_again() {
    const COUNT: usize = 40;
    let logs = LogCapture::install();
    let entities = entities(COUNT);
    let mut bench = Bench::new("").await;
    let (files, said) = bench.drawn(&entities).await;
    assert_eq!((files.len(), said.len()), (1, COUNT), "{said:#?}");
    let read = |what: &str| -> usize {
        let readings = logs.find(ORM, "catalog read").into_iter();
        let read = readings.map(|reading| reading.field(what).expect(what));
        read.map(|read| read.parse::<usize>().expect(what)).sum()
    };
    // And whole three times: none stood at the first, whose entities were asked for.
    let (tables, asked) = (read("tables"), read("entities"));
    assert!(tables <= 4 * COUNT, "{tables} readings of a table");
    assert!(asked <= 5 * COUNT, "{asked} readings of an entity's");
}

/// Each table is slow to make here, so that a draft of any machine outlasts what it is silent for.
#[tokio::test]
async fn a_long_draft_says_how_far_it_is() {
    let logs = LogCapture::install();
    let entities = entities(TARGETS.len());
    let mut bench = Bench::new(
        "CREATE FUNCTION slow() RETURNS event_trigger LANGUAGE plpgsql AS $$
         BEGIN PERFORM pg_sleep(0.4); END $$;
         CREATE EVENT TRIGGER slow ON ddl_command_start WHEN TAG IN ('CREATE TABLE')
             EXECUTE FUNCTION slow();",
    )
    .await;
    bench.drawn(&entities).await;
    let told = logs.find(ORM, "drafting");
    let told = told.first().expect("it says that it is at work");
    let count = |what| told.field(what).expect(what).parse::<usize>().expect(what);
    assert_eq!(count("settled") + count("left"), entities.len());
}
