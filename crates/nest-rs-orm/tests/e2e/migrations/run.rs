//! Covers `src/migrations/run.rs`: a database that is not there.

use nest_rs_orm::__private::TestDatabase;

use crate::child::Folder;
use crate::lab::{Lab, database_of, exists, server};

#[tokio::test]
async fn a_missing_database_is_created_in_development_alone_by_what_fills_it() {
    let mut lab = Lab::new().await;
    // Its name stays held, so a run killed here leaves what the next test to end drops.
    let missing = TestDatabase::create_with(server(), &[]).await;
    let missing = missing.expect("a second database");
    let name = database_of(missing.url());
    lab.execute(&format!("DROP DATABASE {name}")).await;
    let there = exists(&name);
    let folder = Folder::new(&[(
        "1_post",
        "CREATE TABLE post (n int);\n\n-- down\nDROP TABLE post;\n",
    )]);
    let migrate = folder.on(missing.url());
    for (environment, words) in [
        ("production", "up"),
        ("staging", "up"),
        ("development", "status"),
        ("development", "down"),
        ("development", "reset"),
    ] {
        let printed = migrate.within(environment).run(words, 1);
        assert!(printed.contains("has no database named"), "{printed}");
        assert!(!lab.is(&there).await, "{words} in {environment}");
    }
    let printed = migrate.run("up", 0);
    assert!(printed.contains("database created"), "{printed}");
    assert!(printed.contains("migration applied"), "{printed}");
    assert!(lab.is(&there).await);
    let printed = migrate.run("up", 0);
    assert!(!printed.contains("database created"), "{printed}");
}
