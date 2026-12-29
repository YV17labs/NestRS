use std::sync::Arc;

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::encoding::AsDer as _;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeySize;
use aws_lc_rs::signature::{
    ED25519, Ed25519KeyPair, KeyPair as _, RSA_PKCS1_2048_8192_SHA256, RsaKeyPair,
    UnparsedPublicKey, VerificationAlgorithm,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use nest_rs_config::var_name;
use nest_rs_core::{Instanced, Module, Secret, module};
use nest_rs_mail::{MailConfig, MailDkim, MailMessage, MailModule, MailTransport, Mailer, mail};
use nest_rs_testing::{HeadlessApp, LogCapture, TestAuthority, printed};

use crate::module::{AcmeMailTransport, UNREAD};
use crate::smtp_peer::SmtpPeer;
use crate::transports::smtp::{booted, certificate, dialling};
use crate::{Newsletter, Recorder, WELCOME, sending};

const SIGNED: &str = "mails sent by SMTP are signed";

/// A key a reader looks up: the selector, the algorithm and the public half.
struct Looked {
    selector: &'static str,
    algorithm: &'static dyn VerificationAlgorithm,
    public: Vec<u8>,
}

fn pem(der: &[u8]) -> Secret<String> {
    let text = BASE64.encode(der);
    Secret::new(format!(
        "-----BEGIN PRIVATE KEY-----\n{text}\n-----END PRIVATE KEY-----\n"
    ))
}

fn rsa(selector: &'static str) -> (Secret<String>, Looked) {
    let key = RsaKeyPair::generate(KeySize::Rsa2048).expect("a key");
    let looked = Looked {
        selector,
        algorithm: &RSA_PKCS1_2048_8192_SHA256,
        public: key.public_key().as_ref().to_vec(),
    };
    (pem(key.as_der().expect("written").as_ref()), looked)
}

fn ed25519(selector: &'static str) -> (Secret<String>, Looked) {
    let written = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("a key");
    let key = Ed25519KeyPair::from_pkcs8(written.as_ref()).expect("the same");
    let looked = Looked {
        selector,
        algorithm: &ED25519,
        public: key.public_key().as_ref().to_vec(),
    };
    (pem(written.as_ref()), looked)
}

/// `text`, each run of white space one space and none at its ends.
fn relaxed(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// The tag `name` of a signature, its folding dropped.
fn tag(field: &str, name: &str) -> String {
    field
        .split(';')
        .filter_map(|tag| tag.split_once('='))
        .find(|(tag, _)| tag.trim() == name)
        .map(|(_, value)| value.split_ascii_whitespace().collect())
        .unwrap_or_else(|| panic!("no {name}: {field}"))
}

/// Whether `data` holds a signature of `key` that verifies, read by RFC 6376 apart
/// from the code that wrote it.
fn verifies(data: &str, key: &Looked) -> bool {
    let (head, body) = data.split_once("\r\n\r\n").expect("a body");
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in head.split("\r\n") {
        if line.starts_with([' ', '\t']) {
            headers.last_mut().expect("a header").1.push_str(line);
        } else {
            let (name, value) = line.split_once(':').expect("a header");
            headers.push((name.to_ascii_lowercase(), value.to_owned()));
        }
    }
    let field = headers
        .iter()
        .find(|(name, value)| name == "dkim-signature" && tag(value, "s") == key.selector)
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| panic!("no signature by {}: {data}", key.selector));

    let mut lines: Vec<String> = body
        .split("\r\n")
        .map(|line| {
            let opening = if line.starts_with([' ', '\t']) {
                " "
            } else {
                ""
            };
            format!("{opening}{}", relaxed(line)).trim_end().to_owned()
        })
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let body = lines
        .iter()
        .map(|line| format!("{line}\r\n"))
        .collect::<String>();
    if tag(&field, "bh") != BASE64.encode(digest(&SHA256, body.as_bytes())) {
        return false;
    }

    let mut signed = String::new();
    let mut left = headers.clone();
    for name in tag(&field, "h").split(':') {
        if let Some(at) = left.iter().rposition(|(header, _)| header == name) {
            let (_, value) = left.remove(at);
            signed.push_str(&format!("{name}:{}\r\n", relaxed(&value)));
        }
    }
    let unsigned = field.rfind("b=").map(|at| &field[..at + 2]).expect("b=");
    signed.push_str(&format!("dkim-signature:{}", relaxed(unsigned)));
    let signature = BASE64.decode(tag(&field, "b")).expect("base64");
    let hashed = digest(&SHA256, signed.as_bytes());
    let message = if tag(&field, "a") == "ed25519-sha256" {
        hashed.as_ref()
    } else {
        signed.as_bytes()
    };
    UnparsedPublicKey::new(key.algorithm, &key.public)
        .verify(message, &signature)
        .is_ok()
}

#[mail(
    subject = "Your report",
    text = "  Hello  {name},\n\tzo\u{e9}\n\n.\nBye \n\n\n",
    unsubscribe = "https://acme.test/leave/{name}",
    in_reply_to = "<1@acme.test>",
    headers("X-Stream" = "{name}")
)]
struct ReportMail {
    name: &'static str,
}

#[tokio::test]
async fn a_mail_carries_a_signature_a_key_that_any_reader_verifies() {
    let logs = LogCapture::install();
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let [(first, one), (second, other)] = [rsa("s2026"), ed25519("s2026-ed")];
    let config = MailConfig {
        dkim: MailDkim {
            selector: "s2026".into(),
            key: first,
            second_selector: "s2026-ed".into(),
            second_key: second,
            ..MailDkim::default()
        },
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let mail = ReportMail { name: "Ada" }
        .to("Zo\u{e9} <ada@home.test>")
        .and_then(|mail| mail.with_cc("bob@home.test"))
        .and_then(|mail| mail.with_cc("cat@home.test"))
        .expect("a mail");
    mailer.send(mail).await.expect("accepted");

    let data = peer.messages().remove(0).data;
    assert_eq!(data.matches("DKIM-Signature:").count(), 2, "{data}");
    let head = data.split_once("\r\n\r\n").expect("a body").0;
    let signatures = head.split_once("From:").expect("signed above").0;
    assert!(signatures.lines().all(|line| line.len() <= 78), "{head}");
    for key in [&one, &other] {
        assert!(verifies(&data, key), "{}: {data}", key.selector);
        for changed in [
            format!("Subject: Pay me\r\n{data}"),
            data.replacen("From: ", "From: eve@evil.test\r\nFrom: ", 1),
            data.replacen("Subject: ", "Subject: Re: ", 1),
            data.replacen("In-Reply-To: <1", "In-Reply-To: <2", 1),
            data.replacen("References: <1", "References: <2", 1),
            data.replacen("/leave/", "/evil/", 1),
            data.replacen("List-Unsubscribe=One-Click", "Other=One-Click", 1),
            format!("{data}Pay me\r\n"),
        ] {
            assert_ne!(changed, data);
            assert!(!verifies(&changed, key), "{}: {changed}", key.selector);
        }
        // What its provider reads and takes off, and what a server adds.
        let relayed = data.replacen("X-Stream: Ada\r\n", "", 1);
        assert_ne!(relayed, data);
        let relayed = format!("X-Spam-Status: No\r\n{relayed}");
        assert!(verifies(&relayed, key), "{}: {relayed}", key.selector);
    }

    let said: Vec<_> = logs
        .events()
        .iter()
        .filter(|line| line.message == SIGNED && line.level == "info")
        .map(|line| {
            ["instance", "domain", "selector", "algorithm"]
                .map(|field| line.field(field).unwrap_or_default())
        })
        .collect();
    assert_eq!(
        said,
        [
            ["", "acme.test", "s2026", "rsa-sha256"],
            ["", "acme.test", "s2026-ed", "ed25519-sha256"],
        ]
    );
    assert!(!logs.quotes("PRIVATE KEY"));
}

/// `config`, its mails signed for `acme.test`, the domain of its sender.
fn signing(config: MailConfig) -> MailConfig {
    let (key, _) = ed25519("s2026");
    MailConfig {
        dkim: MailDkim {
            selector: "s2026".into(),
            key,
            ..MailDkim::default()
        },
        ..config
    }
}

fn from(sender: &str) -> MailMessage {
    let mail = WELCOME.to("ada@home.test").expect("a mail");
    mail.with_from(sender).expect("an address")
}

async fn refused(mailer: &Mailer, outside: &str) {
    let refused = mailer.send(from(outside)).await.expect_err(outside);
    assert!(refused.is_permanent(), "{refused:?}");
    let said = printed(&refused);
    assert!(
        said.contains("the mail's sender stands outside the domain its mails are signed for"),
        "{said}"
    );
    assert!(!said.contains("news"), "{said}");
}

#[tokio::test]
async fn a_sender_outside_the_signing_domain_is_refused_before_any_server() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_smtp, by_smtp) = booted(signing(dialling(&peer, &authority))).await;
    // A test's double answers for the server the app names.
    let double = Arc::new(Recorder::default());
    let app = HeadlessApp::builder()
        .provide(signing(sending()))
        .override_dyn::<dyn MailTransport>(double.clone())
        .module::<MailModule>()
        .build_headless()
        .await
        .expect("boots");
    let doubled = app.container().get::<Mailer>().expect("provided");
    for mailer in [&by_smtp, &doubled] {
        for outside in ["news@letters.test", "news@notacme.test"] {
            refused(mailer, outside).await;
        }
    }
    assert_eq!((peer.connections(), double.asked()), (0, 0));
    for mailer in [&by_smtp, &doubled] {
        for inside in ["news@acme.test", "news@letters.acme.test"] {
            mailer.send(from(inside)).await.expect(inside);
        }
    }
}

#[module(
    imports = [MailModule, MailModule<Newsletter>],
    providers = [
        AcmeMailTransport as dyn MailTransport,
        AcmeMailTransport as dyn MailTransport<Newsletter>,
    ],
)]
struct ListedAlone;

#[module(
    imports = [MailModule, MailModule<Newsletter>],
    providers = [AcmeMailTransport as dyn MailTransport],
)]
struct ListedOverSmtp;

/// A mailer holding a DKIM key and sending by a transport of the app's own, `newsletter`'s
/// server after it.
async fn over_the_apps<M: Module>(newsletter: MailConfig) -> (HeadlessApp, Arc<Recorder>) {
    let sent = Arc::new(Recorder::default());
    let app = HeadlessApp::builder()
        .provide(MailConfig {
            fallback: Some("newsletter".into()),
            ..signing(sending())
        })
        .provide(Instanced::<Newsletter, MailConfig>::from(newsletter))
        .provide_arc(sent.clone())
        .module::<M>()
        .build_headless()
        .await
        .expect("boots");
    (app, sent)
}

#[tokio::test]
async fn a_mailer_no_server_signs_for_sends_from_any_domain() {
    let logs = LogCapture::install();
    let (app, sent) = over_the_apps::<ListedAlone>(sending()).await;
    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer
        .send(from("news@letters.test"))
        .await
        .expect("no signature to align with");
    assert_eq!(sent.accepted()[0].1, "news@letters.test");
    logs.expect_none(nest_rs_mail::TARGET, SIGNED);
    let unread: Vec<_> = logs
        .events()
        .iter()
        .filter(|line| line.message == UNREAD)
        .map(|line| (line.field("instance"), line.field("variable")))
        .collect();
    let keys = ["DKIM_SELECTOR", "DKIM_KEY"];
    assert_eq!(unread, keys.map(|key| (None, Some(var_name("mail", key)))));
}

#[tokio::test]
async fn a_fallback_that_signs_holds_the_sender_over_the_app_s_own_transport() {
    let logs = LogCapture::install();
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (app, sent) = over_the_apps::<ListedOverSmtp>(dialling(&peer, &authority)).await;
    let mailer = app.container().get::<Mailer>().expect("provided");
    refused(&mailer, "news@letters.test").await;
    assert_eq!((sent.asked(), peer.connections()), (0, 0));
    let line = logs.expect_one(nest_rs_mail::TARGET, SIGNED);
    assert_eq!(line.field("instance"), None);
    logs.expect_none(nest_rs_mail::TARGET, UNREAD);
}

#[tokio::test]
async fn a_double_of_the_app_s_own_transport_holds_the_sender_where_a_fallback_signs_alone() {
    async fn doubled<M: Module>() -> (HeadlessApp, Arc<Mailer>, Arc<Recorder>) {
        let double = Arc::new(Recorder::default());
        let app = HeadlessApp::builder()
            .provide(MailConfig {
                fallback: Some("newsletter".into()),
                ..signing(sending())
            })
            .provide(Instanced::<Newsletter, MailConfig>::from(sending()))
            .provide_arc(Arc::new(Recorder::default()))
            .override_dyn::<dyn MailTransport>(double.clone())
            .override_dyn::<dyn MailTransport<Newsletter>>(double.clone())
            .module::<M>()
            .build_headless()
            .await
            .expect("boots");
        let mailer = app.container().get::<Mailer>().expect("provided");
        (app, mailer, double)
    }

    let logs = LogCapture::install();
    let (_app, alone, double) = doubled::<ListedAlone>().await;
    alone
        .send(from("news@letters.test"))
        .await
        .expect("no signature to align with, as in production");
    assert_eq!(double.asked(), 1);
    logs.expect_none(nest_rs_mail::TARGET, UNREAD);

    let (_app, over_a_url, double) = doubled::<ListedOverSmtp>().await;
    refused(&over_a_url, "news@letters.test").await;
    assert_eq!(double.asked(), 0);
}

#[tokio::test]
async fn a_named_mailer_signs_with_its_own_key() {
    let logs = LogCapture::install();
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (key, looked) = ed25519("letters");
    let named = MailConfig {
        from: "news@mail.letters.test".parse().ok(),
        dkim: MailDkim {
            selector: "letters".into(),
            key,
            domain: "letters.test".into(),
            ..MailDkim::default()
        },
        ..dialling(&peer, &authority)
    };
    let app = HeadlessApp::builder()
        .provide(dialling(&peer, &authority))
        .provide(Instanced::<Newsletter, MailConfig>::from(named))
        .module::<MailModule>()
        .module::<MailModule<Newsletter>>()
        .build_headless()
        .await
        .expect("boots");
    let mail = || WELCOME.to("ada@home.test").expect("a mail");
    let container = app.container();
    let default = container.get::<Mailer>().expect("provided");
    default.send(mail()).await.expect("accepted");
    let own = container.get::<Mailer<Newsletter>>().expect("provided");
    own.send(mail()).await.expect("accepted");
    let [unsigned, signed] = &peer.messages()[..] else {
        panic!("two mails");
    };
    assert!(!unsigned.data.contains("DKIM-Signature"));
    assert!(verifies(&signed.data, &looked), "{}", signed.data);
    assert!(signed.data.contains("d=letters.test;"), "{}", signed.data);
    let line = logs.expect_one(nest_rs_mail::TARGET, SIGNED);
    assert_eq!(line.field("instance").as_deref(), Some("newsletter"));
}
