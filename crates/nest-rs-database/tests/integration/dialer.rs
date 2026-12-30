//! Covers `src/dialer.rs`: a connection logs in to no server it did not verify, a
//! boot is refused in one sentence saying what to do, and a password the server
//! refuses is read again from its file, once.

use std::time::Duration;

use nest_rs_config::{Config as _, ConfigService, Environment, var_name};
use nest_rs_database::__private::target::DATABASE;
use nest_rs_database::__private::{
    DatabaseConfig, DatabasePool, DirectDialer, ErrorClass, Lease, Pooler,
};
use nest_rs_testing::{LogCapture, TestAuthority, printed, url_as};

use crate::postgres_peer::{
    Login, MARKED, MARKED_PASSWORD, MARKED_USER, PostgresPeer, QUOTING, Refusal, config_at, pool_on,
};
use nest_rs_testing::__private::StillClock;

const RETRYING: &str = "database unreachable — retrying within the connect budget";
const READ_AGAIN: &str = "database password read again";
const NOT_TAKEN: &str = "database password read again and not taken";
const RENEWED: &str = "renewed-password";

/// How the boot refused `config`, nothing it prints or logs holding what the URL or
/// the server marked.
async fn refused(config: DatabaseConfig) -> String {
    refused_while(config, async |_| ()).await
}

/// The same, `meanwhile` run beside it, which hears what the boot logs.
async fn refused_while(config: DatabaseConfig, meanwhile: impl AsyncFnOnce(&LogCapture)) -> String {
    let logs = LogCapture::install();
    let pool = pool_on(config);
    let (proved, ()) = tokio::join!(pool.prove(), meanwhile(&logs));
    let refused = proved.expect_err("it is refused");
    let printed = printed(refused.as_ref());
    for marked in [MARKED, MARKED_PASSWORD, MARKED_USER] {
        assert!(!printed.contains(marked), "{marked}: {printed}");
        assert!(!logs.quotes(marked), "{marked}: {:#?}", logs.events());
    }
    format!("{refused:#}")
}

#[tokio::test]
async fn it_never_logs_in_to_a_server_it_does_not_verify() {
    for encrypts in [true, false] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.encrypts = encrypts);
        let refused = refused(config_at(peer.url_naming_no_authority())).await;
        assert!(peer.heard().is_empty(), "it sent its startup: {refused}");
        assert!(refused.contains("`sslrootcert`"), "{refused}");
    }
}

const PLAINTEXT: &str = "The database is reached in plaintext outside a dev profile: its queries and their results travel unencrypted";

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_database_reached_in_plaintext_is_said_in_a_deployment_whoever_opens_it() {
    const OFF: &str = "postgres://app:marked-password@db:5433/app?sslmode=disable";
    let opens: [fn(&DatabaseConfig); 2] = [
        |config| drop(DatabasePool::new(config).expect("a config that reads")),
        |config| drop(DirectDialer::new(config, "nestrs test").expect("a config it takes")),
    ];
    figment::Jail::expect_with(|jail| {
        for open in opens {
            for declared in ["production", "staging", ""] {
                jail.set_env(Environment::var_name(), declared);
                let logs = LogCapture::install();
                open(&config_at(OFF.to_owned()));
                let line = logs.expect_one(DATABASE, PLAINTEXT);
                assert_eq!(line.level, "warn");
                assert_eq!(line.field("endpoint").as_deref(), Some("db:5433"));
                assert!(!logs.quotes(MARKED_PASSWORD), "{:#?}", logs.events());
            }
            for (declared, url) in [
                ("development", OFF),
                ("production", "postgres://app@localhost/app?sslmode=disable"),
                (
                    "production",
                    "postgres:///app?host=/run/postgresql&user=app",
                ),
                ("production", "postgres://app@db/app"),
            ] {
                jail.set_env(Environment::var_name(), declared);
                let logs = LogCapture::install();
                open(&config_at(url.to_owned()));
                logs.expect_none(DATABASE, PLAINTEXT);
            }
        }
        let pooled = DatabaseConfig {
            pooler: Some(Pooler::Transaction),
            ..config_at(OFF.to_owned())
        };
        let logs = LogCapture::install();
        assert!(DirectDialer::new(&pooled, "nestrs test").is_err());
        logs.expect_none(DATABASE, PLAINTEXT);
        Ok(())
    });
}

/// Makes `pem` the whole of the system's store inside `jail`: `SSL_CERT_FILE`
/// names a file holding it and `SSL_CERT_DIR` an empty folder, since cargo on
/// Linux hands every process it runs an `SSL_CERT_DIR` naming the platform's
/// folder, which the store reads beside the file.
fn stand_in_system_store(jail: &mut figment::Jail, pem: &str) {
    let file = jail.directory().join("system-store.pem");
    std::fs::write(&file, pem).expect("the store's file");
    let folder = jail.directory().join("system-store");
    std::fs::create_dir(&folder).expect("the store's folder");
    jail.set_env("SSL_CERT_FILE", file.display());
    jail.set_env("SSL_CERT_DIR", folder.display());
}

/// The system's store is read once per process, so it is stood in before the
/// one runtime of this test opens.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_url_naming_no_authority_verifies_to_the_systems() {
    figment::Jail::expect_with(|jail| {
        let authority = TestAuthority::new();
        stand_in_system_store(jail, authority.pem());
        tokio::runtime::Runtime::new()
            .expect("tokio runtime")
            .block_on(async {
                let peer = PostgresPeer::presenting(&authority, None).await;
                let pool = pool_on(config_at(peer.url_naming_no_authority()));
                pool.prove().await.expect("the store vouches");
            });
        Ok(())
    });
}

#[tokio::test]
async fn it_presents_the_client_certificate_the_url_names() {
    let (authority, clients) = (TestAuthority::new(), TestAuthority::new());
    let peer = PostgresPeer::presenting(&authority, Some(&clients)).await;
    let folder = tempfile::tempdir().expect("a folder");
    let (cert, key) = (
        folder.path().join("cert.pem"),
        folder.path().join("key.pem"),
    );
    let identity = clients.client("app");
    std::fs::write(&cert, identity.cert).expect("the certificate");
    std::fs::write(&key, identity.key).expect("the key");
    let url = format!(
        "{}&sslcert={}&sslkey={}",
        peer.url(),
        cert.display(),
        key.display()
    );
    let pool = pool_on(config_at(url));
    pool.prove().await.expect("the server knows it");
}

/// What a deployment meets: each is said once, tried once, and tells what to change.
#[tokio::test]
async fn a_boot_is_refused_at_once_with_what_to_change() {
    let variable = |key| var_name("database", key);
    let refusal = |code, words| Login::Refused(Refusal::fatal(code, words));
    for (login, bound, said) in [
        (
            refusal("28P01", QUOTING),
            "15000",
            format!(
                "does not let the user of {} in: check the user and the password it gives: \
                 database error 28P01",
                variable("URL")
            ),
        ),
        (
            refusal("28000", QUOTING),
            "15000",
            format!(
                "does not admit the user of {}: check that user, whom the server's `pg_hba.conf` \
                 may refuse from this address or without TLS: database error 28000",
                variable("URL")
            ),
        ),
        (
            refusal("3D000", QUOTING),
            "15000",
            format!(
                "has no database named \"app\": create it, or name another in {}: database error \
                 3D000",
                variable("URL")
            ),
        ),
        (
            refusal("08P01", "unsupported startup parameter: options"),
            "15000",
            format!(
                "is a pooler that takes no setting: write {}=transaction: ",
                variable("POOLER")
            ),
        ),
        (
            Login::Taken,
            "0",
            "`ALTER ROLE ... SET statement_timeout = '15s'`: the server gives its sessions no \
             `statement_timeout`"
                .to_owned(),
        ),
        (
            Login::Taken,
            "16000",
            "the server gives its sessions a `statement_timeout` of 16s".to_owned(),
        ),
        (
            refusal("42501", "permission denied"),
            "15000",
            "refused the connection: database error 42501: permission denied".to_owned(),
        ),
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| (script.login, script.bound) = (login, bound));
        let refused = refused(peer.config()).await;
        assert!(refused.contains(&said), "{said}\n{refused}");
        assert!(refused.contains(&peer.endpoint()), "{refused}");
        assert_eq!(peer.accepted(), 1, "no other attempt would clear it");
    }
    // Each language's own quotes, around what the server was sent.
    for quoting in [
        "« marked-by-the-server »",
        "„marked-by-the-server“",
        "“marked-by-the-server”",
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.login = refusal("42501", quoting));
        assert!(
            refused(peer.config())
                .await
                .ends_with("database error 42501")
        );
    }
}

/// A server that knows no `RETURNING old` would refuse one write after the other.
#[tokio::test]
async fn a_server_older_than_the_oldest_is_refused_as_it_opens() {
    for (version, refusal) in [
        (
            "17.9 (Debian 17.9-1.pgdg13+1)",
            Some("is PostgreSQL 17, and 18"),
        ),
        ("18.0", None),
        // It says none, and refuses the first statement asking for `old`.
        ("unnumbered", None),
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.version = version);
        let proved = peer.pool().prove().await.map_err(|met| format!("{met:#}"));
        match refusal {
            Some(said) => assert!(proved.expect_err(version).contains(said)),
            None => proved.expect(version),
        }
        assert_eq!(peer.accepted(), 1, "no other attempt would clear it");
    }
}

#[tokio::test]
async fn what_may_clear_is_tried_again_within_the_connect_timeout() {
    let clock = StillClock::hold();
    for (login, again, said) in [
        (
            Login::Refused(Refusal::fatal("53300", "sorry, too many clients already")),
            true,
            "has no connection left: lower ",
        ),
        (
            Login::Refused(Refusal::fatal(
                "57P03",
                "the database system is starting up",
            )),
            true,
            "check that it runs and that ",
        ),
        (Login::Silent, false, "did not answer within the 1s of "),
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.login = login);
        let config = DatabaseConfig {
            connect_timeout: Duration::from_secs(1),
            ..peer.config()
        };
        let refused = refused_while(config, async |logs| {
            let refusals =
                |count| clock.until(move || logs.find(DATABASE, RETRYING).len() == count);
            if again {
                refusals(1).await;
                clock.advance(Duration::from_millis(500)).await;
                refusals(2).await;
            } else {
                clock.until(|| peer.accepted() == 1).await;
            }
            clock.advance(Duration::from_millis(1_010)).await;
        })
        .await;
        assert!(refused.contains(said), "{said}\n{refused}");
    }
}

#[tokio::test]
async fn a_database_that_comes_back_within_the_connect_timeout_boots() {
    let logs = LogCapture::install();
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.login = Login::Refused(Refusal::fatal("57P03", "starting up")));
    let pool = peer.pool();
    let (proved, ()) = tokio::join!(pool.prove(), async {
        nest_rs_testing::wait_until(Duration::from_secs(10), || {
            !logs.find(DATABASE, RETRYING).is_empty()
        })
        .await;
        peer.script(|script| script.login = Login::Taken);
    });
    proved.expect("it came back");
}

/// A pool on `peer` whose URL is in a file, and that file.
fn from_a_file(peer: &PostgresPeer) -> (tempfile::NamedTempFile, DatabasePool) {
    let file = tempfile::NamedTempFile::new().expect("a file");
    std::fs::write(file.path(), peer.url()).expect("the URL");
    let path = file.path().to_str().expect("a UTF-8 path");
    let config = DatabaseConfig::from_env(
        &ConfigService::with_vars("database", [("URL_FILE", path)]),
        DatabaseConfig::default(),
    )
    .expect("it reads");
    (file, pool_on(config))
}

/// What three callers at once are answered.
async fn three(pool: &DatabasePool) -> [Result<Lease, ErrorClass>; 3] {
    let lease = async || pool.lease().await.map_err(|met| met.class());
    tokio::join!(lease(), lease(), lease()).into()
}

fn assert_no_password_logged(logs: &LogCapture) {
    for password in [MARKED_PASSWORD, RENEWED] {
        assert!(!logs.quotes(password), "{:#?}", logs.events());
    }
}

#[tokio::test]
async fn a_password_renewed_in_its_file_is_read_once_for_every_caller() {
    let logs = LogCapture::install();
    let peer = PostgresPeer::start().await;
    let (file, pool) = from_a_file(&peer);
    peer.script(|script| script.login = Login::Password(RENEWED));
    std::fs::write(file.path(), url_as(&peer.url(), MARKED_USER, RENEWED)).expect("the URL");

    let _held = three(&pool)
        .await
        .map(|lease| lease.expect("the renewed password"));
    assert_eq!(peer.accepted(), 6, "each dialled once more");
    assert_eq!(logs.expect_one(DATABASE, READ_AGAIN).level, "info");
    pool.lease().await.expect("the password in force");
    assert_eq!(peer.accepted(), 7, "the next dial starts from it");
    assert_no_password_logged(&logs);
}

/// The file holds nothing new, nothing at all, a password the server refuses too, or
/// a role it holds to no bound: the refusal stands, and the URL in force with it.
#[tokio::test]
async fn a_file_read_again_to_no_avail_is_said_once_for_every_caller() {
    for (text, bound, why) in [
        (Some(MARKED_PASSWORD), "15000", "the same user and password"),
        (None, "15000", "is no URL"),
        (Some("neither"), "15000", "database error 28P01"),
        (Some(RENEWED), "0", "no `statement_timeout`"),
    ] {
        let logs = LogCapture::install();
        let peer = PostgresPeer::start().await;
        let (file, pool) = from_a_file(&peer);
        peer.script(|script| (script.login, script.bound) = (Login::Password(RENEWED), bound));
        let url = text.map(|password| url_as(&peer.url(), MARKED_USER, password));
        std::fs::write(file.path(), url.unwrap_or_default()).expect("the URL");
        for refused in three(&pool).await {
            assert_eq!(refused.err(), Some(ErrorClass::Credentials));
        }
        let line = logs.expect_one(DATABASE, NOT_TAKEN);
        assert_eq!(line.level, "warn");
        let said = line.field("error").expect("why");
        assert!(said.contains(why), "{why}: {said}");
        assert_no_password_logged(&logs);

        peer.script(|script| script.login = Login::Password(MARKED_PASSWORD));
        pool.lease().await.expect("the URL still in force");
    }
}
