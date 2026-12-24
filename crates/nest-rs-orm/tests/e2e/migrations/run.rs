//! Covers `src/migrations/run.rs`: a database that is not there.

use nest_rs_testing::url_on;

use crate::child::Folder;
use crate::lab::{Lab, on_its_own};

/// A database no test created, dropped where a run did, however the test ends.
struct Missing {
    name: String,
    /// The lab's URL, through which it is dropped.
    admin: String,
}

impl Drop for Missing {
    fn drop(&mut self) {
        let drop = format!("DROP DATABASE IF EXISTS \"{}\" WITH (FORCE)", self.name);
        on_its_own(self.admin.clone(), drop);
    }
}

#[tokio::test]
async fn a_missing_database_is_created_in_development_alone_by_what_fills_it() {
    let mut lab = Lab::new().await;
    let named: Vec<(String,)> = lab.rows("SELECT current_database()::text").await;
    let missing = Missing {
        name: format!("{}_new", named[0].0),
        admin: lab.url().to_owned(),
    };
    let there = format!(
        "EXISTS (SELECT FROM pg_database WHERE datname = '{}')",
        missing.name
    );
    let folder = Folder::new(&[(
        "1_post",
        "CREATE TABLE post (n int);\n\n-- down\nDROP TABLE post;\n",
    )]);
    let migrate = folder.on(&url_on(lab.url(), &missing.name));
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
