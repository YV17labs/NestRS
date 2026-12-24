//! Covers `src/testing.rs`: a server it cannot hold a session on is refused undialled.

use std::net::TcpListener;

use nest_rs_config::var_name;
use nest_rs_database::__private::{DatabaseConfig, Pooler};
use nest_rs_orm::__private::TestDatabase;

use crate::url;

#[tokio::test]
async fn a_url_unset_and_a_pooler_are_refused_naming_their_variable() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("it accepts at once");
    let pooled = DatabaseConfig {
        url: url(&listener).into(),
        pooler: Some(Pooler::Transaction),
        ..DatabaseConfig::default()
    };
    for (server, variable, why) in [
        (DatabaseConfig::default(), "URL", "has no default URL"),
        (pooled, "POOLER", "goes through a pooler"),
    ] {
        let refused = TestDatabase::create_with(server, &[]).await;
        let refused = format!("{:#}", refused.err().expect(why));
        let variable = var_name("database", variable);
        assert!(refused.contains(&variable), "{refused}");
        assert!(refused.contains(why), "{refused}");
        assert!(!refused.contains("s3cr3t"), "{refused}");
    }
    assert!(listener.accept().is_err(), "it dialled");
}
