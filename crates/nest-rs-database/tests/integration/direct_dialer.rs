//! Covers `src/direct_dialer.rs`: a session is held on the server itself, so a URL
//! going through a pooler is refused in one sentence, whenever that shows.

use std::fs;
use std::process::Command;

use nest_rs_config::var_name;
use nest_rs_database::__private::{DatabaseConfig, DirectDialer, Pooler};
use nest_rs_testing::printed;

use crate::postgres_peer::{Login, MARKED, MARKED_PASSWORD, MARKED_USER, PostgresPeer, Refusal};

const THROUGH_A_POOLER: &str = "nestrs test holds a session, and this URL goes through a pooler: \
                                give it Postgres's own address";

#[tokio::test]
async fn a_pooler_the_config_names_is_refused_before_anything_is_dialled() {
    let peer = PostgresPeer::start().await;
    let config = DatabaseConfig {
        pooler: Some(Pooler::Transaction),
        ..peer.config()
    };
    let refused = DirectDialer::new(&config, "nestrs test")
        .err()
        .expect("it lends no session")
        .to_string();
    assert!(refused.contains(THROUGH_A_POOLER), "{refused}");
    assert!(
        refused.contains(&var_name("database", "POOLER")),
        "{refused}"
    );
    assert_eq!(peer.accepted(), 0);
}

#[tokio::test]
async fn a_pooler_that_refuses_the_settings_or_ignores_them_is_refused() {
    let refuses = Refusal::fatal("08P01", "unsupported startup parameter: options");
    for login in [Login::Refused(refuses), Login::Taken] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.login = login);
        let dialer = DirectDialer::new(&peer.config(), "nestrs test").expect("a config it takes");
        let refused = dialer.open().await.expect_err("it lends no session");
        assert_eq!(refused.to_string(), THROUGH_A_POOLER);
        let printed = printed(refused.as_ref());
        for marked in [MARKED, MARKED_PASSWORD, MARKED_USER] {
            assert!(!printed.contains(marked), "{marked}: {printed}");
        }
        assert_eq!(peer.accepted(), 1, "no other attempt would clear it");
    }
}

/// What libpq reads to open `blog` as the pool does, over `tls`.
fn opening<'a>(tls: &[&'a str]) -> Vec<&'a str> {
    let to = [
        "PGDATABASE=blog",
        "PGGSSENCMODE=disable",
        "PGHOST=::1",
        "PGPASSWORD=p'w d",
        "PGPORT=5433",
        "PGUSER=app",
    ];
    let mut all = [&to[..], tls].concat();
    all.sort_unstable();
    all
}

#[test]
fn a_tool_is_lent_the_database_as_the_pool_opens_and_verifies_it() {
    let lent = |query: &str| {
        let url = format!("postgres://app:p'w%20d@[::1]:5433/blog{query}");
        let config = DatabaseConfig {
            url: url.as_str().into(),
            ..DatabaseConfig::default()
        };
        let dialer = DirectDialer::new(&config, "nestrs test").expect("a config it takes");
        let mut tool = Command::new("pg_dump");
        dialer.lends(&mut tool);
        assert_eq!(
            tool.get_args().count(),
            0,
            "anyone reads the words of a process"
        );
        let set = tool.get_envs().filter_map(|(name, value)| {
            let [name, value] = [name, value?].map(|text| text.to_str().expect("UTF-8"));
            Some(format!("{name}={value}"))
        });
        set.collect::<Vec<_>>()
    };
    let system = ["PGSSLMODE=verify-full", "PGSSLROOTCERT=system"];
    assert_eq!(lent(""), opening(&system));
    // Read as the pool reads them, before either opens anything.
    let kept = tempfile::tempdir().expect("a folder");
    let file = |name: &str| {
        let path = kept.path().join(name);
        fs::write(&path, "PEM").expect("it is written");
        path.display().to_string()
    };
    let [ca, cert, key] = ["ca.pem", "app.pem", "app.key"].map(file);
    let mutual = lent(&format!("?sslrootcert={ca}&sslcert={cert}&sslkey={key}"));
    let named = [
        format!("PGSSLCERT={cert}"),
        format!("PGSSLKEY={key}"),
        "PGSSLMODE=verify-full".to_owned(),
        format!("PGSSLROOTCERT={ca}"),
    ];
    assert_eq!(mutual, opening(&named.each_ref().map(String::as_str)));
    assert_eq!(lent("?sslmode=disable"), opening(&["PGSSLMODE=disable"]));
}
