//! Covers `src/engines/postgres.rs`: what a connection opens with, as the server
//! receives it.

use std::time::Duration;

use nest_rs_database::__private::{DatabaseConfig, Pooler};

use crate::postgres_peer::{Heard, PostgresPeer, pool_on};

/// What the boot's connection opened with.
async fn opened(peer: &PostgresPeer, pooler: Option<Pooler>) -> Heard {
    let pool = pool_on(DatabaseConfig {
        statement_timeout: Duration::from_secs(20),
        pooler,
        ..peer.config()
    });
    pool.prove().await.expect("a peer that lets it in");
    peer.heard().remove(0)
}

#[tokio::test]
async fn a_session_opens_with_the_pools_bound_and_a_poolers_with_no_setting() {
    let peer = PostgresPeer::start().await;
    let heard = opened(&peer, None).await;
    assert_eq!(
        heard.parameter("options"),
        Some("-c statement_timeout=20000 -c client_connection_check_interval=1000")
    );
    assert_eq!(heard.parameter("application_name"), Some("nestrs"));

    let peer = PostgresPeer::start().await;
    let heard = opened(&peer, Some(Pooler::Transaction)).await;
    assert_eq!(heard.parameter("options"), None);
    assert_eq!(heard.parameter("extra_float_digits"), None);
}
