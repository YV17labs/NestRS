//! Covers `src/transport.rs` as an app fills it: a transport over a provider's HTTP API,
//! Mailpit's, whose REST API is free software's. The docs page on writing a transport
//! repeats it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use nest_rs_config::{config, var_name};
use nest_rs_core::{Secret, async_trait, injectable, module};
use nest_rs_mail::{
    MailAttachment, MailConfig, MailDelivery, MailError, MailMessage, MailModule, MailReceipt,
    MailTransport, Mailbox, Mailer, mail,
};
use nest_rs_testing::{
    HeadlessApp, HttpsPeer, PeerAnswer, TestAppBuilder, TestAuthority, printed, wait_until,
};
use reqwest::redirect::Policy;
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::sending;

#[config(namespace = "mailpit")]
#[derive(Clone, Debug, Default)]
struct MailpitConfig {
    #[validate(length(min = 1))]
    url: String,
    #[validate(length(min = 1))]
    username: String,
    #[validate(length(min = 1))]
    password: Secret<String>,
}

#[injectable]
struct MailpitTransport {
    #[inject]
    config: Arc<MailpitConfig>,
    #[inject]
    http: Arc<reqwest::Client>,
}

#[async_trait]
impl MailTransport for MailpitTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        let mail = self.call(Method::POST, "send").json(&written(delivery)?);
        let Ok(sent) = answered(mail).await?.json::<Sent>().await else {
            return Err(MailError::unconfirmed(
                "the mail API named no mail in its answer",
            ));
        };
        Ok(MailReceipt::new(delivery).with_backend_id(sent.id))
    }

    async fn check(&self) -> Result<(), MailError> {
        answered(self.call(Method::GET, "info")).await.map(drop)
    }

    fn name(&self) -> &'static str {
        "mailpit"
    }
}

impl MailpitTransport {
    /// A call of the API, signed in, given up before the port gives the mail up.
    fn call(&self, method: Method, path: &str) -> RequestBuilder {
        let MailpitConfig {
            url,
            username,
            password,
        } = &*self.config;
        self.http
            .request(method, format!("{url}/api/v1/{path}"))
            .basic_auth(username, Some(password.expose_secret()))
            .timeout(Duration::from_secs(10))
    }
}

#[derive(Deserialize)]
struct Sent {
    #[serde(rename = "ID")]
    id: String,
}

async fn answered(call: RequestBuilder) -> Result<Response, MailError> {
    let answer = call.send().await.map_err(|error| {
        // No connection, so nothing left; past it, the mail may have.
        if error.is_connect() || error.is_builder() {
            MailError::unavailable(error.without_url())
        } else {
            MailError::unconfirmed(error.without_url())
        }
    })?;
    let status = answer.status();
    if status.is_success() {
        return Ok(answer);
    }
    // The status alone: the body often quotes an address.
    let said = format!("the mail API answered {}", status.as_u16());
    Err(match status {
        StatusCode::BAD_REQUEST
        | StatusCode::PAYLOAD_TOO_LARGE
        | StatusCode::UNPROCESSABLE_ENTITY => MailError::permanent(said),
        StatusCode::TOO_MANY_REQUESTS => MailError::transient(said),
        StatusCode::SERVICE_UNAVAILABLE => MailError::unavailable(said),
        _ if status.is_server_error() => MailError::unconfirmed(said),
        _ => MailError::unavailable(said),
    })
}

/// The mail as the API reads it: what it has no place for refuses the mail.
fn written(delivery: &MailDelivery) -> Result<Value, MailError> {
    if delivery.return_path().address() != delivery.from().address() {
        return Err(MailError::permanent("the mail API takes no return path"));
    }
    let mail = delivery.message();
    let message_id = delivery.message_id().to_string();
    let mut headers: BTreeMap<&str, &str> = mail.headers().collect();
    headers.insert("Message-ID", &message_id);
    let carried = mail.attachments().iter().chain(mail.images());
    let files: Vec<Value> = carried.map(file).collect::<Result<_, _>>()?;
    Ok(json!({
        "From": person(delivery.from()),
        "To": people(mail.to()),
        "Cc": people(mail.cc()),
        "Bcc": mail.bcc().iter().map(Mailbox::address).collect::<Vec<_>>(),
        "ReplyTo": people(mail.reply_to()),
        "Subject": mail.subject(),
        "Text": mail.text(),
        "HTML": mail.html(),
        "Headers": headers,
        "Attachments": files,
    }))
}

fn people(mailboxes: &[Mailbox]) -> Vec<Value> {
    mailboxes.iter().map(person).collect()
}

fn person(mailbox: &Mailbox) -> Value {
    json!({ "Name": mailbox.name(), "Email": mailbox.address() })
}

fn file(file: &MailAttachment) -> Result<Value, MailError> {
    let content = file
        .content()
        .ok_or_else(|| MailError::permanent("a file of the mail was not read"))?;
    Ok(json!({
        "Filename": file.name(),
        "ContentType": file.content_type(),
        "ContentID": file.content_id(),
        "Content": BASE64_STANDARD.encode(content),
    }))
}

#[module(imports = [MailModule], providers = [MailpitTransport as dyn MailTransport])]
struct MailpitModule;

#[mail(subject = "Order {number} has shipped", html, headers("X-Order" = "{number}"))]
struct ShippedMail {
    number: u32,
    code: MailAttachment,
    terms: MailAttachment,
}

fn shipped() -> MailMessage {
    ShippedMail {
        number: 42,
        code: MailAttachment::new("code", b"GIF89a a code"),
        terms: MailAttachment::new("terms.pdf", "%PDF"),
    }
    .to("Ada <ada@home.test>")
    .and_then(|mail| mail.with_cc("bob@home.test"))
    .and_then(|mail| mail.with_bcc("Eve <eve@home.test>"))
    .and_then(|mail| mail.with_reply_to("Help <help@acme.test>"))
    .expect("a mail")
}

const CONNECT: Duration = Duration::from_secs(5);

fn app(authority: &TestAuthority, url: String) -> TestAppBuilder {
    let trusted =
        reqwest::Certificate::from_pem(authority.pem().as_bytes()).expect("the authority");
    let client = reqwest::Client::builder()
        .tls_certs_only([trusted])
        .connect_timeout(CONNECT)
        // Followed, a redirect posts the mail to whatever host the answer names.
        .redirect(Policy::none())
        .build()
        .expect("a client");
    HeadlessApp::builder()
        .provide(sending())
        .provide(client)
        .provide(MailpitConfig {
            url,
            username: "nestrs".into(),
            password: "s3cr3t".into(),
        })
        .module::<MailpitModule>()
}

/// The mailer of an app whose provider answers at `url`.
async fn mailer_at(authority: &TestAuthority, url: String) -> (HeadlessApp, Arc<Mailer>) {
    let app = app(authority, url)
        .build_headless()
        .await
        .expect("a listed transport boots with no mail server named");
    let mailer = app.container().get::<Mailer>().expect("provided");
    (app, mailer)
}

/// The same, over a peer answering `script`.
async fn mailer_over(
    script: impl IntoIterator<Item = PeerAnswer>,
) -> (HeadlessApp, Arc<Mailer>, HttpsPeer) {
    let authority = TestAuthority::new();
    let peer = HttpsPeer::answering(&authority.server(&["127.0.0.1"]), script).await;
    let (app, mailer) = mailer_at(&authority, peer.url("")).await;
    (app, mailer, peer)
}

/// `nestrs:s3cr3t`, as RFC 7617 writes it.
const SIGNED_IN: &str = "Basic bmVzdHJzOnMzY3IzdA==";

#[tokio::test]
async fn a_mail_is_posted_whole_and_answers_the_identifier_it_was_given() {
    let (_app, mailer, peer) = mailer_over([PeerAnswer::body(200, r#"{"ID":"mailpit-42"}"#)]).await;
    let mail = shipped();
    let html = mail.html().expect("written in HTML").to_owned();
    let shown = mail.images()[0].content_id().expect("shown").to_owned();
    assert!(html.contains(&format!("cid:{shown}")), "{html}");
    let receipt = mailer.send(mail).await.expect("accepted");
    assert_eq!(receipt.backend_id(), Some("mailpit-42"));

    let [posted] = &peer.requests()[..] else {
        panic!("one request");
    };
    assert_eq!(posted.line, "POST /api/v1/send HTTP/1.1");
    assert_eq!(posted.header("authorization"), Some(SIGNED_IN));
    let body: Value = serde_json::from_slice(&posted.body).expect("JSON");
    assert_eq!(
        body,
        json!({
            "From": { "Name": "Acme", "Email": "no-reply@acme.test" },
            "To": [{ "Name": "Ada", "Email": "ada@home.test" }],
            "Cc": [{ "Name": null, "Email": "bob@home.test" }],
            "Bcc": ["eve@home.test"],
            "ReplyTo": [{ "Name": "Help", "Email": "help@acme.test" }],
            "Subject": "Order 42 has shipped",
            "Text": "Order 42 has shipped.\n\nIts code",
            "HTML": html,
            "Headers": {
                "Auto-Submitted": "auto-generated",
                "Message-ID": receipt.message_id().to_string(),
                "X-Order": "42",
            },
            "Attachments": [
                {
                    "Filename": "terms.pdf",
                    "ContentType": "application/pdf",
                    "ContentID": null,
                    "Content": "JVBERg==",
                },
                {
                    "Filename": "code",
                    "ContentType": "image/gif",
                    "ContentID": shown,
                    "Content": "R0lGODlhIGEgY29kZQ==",
                },
            ],
        })
    );
}

/// What a failure says of the mail, by the kind a mailer reads.
fn kind(failed: &MailError) -> &'static str {
    match failed {
        MailError::Permanent(_) => "permanent",
        MailError::Transient(_) => "transient",
        MailError::Unconfirmed(_) => "unconfirmed",
        MailError::Unavailable(_) => "unavailable",
        _ => "another",
    }
}

#[tokio::test]
async fn each_status_is_the_failure_it_means() {
    let means = [
        (400, "permanent"),
        (413, "permanent"),
        (422, "permanent"),
        (429, "transient"),
        (500, "unconfirmed"),
        (502, "unconfirmed"),
        (504, "unconfirmed"),
        (524, "unconfirmed"),
        (401, "unavailable"),
        (403, "unavailable"),
        (404, "unavailable"),
        (408, "unavailable"),
        (503, "unavailable"),
    ];
    let quoting = r#"{"Error":"ada@home.test is unknown-marked"}"#;
    let script = means.map(|(status, _)| PeerAnswer::body(status, quoting));
    let redirected = PeerAnswer::status(302).header("location", "/login");
    let signed_out = PeerAnswer::body(200, "<html>");
    let script = script.into_iter().chain([redirected, signed_out]);
    let (_app, mailer, peer) = mailer_over(script).await;
    for (status, meant) in means.into_iter().chain([(302, "unavailable")]) {
        let failed = mailer.send(shipped()).await.expect_err("refused");
        assert_eq!(kind(&failed), meant, "{status}: {failed:?}");
        let said = printed(&failed);
        assert!(said.contains(&status.to_string()), "{said}");
        for quoted in ["ada", "marked", "s3cr3t"] {
            assert!(!said.contains(quoted), "{status} quotes {quoted}: {said}");
        }
    }
    assert_eq!(peer.requests().len(), means.len() + 1, "none is followed");
}

#[tokio::test]
async fn a_return_path_the_api_has_no_place_for_refuses_the_mail() {
    let authority = TestAuthority::new();
    let peer = HttpsPeer::answering(&authority.server(&["127.0.0.1"]), []).await;
    let app = app(&authority, peer.url("")).override_value(MailConfig {
        return_path: Some("bounces@acme.test".parse().expect("an address")),
        ..sending()
    });
    let app = app.build_headless().await.expect("boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    let failed = mailer.send(shipped()).await.expect_err("it would be lost");
    assert_eq!(kind(&failed), "permanent", "{failed:?}");
    assert!(peer.requests().is_empty());
}

#[tokio::test]
async fn an_answer_that_is_lost_or_names_no_mail_may_be_a_mail_that_left() {
    let script = [PeerAnswer::body(200, "{}"), PeerAnswer::truncated(200)];
    let (_app, mailer, _peer) = mailer_over(script).await;
    for why in ["it names no mail", "it is cut short"] {
        let failed = mailer.send(shipped()).await.expect_err(why);
        assert_eq!(kind(&failed), "unconfirmed", "{why}: {failed:?}");
    }
}

#[tokio::test]
async fn a_provider_nobody_reaches_took_nothing() {
    let authority = TestAuthority::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let port = listener.local_addr().expect("its address").port();
    let (_app, mailer) = mailer_at(&authority, format!("https://127.0.0.1:{port}")).await;

    // It listens, and never answers the handshake.
    tokio::time::pause();
    let asked = tokio::time::Instant::now();
    let unanswered = mailer.send(shipped()).await.expect_err("no handshake");
    assert_eq!(asked.elapsed().as_secs(), CONNECT.as_secs());
    tokio::time::resume();

    let (_app, mailer) = mailer_at(&authority, "https://127.0.0.1:1".to_owned()).await;
    let refused = mailer.send(shipped()).await.expect_err("nothing listens");
    for failed in [unanswered, refused] {
        assert_eq!(kind(&failed), "unavailable", "{failed:?}");
        let said = printed(&failed);
        assert!(!said.contains("https://"), "{said}");
    }
}

#[tokio::test]
async fn a_provider_that_never_answers_may_have_taken_the_mail() {
    let (_app, mailer, peer) = mailer_over([PeerAnswer::Silent]).await;
    let sending = tokio::spawn(async move { mailer.send(shipped()).await });
    wait_until(CONNECT, || !peer.requests().is_empty()).await;
    tokio::time::pause();
    let failed = sending.await.expect("it ends").expect_err("no answer");
    // `Unanswered` would be the port's own bound, met first.
    assert_eq!(kind(&failed), "unconfirmed", "{failed:?}");
}

#[tokio::test]
async fn a_check_signs_in_and_sends_nothing() {
    let script = [PeerAnswer::body(200, "{}"), PeerAnswer::status(401)];
    let (_app, mailer, peer) = mailer_over(script).await;
    mailer.check().await.expect("signed in");
    let failed = mailer.check().await.expect_err("signed in to nobody");
    assert_eq!(kind(&failed), "unavailable", "{failed:?}");
    for asked in peer.requests() {
        assert_eq!(asked.line, "GET /api/v1/info HTTP/1.1");
        assert_eq!(asked.header("authorization"), Some(SIGNED_IN));
        assert_eq!(asked.body, b"");
    }
}

#[tokio::test]
async fn an_unset_key_fails_the_boot_naming_its_variable() {
    let Err(refused) = HeadlessApp::builder()
        .provide(sending())
        .provide(reqwest::Client::new())
        .module::<MailpitModule>()
        .build_headless()
        .await
    else {
        panic!("the transport would call nobody");
    };
    let said = format!("{refused:#}");
    for key in ["URL", "USERNAME", "PASSWORD"] {
        let variable = var_name("mailpit", key);
        assert!(said.contains(&variable), "{variable} in {said}");
    }
}
