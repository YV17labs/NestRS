//! Covers `src/entity_proof.rs` where the tables are not read: what is asked again, for how
//! long, and what is said of it.

use std::time::Duration;

use nest_rs_core::App;
use nest_rs_database::__private::DatabaseConfig;
use nest_rs_database::__private::target::{DATABASE, ORM};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::LogCapture;

use crate::postgres_peer::{Login, PostgresPeer, Refusal, Reply};

/// What the statement on the catalog alone says.
const CATALOG: &str = "nestrs.schemas";

const RETRYING: &str = "database unreachable — retrying within the connect budget";
const AGAIN: &str = "reading the tables again";

#[expect(dead_code, reason = "what its entity declares is read, never a row")]
mod blog {
    use nest_rs_core::module;
    use nest_rs_database::__private::DatabaseModule;
    use nest_rs_orm_macros::entity;

    #[module(imports = [DatabaseModule])]
    pub(super) struct BlogModule;

    #[entity]
    struct Post {
        id: i64,
    }
}

/// The text the boot on `peer` is refused with, the last causes included.
async fn refused(peer: &PostgresPeer, connect_timeout: Duration) -> String {
    let config = DatabaseConfig {
        connect_timeout,
        ..peer.config()
    };
    let app = App::builder()
        .provide(config)
        .module::<blog::BlogModule>()
        .build();
    let refused = app.await.err().expect("a refusal");
    let said: Vec<_> = refused.chain().skip(1).map(ToString::to_string).collect();
    said.join(": ").replace(&peer.endpoint(), "peer")
}

/// How many times the catalog was asked for.
fn asked(peer: &PostgresPeer) -> usize {
    let heard = peer.heard();
    let queries = heard.iter().flat_map(|heard| &heard.queries);
    queries.filter(|query| query.contains(CATALOG)).count()
}

#[tokio::test]
async fn tables_that_were_not_read_are_asked_for_again_where_that_may_clear() {
    let held = "another session holds one of its tables";
    let unread = "the catalog's answer does not read";
    let silent = "the database did not answer in time";
    let withheld = "database error 42501 on constraint \"posts_pkey\"";
    let logs = LogCapture::install();
    let cases = [
        (Reply::Refused(Refusal::error("55P03")), held, 1, true),
        // A column dropped as it is read answers a null no reader expects.
        (Reply::Done("SELECT 0"), unread, 1, true),
        // Then as above: the peer holds no table.
        (Reply::Lost, unread, 2, true),
        (Reply::Silent, silent, 1, false),
        (Reply::Refused(Refusal::error("42501")), withheld, 1, false),
    ];
    let clock = StillClock::hold();
    for (reply, line, connections, again) in cases {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![(CATALOG, reply)]);
        let said = || {
            let said = logs.find(ORM, AGAIN).into_iter().filter(|said| {
                let error = said.field("error").unwrap_or_default();
                said.level == "warn" && error.contains(&peer.endpoint())
            });
            said.count()
        };
        let waited = async {
            // Each attempt answered before the clock moves on to the next, then to the bound.
            for attempt in 1..=2 {
                if again {
                    clock.until(|| said() == attempt).await;
                } else {
                    clock.until(|| asked(&peer) == 1).await;
                }
                clock.advance(Duration::from_millis(510)).await;
            }
        };
        let (refused, ()) = tokio::join!(refused(&peer, Duration::from_secs(1)), waited);
        let line = format!("The tables of the database at peer/app were not read: {line}");
        assert_eq!(refused, line);
        assert_eq!(peer.accepted(), connections, "{line}");
        assert_eq!(asked(&peer) > 1, again, "{line}");
        assert_eq!(said(), if again { asked(&peer) } else { 0 }, "{line}");
    }
}

#[tokio::test]
async fn a_boot_waits_the_connect_timeout_once_for_the_pool_and_the_tables() {
    let (clock, logs) = (StillClock::hold(), LogCapture::install());
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.login = Login::Refused(Refusal::fatal("57P03", "starting up")));
    let waited = async {
        clock
            .until(|| !logs.find(DATABASE, RETRYING).is_empty())
            .await;
        peer.script(|script| script.login = Login::Taken);
        clock.advance(Duration::from_secs(6)).await;
        clock.until(|| !logs.find(ORM, AGAIN).is_empty()).await;
        clock.advance(Duration::from_secs(4)).await;
        clock.until(|| asked(&peer) > 1).await;
    };
    tokio::select! {
        line = refused(&peer, Duration::from_secs(10)) => {
            assert!(line.contains("were not read"), "{line}");
        }
        () = waited => panic!("the tables are asked for past the connect timeout"),
    }
}
