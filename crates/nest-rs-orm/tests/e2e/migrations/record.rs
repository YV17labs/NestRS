//! Covers `src/migrations/record.rs`: the record is its owner's to write, whatever the
//! database gives other roles by default.

use sqlx::Executor as _;

use crate::child::Folder;
use crate::lab::{Lab, Role};

#[tokio::test]
async fn a_role_given_every_right_by_default_reads_the_record_and_writes_none_of_it() {
    let mut lab = Lab::new().await;
    let role = Role::new(&mut lab, "").await;
    for of in ["TABLES", "SEQUENCES"] {
        lab.execute(&format!(
            "ALTER DEFAULT PRIVILEGES GRANT ALL ON {of} TO \"{}\", PUBLIC",
            role.name
        ))
        .await;
    }
    let folder = Folder::new(&[(
        "1_a",
        "CREATE TABLE a (id bigint GENERATED ALWAYS AS IDENTITY);\n\n-- down\nDROP TABLE a;\n",
    )]);
    folder.on(lab.url()).run("up", 0);

    let mut other = crate::lab::session(&role.url()).await;
    for allowed in [
        "SELECT name FROM nestrs_migrations",
        "INSERT INTO a DEFAULT VALUES",
    ] {
        other.execute(allowed).await.expect(allowed);
    }
    for refused in [
        "INSERT INTO nestrs_migrations (name, checksum, environment) VALUES ('x', 'x', 'x')",
        "UPDATE nestrs_migrations SET checksum = 'x'",
        "DELETE FROM nestrs_migrations",
        "TRUNCATE nestrs_migrations",
        "SELECT setval(pg_get_serial_sequence('nestrs_migrations', 'place'), 9)",
        "SELECT nextval(pg_get_serial_sequence('nestrs_migrations', 'place'))",
    ] {
        let met = other.execute(refused).await.expect_err(refused);
        let code = met.as_database_error().and_then(|met| met.code());
        assert_eq!(code.as_deref(), Some("42501"), "{refused}");
    }
}
