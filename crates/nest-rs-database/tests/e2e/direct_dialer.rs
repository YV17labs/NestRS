//! Covers `src/direct_dialer.rs`: what a session opens with on a real server, a
//! statement cancelled from outside it, whether its server still holds it, and a
//! database that is created once.

use std::time::Duration;

use nest_rs_database::__private::{DatabaseConfig, DirectDialer, EngineError, ErrorClass};
use nest_rs_testing::{EphemeralDatabase, url_at, url_on, wait_for};
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Connection as _, Executor as _, Row as _};

use crate::harness::{asked, execute, notes};

const SETTINGS: [(&str, &str); 9] = [
    ("client_connection_check_interval", "1000"),
    ("idle_in_transaction_session_timeout", "0"),
    ("idle_session_timeout", "0"),
    ("lock_timeout", "0"),
    ("statement_timeout", "0"),
    ("tcp_keepalives_count", "3"),
    ("tcp_keepalives_idle", "5"),
    ("tcp_keepalives_interval", "2"),
    ("transaction_timeout", "0"),
];

fn dialer(url: impl Into<String>) -> DirectDialer {
    let config = DatabaseConfig {
        url: url.into().into(),
        ..DatabaseConfig::default()
    };
    DirectDialer::new(&config, "nestrs test").expect("a URL it takes")
}

/// The database at `url`, as the session names it.
fn name(url: &str) -> String {
    let said = dialer(url).database();
    let (name, _) = said.split_once(" on ").expect("a database on a server");
    name.to_owned()
}

/// Each of [`SETTINGS`], read back in the unit it is given in.
async fn settings(session: &mut PgConnection) -> Vec<(String, String)> {
    let names = SETTINGS.map(|(name, _)| format!("'{name}'")).join(", ");
    let read = AssertSqlSafe(format!(
        "SELECT name, setting FROM pg_settings WHERE name IN ({names}) ORDER BY name"
    ));
    let rows = session.fetch_all(sqlx::raw_sql(read)).await;
    rows.expect("its settings")
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect()
}

#[tokio::test]
async fn a_session_keeps_its_own_settings_whatever_the_database_sets() {
    let database = notes().await;
    let name = name(database.url());
    for (setting, _) in SETTINGS
        .into_iter()
        .filter(|(name, _)| name.ends_with("_timeout"))
    {
        execute(
            &database,
            &format!("ALTER DATABASE \"{name}\" SET {setting} = '1s'"),
        )
        .await;
    }
    let (mut session, _id) = dialer(database.url()).open().await.expect("it opens");
    let given = SETTINGS.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(settings(&mut session).await, given);
    session
        .execute("SET statement_timeout = '2s'; SET lock_timeout = '2s'; RESET ALL")
        .await
        .expect("a session sets what it likes");
    assert_eq!(settings(&mut session).await, given);
}

#[tokio::test]
async fn a_statement_is_cancelled_on_the_server_by_its_sessions_id() {
    let database = notes().await;
    let dialer = dialer(database.url());
    let (mut session, id) = dialer.open().await.expect("it opens");
    let sleeping = tokio::spawn(async move {
        let slept = session.execute("SELECT pg_sleep(30)").await;
        slept.expect_err("it is cancelled")
    });
    // A cancel that arrives before the statement does is lost.
    while !sleeping.is_finished() {
        dialer.cancel(&id).await.expect("it is asked");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let met = sleeping.await.expect("it answers");
    let code = met.as_database_error().and_then(|met| met.code());
    assert_eq!(code.as_deref(), Some("57014"));
}

/// A regression's bound, never a pace.
const WITHIN: Duration = Duration::from_secs(20);

#[tokio::test]
async fn a_session_is_held_and_cancelled_by_its_own_server_alone() {
    let database = notes().await;
    let name = name(database.url());
    let here = dialer(database.url());
    let (mut session, id) = here.open().await.expect("it opens");
    let held = || async { here.holds(&id, WITHIN).await.expect("it answers") };
    assert!(held().await);

    let absent = dialer(url_on(database.url(), format!("{name}_absent")));
    let refused = absent.holds(&id, WITHIN).await;
    assert!(refused.expect("a refusal is an answer"));
    let nobody = dialer(url_at(database.url(), "127.0.0.1:1"));
    let met = nobody.holds(&id, Duration::from_millis(200)).await;
    let met = met.expect_err("nobody answers");
    assert_eq!(met.class(), ErrorClass::Unreachable);

    const GATE: &str = "SELECT pg_advisory_lock(1)";
    let (mut gate, _id) = here.open().await.expect("it opens");
    gate.execute(GATE).await.expect("it is free");
    let waiting = tokio::spawn(async move { (session.execute(GATE).await, session) });
    let waits = "(SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event = 'advisory')";
    wait_for(WITHIN, || async { asked(&database, waits).await == 1 }).await;

    // Another server: one begun at another time.
    execute(
        &database,
        "CREATE FUNCTION public.pg_postmaster_start_time() RETURNS timestamptz \
         LANGUAGE sql AS 'SELECT to_timestamp(0)'",
    )
    .await;
    let path = format!("ALTER DATABASE \"{name}\" SET search_path = public, pg_catalog");
    execute(&database, &path).await;
    assert!(!held().await);
    here.cancel(&id).await.expect("it answers");
    let opened = gate.execute("SELECT pg_advisory_unlock(1)").await;
    opened.expect("it was held");
    let (ran, _session) = waiting.await.expect("it answers");
    ran.expect("another's statement goes on");
    execute(
        &database,
        &format!("ALTER DATABASE \"{name}\" RESET search_path"),
    )
    .await;
    assert!(held().await);

    execute(
        &database,
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = current_database() AND application_name = 'nestrs test'",
    )
    .await;
    wait_for(WITHIN, || async { !held().await }).await;
}

/// Drops the database a test had created, however the test ends.
struct Created<'a> {
    beside: &'a EphemeralDatabase,
    name: String,
}

impl Drop for Created<'_> {
    fn drop(&mut self) {
        let name = self.name.replace('"', "\"\"");
        let drop = format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)");
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(execute(self.beside, &drop));
        });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_absent_database_is_told_apart_and_created_once_by_two_at_a_time() {
    let database = notes().await;
    let created = Created {
        name: format!("{}_\"made\"", name(database.url())),
        beside: &database,
    };
    let dialer = dialer(url_on(database.url(), &created.name));
    let absent = dialer.open().await.expect_err("it is absent");
    let met = absent.downcast_ref::<EngineError>().expect("what it met");
    assert_eq!(met.class(), ErrorClass::UnknownDatabase);

    let (one, other) = tokio::join!(dialer.create_database(), dialer.create_database());
    let made = [one, other].map(|made| made.expect("both find it there"));
    assert_ne!(made[0], made[1], "one of them made it");

    let (session, _id) = dialer.open().await.expect("it opens");
    session.close().await.expect("a goodbye");
}
