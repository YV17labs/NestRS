use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use lettre::message::header::{Date, Header as _};
use nest_rs_core::client_operation::ClientOperation;
use nest_rs_mail::{MailConfig, mail};
use nest_rs_testing::{LogCapture, TestAuthority};

use super::{SHORT, booted, certificate, dialling, signing_in, verbs};
use crate::WELCOME;
use crate::smtp_peer::{MESSAGE, SmtpPeer};

/// The headers of a message, before the blank line ending them.
fn headers(data: &str) -> &str {
    data.split_once("\r\n\r\n").map_or(data, |(head, _)| head)
}

#[tokio::test]
async fn a_mail_is_delivered_by_implicit_tls_by_starttls_and_in_a_declared_plaintext() {
    let authority = TestAuthority::new();
    let certificate = certificate(&authority);
    for peer in [
        SmtpPeer::implicit_tls(&certificate).await,
        SmtpPeer::starttls(&certificate).await,
        SmtpPeer::plaintext().await,
    ] {
        let logs = LogCapture::install();
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        // The header holds whole seconds.
        let asked = SystemTime::now() - Duration::from_secs(1);
        let id = mailer
            .send(WELCOME.to("Ada <ada@home.test>").expect("a mail"))
            .await
            .unwrap_or_else(|refused| panic!("{}: {refused:?}", peer.url()));
        let answered = SystemTime::now();
        let accepted = peer.messages();
        assert_eq!(accepted.len(), 1, "{}", peer.url());
        assert_eq!(accepted[0].from, "no-reply@acme.test");
        assert_eq!(accepted[0].to, ["ada@home.test"]);
        let data = &accepted[0].data;
        for line in [
            "From: Acme <no-reply@acme.test>".to_owned(),
            "To: Ada <ada@home.test>".to_owned(),
            "Subject: Subject-marked Name-marked".to_owned(),
            format!("Message-ID: {id}"),
        ] {
            assert!(
                headers(data).lines().any(|read| read == line),
                "{line}: {data}"
            );
        }
        let written = headers(data)
            .lines()
            .find_map(|line| line.strip_prefix("Date: "))
            .unwrap_or_else(|| panic!("no Date: {data}"));
        let written = SystemTime::from(Date::parse(written).expect("a date"));
        assert!((asked..=answered).contains(&written), "{data}");
        let heard = verbs(&peer).concat();
        assert!(
            heard.contains(&"AUTH".to_owned()),
            "{}: {heard:?}",
            peer.url()
        );
        assert!(data.contains("Text-marked Name-marked"), "{data}");
        let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
        assert_eq!(line.field("backend").as_deref(), Some("smtp"));
    }
}

#[tokio::test]
async fn a_blind_copy_is_a_recipient_no_header_names() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let mail = WELCOME
        .to("ada@home.test")
        .and_then(|mail| mail.with_cc("bob@home.test"))
        .and_then(|mail| mail.with_bcc("eve@home.test"))
        .and_then(|mail| mail.with_bcc("ada@home.test"))
        .and_then(|mail| mail.with_reply_to("help@acme.test"))
        .expect("a mail");
    mailer.send(mail).await.expect("accepted");
    let accepted = peer.messages().remove(0);
    assert_eq!(
        accepted.to,
        ["ada@home.test", "bob@home.test", "eve@home.test"],
        "each address once"
    );
    let head = headers(&accepted.data);
    assert!(head.contains("Cc: bob@home.test"), "{head}");
    assert!(head.contains("Reply-To: help@acme.test"), "{head}");
    assert!(!accepted.data.contains("eve"), "{}", accepted.data);
    assert!(!head.to_lowercase().contains("bcc:"), "{head}");
}

#[tokio::test]
async fn a_bounce_returns_to_the_configured_address_and_no_header_shows_it() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        return_path: "Bounces <bounces@mail.acme.test>".parse().ok(),
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let mail = WELCOME.to("ada@home.test").expect("a mail");
    let id = mailer.send(mail).await.expect("accepted");
    let accepted = peer.messages().remove(0);
    assert_eq!(accepted.from, "bounces@mail.acme.test");
    let head = headers(&accepted.data);
    assert!(head.contains("From: Acme <no-reply@acme.test>"), "{head}");
    assert!(!head.to_lowercase().contains("bounces"), "{head}");
    assert!(id.to_string().ends_with("@acme.test>"), "{id}");
}

#[mail(subject = "Dots", text = "first\n.\n..second\n.")]
struct DottedMail;

/// A line holding a dot alone ends a message on the wire.
#[tokio::test]
async fn a_line_of_the_text_opening_with_a_dot_reaches_its_reader_as_written() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let mail = DottedMail.to("ada@home.test").expect("a mail");
    mailer.send(mail).await.expect("accepted");
    let data = peer.messages().remove(0).data;
    assert!(
        data.ends_with("\r\n\r\nfirst\r\n.\r\n..second\r\n.\r\n"),
        "{data:?}"
    );
}

/// What the recorder was handed of each operation: its histogram, its name, its
/// attributes and its class where it failed.
type Recorded = (String, String, Vec<(String, String)>, Option<String>);

static RECORDED: Mutex<Vec<Recorded>> = Mutex::new(Vec::new());

fn capture(operation: &ClientOperation<'_>) {
    RECORDED.lock().expect("lock").push((
        operation.duration().name().to_owned(),
        operation.name().to_owned(),
        operation
            .attributes()
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.to_string()))
            .collect(),
        operation.error_type().map(str::to_owned),
    ));
}

#[tokio::test]
async fn each_send_is_a_client_operation_named_for_the_mail_and_its_server() {
    nest_rs_core::__private::set_client_recorder(capture, true);
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        connect_timeout: SHORT / 2,
        command_timeout: SHORT / 2,
        send_timeout: SHORT,
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let mail = || WELCOME.to("ada@home.test").expect("a mail");
    mailer.send(mail()).await.expect("accepted");
    peer.falls_silent("MAIL");
    mailer.send(mail()).await.expect_err("silent");
    peer.answers("RCPT", "550 5.1.1 never");
    mailer.send(mail()).await.expect_err("refused");
    peer.answers("DATA", "words");
    mailer.send(mail()).await.expect_err("unreadable");
    peer.falls_silent(MESSAGE);
    mailer
        .send(mail())
        .await
        .expect_err("cut by the whole bound");

    let recorded = std::mem::take(&mut *RECORDED.lock().expect("lock"));
    let classes: Vec<_> = recorded
        .iter()
        .map(|(.., class)| class.as_deref())
        .collect();
    assert_eq!(
        classes,
        [None, Some("timeout"), Some("550"), Some("_OTHER"), None]
    );
    for (histogram, name, attributes, _) in &recorded {
        assert_eq!(histogram, "smtp.client.operation.duration");
        assert_eq!(name, "send WelcomeMail");
        assert_eq!(
            *attributes,
            [
                ("server.address".to_owned(), "localhost".to_owned()),
                ("server.port".to_owned(), peer.port().to_string()),
            ]
        );
    }
}
