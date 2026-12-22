use nest_rs_testing::{LogCapture, TestAuthority};

use super::{booted, certificate, dialling, signing_in};
use crate::WELCOME;
use crate::smtp_peer::SmtpPeer;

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
        let id = mailer
            .send(WELCOME.to("Ada <ada@home.test>").expect("a mail"))
            .await
            .unwrap_or_else(|refused| panic!("{}: {refused:?}", peer.url()));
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
        assert!(headers(data).contains("\r\nDate: "), "{data}");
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
    assert!(!head.to_lowercase().contains("bcc"), "{head}");
}
