use std::sync::Arc;

use nest_rs_mail::{MailConfig, MailError, Mailer};
use nest_rs_testing::{TestAuthority, printed};
use tokio::task::JoinSet;

use super::{SHORT, booted, certificate, dialling, signing_in, verbs};
use crate::WELCOME;
use crate::smtp_peer::{CONNECT, SmtpPeer};

async fn refused(mailer: &Mailer) -> (MailError, String) {
    let refused = mailer
        .send(WELCOME.to("ada@home.test").expect("a mail"))
        .await
        .expect_err("the mail does not leave");
    let printed = printed(&refused);
    for marked in ["ada", "no-reply", "marked"] {
        assert!(!printed.contains(marked), "{printed}");
    }
    (refused, printed)
}

#[tokio::test]
async fn a_server_no_trusted_authority_signed_is_told_nothing() {
    let authority = TestAuthority::new();
    for peer in [
        SmtpPeer::implicit_tls(&certificate(&TestAuthority::new())).await,
        SmtpPeer::implicit_tls(&authority.server(&["mail.elsewhere.test"])).await,
        SmtpPeer::starttls(&certificate(&TestAuthority::new())).await,
        SmtpPeer::starttls(&authority.server(&["mail.elsewhere.test"])).await,
    ] {
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        let (refused, said) = refused(&mailer).await;
        assert!(matches!(refused, MailError::Transient(_)), "{said}");
        assert!(said.contains("the mail server's certificate"), "{said}");
        let heard = verbs(&peer).concat();
        assert!(
            heard
                .iter()
                .all(|verb| verb == "EHLO" || verb == "STARTTLS"),
            "{heard:?}"
        );
    }
}

#[tokio::test]
async fn a_server_offering_no_starttls_is_told_no_credential_and_no_mail() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::plaintext().await;
    let config = MailConfig {
        url: format!("smtp://localhost:{}", peer.port()),
        ..signing_in(dialling(&peer, &authority))
    };
    let (_app, mailer) = booted(config).await;
    let (refused, said) = refused(&mailer).await;
    assert!(!refused.is_permanent(), "{said}");
    assert!(said.contains("offers no STARTTLS"), "{said}");
    assert_eq!(verbs(&peer), [["EHLO"]]);
}

#[tokio::test]
async fn bytes_sent_in_clear_after_the_starttls_answer_drop_the_connection() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::starttls(&certificate(&authority)).await;
    peer.answers("STARTTLS", "220 go ahead\r\n250 AUTH PLAIN");
    let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
    let (refused, said) = refused(&mailer).await;
    assert!(!refused.is_permanent(), "{said}");
    assert!(said.contains("in clear"), "{said}");
    assert_eq!(verbs(&peer), [["EHLO", "STARTTLS"]]);
}

#[tokio::test]
async fn credentials_go_by_plain_and_by_login_where_the_server_takes_no_plain() {
    let authority = TestAuthority::new();
    for (offered, sent) in [("AUTH LOGIN PLAIN", 1), ("AUTH LOGIN", 3)] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.extensions(&[offered]);
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        mailer
            .send(WELCOME.to("ada@home.test").expect("a mail"))
            .await
            .expect("accepted");
        let session = peer.commands().remove(0);
        let mail = session.iter().position(|line| line.starts_with("MAIL"));
        assert_eq!(mail, Some(1 + sent), "{offered}: {}", session.len());
    }

    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.extensions(&["AUTH XOAUTH2"]);
    let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
    let (_, said) = refused(&mailer).await;
    assert!(said.contains("neither AUTH PLAIN nor AUTH LOGIN"), "{said}");
}

#[tokio::test]
async fn every_exchange_is_cut_at_its_own_bound() {
    let authority = Arc::new(TestAuthority::new());
    let mut cut = JoinSet::new();
    for (verb, step, implicit) in [
        (CONNECT, "EHLO", false),
        ("EHLO", "EHLO", true),
        ("STARTTLS", "STARTTLS", false),
        (CONNECT, "the TLS handshake", true),
        ("AUTH", "AUTH", true),
        ("MAIL", "MAIL", true),
        ("RCPT", "RCPT", true),
        ("DATA", "DATA", true),
    ] {
        let authority = Arc::clone(&authority);
        cut.spawn(async move {
            let certificate = certificate(&authority);
            let peer = if implicit {
                SmtpPeer::implicit_tls(&certificate).await
            } else {
                SmtpPeer::starttls(&certificate).await
            };
            peer.falls_silent(verb);
            let config = MailConfig {
                connect_timeout: SHORT,
                command_timeout: SHORT,
                ..signing_in(dialling(&peer, &authority))
            };
            let (_app, mailer) = booted(config).await;
            let (refused, said) = refused(&mailer).await;
            assert!(matches!(refused, MailError::Transient(_)), "{said}");
            assert!(
                said.contains(&format!("did not answer {step} within {SHORT:?}")),
                "{verb}: {said}"
            );
            assert!(peer.messages().is_empty());
        });
    }
    cut.join_all().await;
}

#[tokio::test]
async fn a_connection_the_server_closes_is_said_lost() {
    let authority = TestAuthority::new();
    for (verb, step) in [("STARTTLS", "STARTTLS"), ("MAIL", "MAIL")] {
        let peer = SmtpPeer::starttls(&certificate(&authority)).await;
        peer.hangs_up(verb);
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        let (refused, said) = refused(&mailer).await;
        assert!(!refused.is_permanent(), "{said}");
        assert!(said.contains(&format!("was lost at {step}")), "{said}");
        assert_eq!(peer.connections(), 1);
    }
}

#[tokio::test]
async fn the_server_is_greeted_by_the_configured_sender_s_domain() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::starttls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let own = WELCOME
        .to("ada@home.test")
        .and_then(|mail| mail.with_from("news@letters.test"))
        .expect("a mail");
    mailer.send(own).await.expect("accepted");
    let greeted: Vec<String> = peer
        .commands()
        .concat()
        .into_iter()
        .filter(|line| line.starts_with("EHLO"))
        .collect();
    assert_eq!(greeted, ["EHLO acme.test", "EHLO acme.test"]);
}

#[tokio::test]
async fn a_refusal_says_its_code_and_none_of_the_server_s_words() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.answers("MAIL", "451 <ada@home.test> Words-marked");
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let (_, said) = refused(&mailer).await;
    assert!(
        said.contains("the mail server refused MAIL with 451"),
        "{said}"
    );
}

#[tokio::test]
async fn a_server_that_is_not_there_is_said_unreachable() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let port = {
        let gone = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        gone.local_addr().expect("its address").port()
    };
    let config = MailConfig {
        url: format!("smtps://127.0.0.1:{port}"),
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let (refused, said) = refused(&mailer).await;
    assert!(!refused.is_permanent(), "{said}");
    assert!(
        said.contains("the mail server could not be reached"),
        "{said}"
    );
}
