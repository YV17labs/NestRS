//! Covers `src/direct_dialer.rs`: a session is held on the server itself, so a URL
//! going through a pooler is refused in one sentence, whenever that shows.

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
