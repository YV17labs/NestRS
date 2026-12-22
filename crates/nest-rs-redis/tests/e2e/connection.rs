//! The shared connection against a live Redis — the branches a local listener
//! cannot reach, because they need a server that answers: one that refuses
//! (credentials, a database index, an ACL), one that answers with what may
//! clear (busy, loading, failing over) and then serves, one with a single
//! client slot left, one that holds a command, one that vanishes behind a
//! network still accepting the dial, and one that drops every connection the
//! app holds. And the connection's page, which prescribes what each
//! topology's rule adds.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nest_rs_redis::{RedisConfig, RedisConnection, RedisError, RedisThrottlerStore, RedisTopology};
use nest_rs_testing::LogCapture;
use nest_rs_throttler::{Throttle, ThrottlerStore};

use crate::harness::connection::{
    NOT_READY, ScriptedRedis, answer, config, database_refused_at_once,
};
use crate::harness::no_attempt_retried;

/// Connect to `url`, which Redis refuses, and return the refusal once it is
/// shown to have come at once, as a refusal, naming the variable to fix.
async fn refused_at_once(url: String, case: &str) -> RedisError {
    let logs = LogCapture::install();
    let Err(error) = RedisConnection::connect(&config(url)).await else {
        panic!("{case} must not connect")
    };
    no_attempt_retried(&logs, case);
    assert!(
        matches!(error, RedisError::Refused { .. }),
        "{case}: {error}"
    );
    assert!(
        error
            .to_string()
            .contains(&nest_rs_config::var_name("redis", "URL")),
        "{case}: the error names the variable to fix: {error}",
    );
    error
}

/// A URL whose scheme declares a topology other than the one its server
/// serves fails the boot at once, naming both: a data node of the suite's
/// topology, and a sentinel when it has some, each named as the two others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_url_declaring_a_topology_its_server_does_not_serve_fails_at_once_naming_both() {
    let data = match crate::topology() {
        RedisTopology::Cluster => RedisTopology::Cluster,
        RedisTopology::Standalone | RedisTopology::Sentinel => RedisTopology::Standalone,
        other => panic!("the suite serves no {other} topology"),
    };
    let logs = LogCapture::install();
    let mut servers = vec![(crate::node_addresses(false).await.remove(0), data)];
    if crate::topology() == RedisTopology::Sentinel {
        servers.push((crate::named_hosts().remove(0), RedisTopology::Sentinel));
    }
    for (addr, serves) in servers {
        let one_server = crate::node_url(&addr);
        for declared in [
            RedisTopology::Standalone,
            RedisTopology::Sentinel,
            RedisTopology::Cluster,
        ] {
            if declared == serves {
                continue;
            }
            let url = match declared {
                RedisTopology::Standalone => one_server.clone(),
                RedisTopology::Sentinel => format!(
                    "{}?sentinelServiceName=nestrs",
                    one_server.replacen("://", "-sentinel://", 1)
                ),
                RedisTopology::Cluster => one_server.replacen("://", "-cluster://", 1),
                other => panic!("no scheme declares a {other} topology"),
            };
            let Err(refused) = RedisConnection::connect(&config(url.clone())).await else {
                panic!("{url} must not connect");
            };
            no_attempt_retried(&logs, &format!("{declared} at a {serves} server"));
            assert!(
                matches!(
                    &refused,
                    RedisError::TopologyMismatch { declared: d, serves: s, .. }
                        if *d == declared && *s == serves
                ),
                "{declared} at a {serves} server: {refused}"
            );
        }
    }
}

/// Credentials Redis refuses are not an outage. Retried as one, the boot spent
/// its whole budget and then told the operator to check the network and widen
/// the timeout.
#[tokio::test]
async fn credentials_redis_refuses_fail_the_boot_at_once_naming_them() {
    let url = crate::url_as(&crate::redis_url(), "", "nestrs-e2e-wrong-secret");
    let error = refused_at_once(url, "a password Redis does not accept").await;
    assert!(
        answer(&error).contains("authentication failed"),
        "the source says what Redis answered: {}",
        answer(&error),
    );
    let printed = nest_rs_testing::printed(&error);
    assert!(
        !printed.contains("nestrs-e2e-wrong-secret"),
        "and no reader sees the password: {printed}",
    );
}

/// The first database index Redis does not have — past the count the server
/// is configured with, so a test naming it holds whatever that count is.
async fn past_every_database() -> u8 {
    let databases: Vec<String> = redis::cmd("CONFIG")
        .arg("GET")
        .arg("databases")
        .query_async(&mut crate::connect().await)
        .await
        .expect("CONFIG GET databases");
    databases
        .get(1)
        .and_then(|count| count.parse().ok())
        .expect("a dev Redis keeps fewer than 256 databases")
}

/// A database index Redis does not have is refused on every attempt.
#[tokio::test]
async fn a_database_index_redis_does_not_have_fails_the_boot_at_once() {
    let count = past_every_database().await;
    let error = database_refused_at_once(
        config(crate::redis_url_on(count)),
        i64::from(count),
        "a database index out of range",
    )
    .await;
    assert!(
        answer(&error).contains("switch database"),
        "the source says what Redis answered: {}",
        answer(&error),
    );
}

/// config-1r2: an ACL user without `+select` on a URL naming a database — the
/// common least-privilege shape — was retried for the whole budget, because the
/// client drops the `NOPERM` from a refused `SELECT`, and then reported as a
/// Redis "not ready" told to widen the budget. It is refused at once, naming
/// the index.
#[tokio::test]
async fn an_acl_denying_select_fails_the_boot_at_once_naming_the_index() {
    const SECRET: &str = "nestrs-e2e-acl-select-secret";
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let user = format!("nestrs-e2e-no-select-{}-{nanos}", std::process::id());
    let mut admin = crate::connect().await;
    redis::cmd("ACL")
        .arg("SETUSER")
        .arg(&user)
        .arg("on")
        .arg(format!(">{SECRET}"))
        .arg("+@all")
        .arg("-select")
        .arg("~*")
        .query_async::<()>(&mut admin)
        .await
        .expect("ACL SETUSER");

    // Redis checks the ACL before it reads the index, so the `SELECT` names
    // one past every database: the test holds none, and only the ACL's answer
    // — `no permissions`, never `out of range` — passes the assertion below.
    let index = past_every_database().await;
    let url = crate::url_as(&crate::redis_url_on(index), &user, SECRET);
    let error =
        database_refused_at_once(config(url), i64::from(index), "an ACL user without +select")
            .await;
    redis::cmd("ACL")
        .arg("DELUSER")
        .arg(&user)
        .query_async::<i64>(&mut admin)
        .await
        .expect("ACL DELUSER");
    assert!(
        answer(&error).contains("no permissions"),
        "the source says what Redis answered: {}",
        answer(&error),
    );
    assert!(
        !format!("{error} {}", answer(&error)).contains(SECRET),
        "and neither shows the password: {error}",
    );
}

/// An ACL denying the boot's proof is refused on every attempt: the user
/// authenticates, and may not run the `PING` that proves the connection.
#[tokio::test]
async fn an_acl_denying_the_proof_fails_the_boot_at_once() {
    const SECRET: &str = "nestrs-e2e-acl-secret";
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let user = format!("nestrs-e2e-no-ping-{}-{nanos}", std::process::id());
    let mut admin = crate::connect().await;
    redis::cmd("ACL")
        .arg("SETUSER")
        .arg(&user)
        .arg("on")
        .arg(format!(">{SECRET}"))
        .arg("+@all")
        .arg("-ping")
        .query_async::<()>(&mut admin)
        .await
        .expect("ACL SETUSER");

    let url = crate::url_as(&crate::redis_url(), &user, SECRET);
    let logs = LogCapture::install();
    let outcome = RedisConnection::connect(&config(url)).await;
    redis::cmd("ACL")
        .arg("DELUSER")
        .arg(&user)
        .query_async::<i64>(&mut admin)
        .await
        .expect("ACL DELUSER");

    let Err(error) = outcome else {
        panic!("a user the ACL denies the proof must not connect")
    };
    no_attempt_retried(&logs, "a user the ACL denies the proof");
    assert!(matches!(error, RedisError::Refused { .. }), "{error}");
    assert!(
        answer(&error).contains("no permissions to run the 'ping' command"),
        "the source says what Redis answered: {}",
        answer(&error),
    );
    assert!(
        !format!("{error} {}", answer(&error)).contains(SECRET),
        "and neither shows the password: {error}",
    );
}

/// The budget's ceiling is a budget the kernel accepts: the socket's liveness
/// is set from it, and past the kernel's keepalive limit every dial failed with
/// `EINVAL` against a Redis that answered. Both waits are bounded below the
/// ceiling, so neither an absent Redis nor that regression holds the run for an
/// hour.
#[tokio::test]
async fn the_ceiling_budget_connects_and_serves() {
    crate::connect().await;
    let dialled = tokio::time::timeout(
        Duration::from_secs(30),
        RedisConnection::connect(&RedisConfig {
            url: crate::redis_url().into(),
            connect_timeout: Duration::from_secs(60 * 60),
            ..RedisConfig::default()
        }),
    )
    .await
    .expect("a Redis that answered the default budget answers the ceiling's at once");
    let mut conn = dialled.expect("a budget of an hour dials");
    redis::cmd("PING")
        .query_async::<()>(&mut conn)
        .await
        .expect("and serves");
}

/// How long the test waits for the connection to answer again once Redis
/// dropped it: a guard, so a connection never reopened fails rather than hang.
const RECOVERY: Duration = Duration::from_secs(30);

const LIMIT: Throttle = Throttle::new(1_000_000, Duration::from_secs(60));

/// Which holder of the connection, if any, could not reach Redis.
#[expect(
    clippy::map_err_ignore,
    reason = "the test names which holder failed; the cause is the next assertion's"
)]
async fn every_holder_answers(
    conn: &RedisConnection,
    throttler: &RedisThrottlerStore,
    key: &str,
) -> Result<(), &'static str> {
    // A count that failed, or a denial under a limit nothing reaches, is Redis
    // unreachable.
    if !throttler
        .hit(key, LIMIT)
        .await
        .is_ok_and(|decision| decision.allowed)
    {
        return Err("the rate limiter");
    }
    redis::cmd("PING")
        .query_async::<()>(&mut conn.clone())
        .await
        .map_err(|_| "a caller's own command")
}

/// Redis dropping the app's connection is survived without a reboot: the
/// client reopens it behind its holders, and the rate limiter and a caller's
/// own command answer again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_connection_answers_again_once_redis_drops_it() {
    let url = crate::redis_url_on(crate::DB_CONNECTION_DROP);
    let conn = RedisConnection::connect(&RedisConfig {
        url: url.clone().into(),
        ..RedisConfig::default()
    })
    .await
    .expect("connect to the isolated database");
    crate::flush(&mut conn.clone())
        .await
        .expect("start from an empty database");
    let throttler = RedisThrottlerStore::new(conn.clone());
    let key = crate::unique_key("reconnect");

    every_holder_answers(&conn, &throttler, &key)
        .await
        .expect("every holder answers before Redis drops anything");
    // A connection nothing reopens, on the same database: it is how this test
    // knows the drop took, so a recovery below is a reconnection and never a
    // drop that missed.
    let mut unmanaged = crate::suite_connection(&crate::bare_client(
        &crate::a_primary_url_on(crate::DB_CONNECTION_DROP).await,
    ))
    .await
    .expect("open a connection nothing reopens");
    redis::cmd("PING")
        .query_async::<()>(&mut unmanaged)
        .await
        .expect("the unmanaged connection answers before the drop");

    let dropped = crate::drop_every_connection_on(crate::DB_CONNECTION_DROP).await;
    assert!(
        dropped >= 2,
        "the app's connection and the unmanaged one must be dropped, dropped {dropped}",
    );
    assert!(
        redis::cmd("PING")
            .query_async::<()>(&mut unmanaged)
            .await
            .is_err(),
        "a connection nothing reopens stays dropped, or the drop did not take",
    );

    let started = Instant::now();
    let mut outcome = Err("nothing was tried");
    while started.elapsed() < RECOVERY {
        outcome = every_holder_answers(&conn, &throttler, &key).await;
        if outcome.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if let Err(holder) = outcome {
        panic!("{holder} still could not reach Redis {RECOVERY:?} after it dropped the connection");
    }

    crate::flush(&mut conn.clone())
        .await
        .expect("leave the isolated database empty");
}

/// What holds on one server alone: a double in front of it stands where a
/// Sentinel or Cluster deployment has several hosts.
mod standalone {
    use super::*;

    /// A Redis with one client slot left boots: the proof is closed before the
    /// connection the app keeps is opened. Held across it, every attempt needed two
    /// slots, and the boot spent its whole budget before blaming the network.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_redis_with_one_client_slot_left_boots() {
        let proxy = ScriptedRedis::start(Some(crate::redis_url()), Some(1)).await;
        let mut conn = RedisConnection::connect(&RedisConfig {
            connect_timeout: Duration::from_secs(5),
            ..crate::through(proxy.url())
        })
        .await
        .unwrap_or_else(|error| panic!("one free slot is enough to boot: {error:#}"));
        redis::cmd("PING")
            .query_async::<()>(&mut conn)
            .await
            .expect("the kept connection serves");
    }

    /// A command waiting on a connection the client is reopening still ends within
    /// the connect budget, as a timeout — which is what a reply timeout inside the
    /// client never covers, and why the bound exists.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_command_waiting_on_a_reconnection_that_never_answers_times_out_within_the_budget() {
        let proxy = crate::DarkeningProxy::start().await;
        let budget = Duration::from_millis(500);
        let mut conn = crate::connected(&RedisConfig {
            connect_timeout: budget,
            ..crate::through(proxy.url())
        })
        .await;
        redis::cmd("PING")
            .query_async::<()>(&mut conn)
            .await
            .expect("the connection answers through the proxy");

        proxy.go_dark();
        // Commands may still succeed until the client sees the drop; the first one
        // to fail is where it starts reopening the connection.
        let mut saw_the_drop = false;
        for _ in 0..50 {
            if redis::cmd("PING")
                .query_async::<()>(&mut conn)
                .await
                .is_err()
            {
                saw_the_drop = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            saw_the_drop,
            "the proxy going dark must drop the connection"
        );

        let error = redis::cmd("PING")
            .query_async::<()>(&mut conn)
            .await
            .expect_err("nothing answers once the proxy is dark");

        assert!(error.is_timeout(), "it fails as a timeout: {error}");
        let dials = proxy.dials_while_dark();
        assert!(
            dials >= 1,
            "the command waited on a reopened connection, not on the dropped one",
        );
        assert!(
            dials < crate::client_gives_a_reopen_up_after(),
            "and was cut at the budget, not after the client's own reconnection attempts: \
             {dials} dials by then",
        );
    }

    /// A command Redis holds fails at the budget, as a timeout — and the connection
    /// outlives it: the reply that arrives once Redis answers again goes to nobody,
    /// and the next command gets its own. The timeout says the answer did not come
    /// in time, never that the command did not run, and the held write lands.
    ///
    /// `CLIENT PAUSE WRITE` holds every client's writes, so the pause is lifted the
    /// moment the timeout is measured — `CLIENT UNPAUSE` is not a write, and gets
    /// through.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_command_redis_holds_fails_at_the_budget_and_the_connection_outlives_it() {
        let budget = Duration::from_millis(300);
        let mut conn = crate::connected(&RedisConfig {
            url: crate::redis_url().into(),
            connect_timeout: budget,
            ..RedisConfig::default()
        })
        .await;
        let mut admin = crate::connect().await;
        let key = crate::unique_key("held-write");

        // Past any stall the test meets, so the write ends by the budget alone.
        redis::cmd("CLIENT")
            .arg("PAUSE")
            .arg(30_000)
            .arg("WRITE")
            .query_async::<()>(&mut admin)
            .await
            .expect("CLIENT PAUSE WRITE");
        let started = Instant::now();
        // With an expiry, or a failure below would leave it for good.
        let held = redis::cmd("SET")
            .arg(&key)
            .arg("landed")
            .arg("EX")
            .arg(300)
            .query_async::<()>(&mut conn)
            .await;
        let took = started.elapsed();
        redis::cmd("CLIENT")
            .arg("UNPAUSE")
            .query_async::<()>(&mut admin)
            .await
            .expect("CLIENT UNPAUSE");

        let error = held.expect_err("a write Redis holds is ended by the budget");
        assert!(error.is_timeout(), "it fails as a timeout: {error}");
        assert!(
            took >= budget,
            "and at the budget, while Redis still held it: took {took:?}"
        );
        assert!(
            error
                .to_string()
                .contains(&nest_rs_config::var_name("redis", "CONNECT_TIMEOUT_SECS")),
            "naming the knob that sets it: {error}",
        );

        let landed: Option<String> = redis::cmd("GET")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .expect("the connection answers the next command");
        assert_eq!(
            landed.as_deref(),
            Some("landed"),
            "the held write ran once Redis answered again",
        );
        redis::cmd("DEL")
            .arg(&key)
            .query_async::<()>(&mut conn)
            .await
            .expect("DEL the probe");
    }

    /// A Redis that answers but is not ready — busy running a script past its
    /// threshold, loading its dataset, failing over, or answering a code the client
    /// does not know — is retried until it is, within the budget. `BUSY` and an
    /// unknown code used to fail the boot in milliseconds as a refusal, telling the
    /// operator to check the URL.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_redis_not_ready_yet_is_retried_until_it_serves() {
        for line in NOT_READY {
            // Database 0 takes no `SELECT`, so each answer meets the boot's proof;
            // the connection files nothing there.
            let proxy = ScriptedRedis::start(Some(crate::redis_url_on(0)), None).await;
            proxy.answer_with(Some(line));
            let ready = tokio::spawn({
                let answer = Arc::clone(&proxy.answer);
                async move {
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    *answer.lock().expect("answer lock") = None;
                }
            });
            let started = Instant::now();
            let outcome = RedisConnection::connect(&RedisConfig {
                connect_timeout: Duration::from_secs(10),
                ..crate::through(proxy.url())
            })
            .await;
            let took = started.elapsed();
            ready.await.expect("the proxy is made ready");
            let mut conn = outcome.unwrap_or_else(|error| panic!("{line}: {error:#}"));
            assert!(
                took >= Duration::from_millis(500),
                "{line}: the boot waited for Redis rather than connecting past it, took {took:?}"
            );
            redis::cmd("PING")
                .query_async::<()>(&mut conn)
                .await
                .expect("the kept connection serves");
        }
    }

    /// The one answer to a `SELECT` that clears — a server busy running a script —
    /// is retried until it serves, as it is at the proof.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_select_met_by_a_busy_server_is_retried_until_it_serves() {
        let proxy = ScriptedRedis::start(Some(crate::redis_url()), None).await;
        proxy.answer_with(Some(NOT_READY[0]));
        let ready = tokio::spawn({
            let answer = Arc::clone(&proxy.answer);
            async move {
                tokio::time::sleep(Duration::from_millis(600)).await;
                *answer.lock().expect("answer lock") = None;
            }
        });
        let started = Instant::now();
        // Any index but 0 makes the client send a `SELECT`.
        let outcome = RedisConnection::connect(&RedisConfig {
            connect_timeout: Duration::from_secs(10),
            ..crate::through(crate::url_on(&proxy.url(), crate::DB_SELECT_RETRIED))
        })
        .await;
        let took = started.elapsed();
        ready.await.expect("the proxy is made ready");
        let mut conn = outcome.unwrap_or_else(|error| panic!("{error:#}"));
        assert!(
            took >= Duration::from_millis(500),
            "the boot waited for Redis rather than connecting past it, took {took:?}"
        );
        redis::cmd("PING")
            .query_async::<()>(&mut conn)
            .await
            .expect("the kept connection serves");
    }
}

/// The connection's page prescribes what each topology adds, a block per
/// rule. Those blocks are otherwise read under Sentinel or on a Cluster alone,
/// by suites CI's one server never runs, so a page that moved or lost one
/// would stay green: this reads them on every run, and connects to nothing.
#[test]
fn the_connection_s_page_prescribes_what_each_topology_adds() {
    for role in [
        "sentinels",
        "Cluster",
        "KEDA on a Cluster",
        "KEDA's sentinels",
    ] {
        assert!(
            !crate::documented_acl(crate::CONNECTION_PAGE, role).is_empty(),
            "{} prescribes a rule for {role}",
            crate::CONNECTION_PAGE
        );
    }
}
