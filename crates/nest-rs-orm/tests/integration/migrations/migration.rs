//! Covers `src/migrations/migration.rs` — what `migrations!` compiles is what
//! the one reader of a migration file reads.

use nest_rs_codegen::__private::{MigrationDown, MigrationFile, MigrationPart};
use nest_rs_orm::__private::{Down, Migration, Part, migrations};

const LIST: &[Migration] = migrations![
    "20260101_000000_create_post",
    "20260102_000000_index_post_title",
];

fn same(compiled: &Part, read: &MigrationPart) {
    assert_eq!(compiled.sql, read.sql);
    assert_eq!(compiled.line, read.line);
    assert_eq!(compiled.statements, read.statements);
}

#[test]
fn the_compiled_list_is_what_its_files_say() {
    assert_eq!(LIST.len(), 2);
    for migration in LIST {
        let path = format!("{}/sql/{}.sql", env!("CARGO_MANIFEST_DIR"), migration.name);
        let text = std::fs::read_to_string(path).expect("the file listed");
        let file = MigrationFile::read(&text).expect("a migration");
        assert_eq!(migration.outside, file.outside);
        same(&migration.up, &file.up);
        match (&migration.down, &file.down) {
            (Down::Sql(compiled), MigrationDown::Sql(read)) => same(compiled, read),
            other => panic!("both can be undone: {other:?}"),
        }
    }
}
