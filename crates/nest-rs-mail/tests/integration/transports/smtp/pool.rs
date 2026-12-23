use std::sync::Arc;
use std::time::{Duration, Instant};

use nest_rs_mail::{MailConfig, MailError, MailMessage, MailQueueModule, Mailer};
use nest_rs_queue::__private::consume::{self, AttemptOutcome};
use nest_rs_testing::{HeadlessApp, TestAuthority, wait_until};
use tokio::task::JoinSet;

use super::{SHORT, booted, certificate, dialling, verbs};
use crate::smtp_peer::{MESSAGE, SmtpPeer};
use crate::{WELCOME, delivered, method};

fn mail() -> MailMessage {
    WELCOME.to("ada@home.test").expect("a mail")
}

async fn sent(mailer: &Mailer) {
    mailer.send(mail()).await.expect("accepted");
}

/// Wait until `peer` saw `expected` sessions reach `verb`.
async fn reached(peer: &SmtpPeer, verb: &str, expected: usize) {
    wait_until(Duration::from_secs(5), || {
        verbs(peer)
            .iter()
            .filter(|session| session.iter().any(|said| said == verb))
            .count()
            == expected
    })
    .await;
}

/// An app sending at once and draining the mail queue, under `config`.
async fn draining(config: MailConfig) -> (HeadlessApp, Arc<Mailer>) {
    let app = HeadlessApp::builder()
        .provide(config)
        .module::<MailQueueModule>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));
    let mailer = app.container().get::<Mailer>().expect("provided");
    (app, mailer)
}

/// One attempt at a mail the queue kept, as its worker runs it.
fn queued(app: &HeadlessApp) -> impl Future<Output = AttemptOutcome> + use<> {
    let container = app.container().clone();
    async move {
        let stored = serde_json::to_value(mail()).expect("it serializes");
        consume::attempt(method(), &mut delivered(stored), container, None).await
    }
}

#[tokio::test]
async fn mails_one_after_the_other_share_one_connection() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    sent(&mailer).await;
    peer.answers("RCPT", "550 5.1.1 never");
    mailer.send(mail()).await.expect_err("a refused recipient");
    sent(&mailer).await;
    assert_eq!(peer.connections(), 1, "a transaction reset is one ended");
    assert_eq!(peer.messages().len(), 2);
}

#[tokio::test]
async fn mails_at_once_open_no_more_connections_than_the_pool_holds() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.hold(MESSAGE);
    let config = MailConfig {
        max_connections: 2,
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let mut sending = JoinSet::new();
    for _ in 0..5 {
        let mailer = Arc::clone(&mailer);
        sending.spawn(async move { mailer.send(mail()).await });
    }
    reached(&peer, "DATA", 2).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(peer.connections(), 2);
    peer.release();
    for sent in sending.join_all().await {
        sent.expect("accepted");
    }
    assert_eq!(peer.connections(), 2);
    assert_eq!(peer.messages().len(), 5);
}

#[tokio::test]
async fn queued_mails_leave_a_connection_to_a_mail_somebody_waits_on() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.hold(MESSAGE);
    let config = MailConfig {
        max_connections: 2,
        ..dialling(&peer, &authority)
    };
    let (app, mailer) = draining(config).await;
    let mut attempts = JoinSet::new();
    for _ in 0..3 {
        attempts.spawn(queued(&app));
    }
    reached(&peer, "DATA", 1).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(peer.connections(), 1, "the queue holds all but one");

    let waited_on = tokio::spawn(async move { mailer.send(mail()).await });
    reached(&peer, "DATA", 2).await;
    peer.release();
    waited_on.await.expect("joined").expect("accepted");
    for outcome in attempts.join_all().await {
        assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    }
    assert_eq!(peer.connections(), 2);
    assert_eq!(peer.messages().len(), 4);
}

#[tokio::test]
async fn a_pool_of_one_is_shared_with_the_queue() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        max_connections: 1,
        ..dialling(&peer, &authority)
    };
    let (app, mailer) = draining(config).await;
    let outcome = tokio::time::timeout(Duration::from_secs(5), queued(&app))
        .await
        .expect("the queue finds the one connection");
    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    sent(&mailer).await;
    assert_eq!(peer.connections(), 1);
}

#[tokio::test]
async fn a_mail_waiting_for_a_connection_waits_within_its_own_bound() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.hold(MESSAGE);
    let config = MailConfig {
        max_connections: 1,
        connect_timeout: SHORT / 2,
        command_timeout: SHORT / 2,
        send_timeout: SHORT,
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let first = tokio::spawn({
        let mailer = Arc::clone(&mailer);
        async move { mailer.send(mail()).await }
    });
    reached(&peer, "DATA", 1).await;
    let asked = Instant::now();
    let refused = mailer.send(mail()).await.expect_err("no connection freed");
    assert!(
        matches!(refused, MailError::Unanswered { within } if within == SHORT),
        "{refused:?}"
    );
    assert!(asked.elapsed() < SHORT * 3);
    first.await.expect("joined").expect_err("cut too");
}

#[tokio::test]
async fn an_idle_connection_the_server_gave_up_is_replaced_once() {
    let authority = TestAuthority::new();
    for closing in [None, Some("421 4.4.2 idle too long")] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        let give_up = || match closing {
            None => peer.hangs_up("MAIL"),
            Some(reply) => peer.answers("MAIL", reply),
        };
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        sent(&mailer).await;
        give_up();
        sent(&mailer).await;
        assert_eq!(peer.connections(), 2, "{closing:?}");
        assert_eq!(peer.messages().len(), 2, "{closing:?}: delivered once");

        give_up();
        give_up();
        mailer.send(mail()).await.expect_err("the second is said");
        assert_eq!(peer.connections(), 3, "{closing:?}");
    }
}

/// A transaction the server did not say it reset still holds its recipients: the
/// next mail spoken on it would reach them too.
#[tokio::test]
async fn a_transaction_the_server_did_not_reset_takes_its_connection_with_it() {
    let authority = TestAuthority::new();
    for (refusal, reset) in [
        ("550 5.1.1 never", Some("451 later")),
        ("550 5.1.1 never", Some("502 what")),
        ("550 5.1.1 never", Some("354 go ahead")),
        ("550 5.1.1 never", None),
        ("421 4.3.2 closing", Some("250 ok")),
    ] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        let config = MailConfig {
            command_timeout: SHORT,
            ..dialling(&peer, &authority)
        };
        let (_app, mailer) = booted(config).await;
        peer.answers("RCPT", refusal);
        match reset {
            Some(reply) => peer.answers("RSET", reply),
            None => peer.falls_silent("RSET"),
        }
        mailer.send(mail()).await.expect_err("a refused recipient");
        sent(&mailer).await;
        assert_eq!(peer.connections(), 2, "{refusal}, then {reset:?}");
        assert_eq!(peer.messages().len(), 1, "{refusal}, then {reset:?}");
    }
}

#[tokio::test]
async fn a_connection_lost_otherwise_is_not_replaced() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    peer.hangs_up("MAIL");
    mailer.send(mail()).await.expect_err("newly opened");
    assert_eq!(peer.connections(), 1);

    sent(&mailer).await;
    peer.hangs_up("RCPT");
    mailer.send(mail()).await.expect_err("past its MAIL");
    assert_eq!(peer.connections(), 2);
}

#[tokio::test]
async fn a_connection_idle_for_a_minute_is_not_reused() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    for (idle, connections) in [(0, 1), (59, 1), (60, 2)] {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(idle)).await;
        tokio::time::resume();
        sent(&mailer).await;
        assert_eq!(peer.connections(), connections, "idle for {idle}s");
    }
}

#[tokio::test]
async fn a_connection_whose_send_was_cut_is_never_reused() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.hold(MESSAGE);
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let cut = tokio::spawn({
        let mailer = Arc::clone(&mailer);
        async move { mailer.send(mail()).await }
    });
    reached(&peer, "DATA", 1).await;
    cut.abort();
    cut.await.expect_err("dropped");
    peer.release();
    sent(&mailer).await;
    assert_eq!(peer.connections(), 2);
    let second = &verbs(&peer)[1];
    assert_eq!(second[..], ["EHLO", "MAIL", "RCPT", "DATA"]);
}

#[tokio::test]
async fn closing_the_app_says_goodbye_on_every_idle_connection() {
    let authority = TestAuthority::new();
    for silent in [false, true] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.hold(MESSAGE);
        if silent {
            peer.falls_silent("QUIT");
            peer.falls_silent("QUIT");
        }
        let config = MailConfig {
            command_timeout: SHORT,
            ..dialling(&peer, &authority)
        };
        let (app, mailer) = booted(config).await;
        let mut sending = JoinSet::new();
        for _ in 0..2 {
            let mailer = Arc::clone(&mailer);
            sending.spawn(async move { mailer.send(mail()).await });
        }
        reached(&peer, "DATA", 2).await;
        peer.release();
        for sent in sending.join_all().await {
            sent.expect("accepted");
        }
        let asked = Instant::now();
        app.close().await;
        assert!(asked.elapsed() < SHORT * 2, "one bound for them all");
        for session in verbs(&peer) {
            assert_eq!(session.last().map(String::as_str), Some("QUIT"));
        }
    }
}
