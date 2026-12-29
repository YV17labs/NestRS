//! Signing in with a token: whose, by which mechanism, and what a refused one costs.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use nest_rs_config::{Environment, var_name};
use nest_rs_core::__private::current_correlation;
use nest_rs_core::{
    AmbientValue, App, Collecting, ContainerBuilder, Correlation, Instanced, Module,
    ProviderCycleError, Registering, Secret, TraceId, ambient, async_trait, injectable, module,
    with_ambient, with_request_scope,
};
use nest_rs_mail::{
    MailConfig, MailError, MailModule, MailOAuth, MailToken, MailTokenSource, Mailer,
};
use nest_rs_queue::__private::nest_rs_database::__private::with_executor;
use nest_rs_queue::__private::nest_rs_database::current_executor;
use nest_rs_testing::{HeadlessApp, LogCapture, TestAppBuilder, TestAuthority, printed};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::{SHORT, certificate, dialling, signing_in};
use crate::mailer::RolledBack;
use crate::module::{LastWordModule, block_on};
use crate::smtp_peer::SmtpPeer;
use crate::system_store::stand_in_system_store;
use crate::{Newsletter, WELCOME, sending};

#[injectable]
struct VaultTokenSource;

#[async_trait]
impl MailTokenSource for VaultTokenSource {
    async fn token(&self) -> Result<MailToken, MailError> {
        Ok(MailToken::new("vault", Duration::from_mins(60)))
    }
}

#[injectable]
struct LettersTokenSource;

#[async_trait]
impl MailTokenSource<Newsletter> for LettersTokenSource {
    async fn token(&self) -> Result<MailToken, MailError> {
        Ok(MailToken::new("letters", Duration::from_mins(60)))
    }
}

#[module(
    imports = [MailModule, MailModule<Newsletter>],
    providers = [
        VaultTokenSource as dyn MailTokenSource,
        LettersTokenSource as dyn MailTokenSource<Newsletter>,
    ],
)]
struct SignedInModule;

/// `config`, naming a user and nothing it signs in with.
fn naming_a_user(config: MailConfig) -> MailConfig {
    MailConfig {
        username: "User-marked".into(),
        ..config
    }
}

/// What the last session sent with `AUTH <mechanism>`, its base64 read.
fn told(peer: &SmtpPeer, mechanism: &str) -> String {
    let session = peer.commands().pop().expect("a session");
    let opening = format!("AUTH {mechanism} ");
    let response = session.iter().find_map(|line| line.strip_prefix(&*opening));
    decoded(response.unwrap_or_else(|| panic!("{session:?}")))
}

fn decoded(response: &str) -> String {
    let read = BASE64.decode(response).expect("base64");
    String::from_utf8(read).expect("text")
}

#[tokio::test]
async fn each_mailer_signs_in_with_the_token_of_its_own_source() {
    let authority = TestAuthority::new();
    let certificate = certificate(&authority);
    let own = SmtpPeer::implicit_tls(&certificate).await;
    own.extensions(&["AUTH XOAUTH2 OAUTHBEARER"]);
    let letters = SmtpPeer::implicit_tls(&certificate).await;
    letters.extensions(&["AUTH PLAIN XOAUTH2"]);
    let app = HeadlessApp::builder()
        .provide(naming_a_user(dialling(&own, &authority)))
        .provide(Instanced::<Newsletter, MailConfig>::from(naming_a_user(
            dialling(&letters, &authority),
        )))
        .module::<SignedInModule>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));

    let mail = || WELCOME.to("ada@home.test").expect("a mail");
    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer.send(mail()).await.expect("accepted");
    assert_eq!(
        told(&own, "OAUTHBEARER"),
        format!(
            "n,a=User-marked,\x01host=localhost\x01port={}\x01auth=Bearer vault\x01\x01",
            own.port()
        )
    );
    let mailer = app
        .container()
        .get::<Mailer<Newsletter>>()
        .expect("provided");
    mailer.send(mail()).await.expect("accepted");
    assert_eq!(
        told(&letters, "XOAUTH2"),
        "user=User-marked\x01auth=Bearer letters\x01\x01"
    );
}

/// Answers `Token-marked-1`, then `Token-marked-2`, each `padding` longer.
#[derive(Default)]
struct Counting {
    asked: AtomicUsize,
    padding: usize,
}

#[async_trait]
impl MailTokenSource for Counting {
    async fn token(&self) -> Result<MailToken, MailError> {
        let rank = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let token = format!("Token-marked-{rank}{}", "x".repeat(self.padding));
        Ok(MailToken::new(token, Duration::from_mins(60)))
    }
}

fn signed_in_by(source: Arc<dyn MailTokenSource>, config: MailConfig) -> TestAppBuilder {
    HeadlessApp::builder()
        .provide(config)
        .provide_dyn::<dyn MailTokenSource>(source)
        .module::<MailModule>()
}

/// What a mail sent to `peer` with `source`'s tokens ends in.
async fn sent(
    source: Arc<dyn MailTokenSource>,
    peer: &SmtpPeer,
    authority: &TestAuthority,
) -> Result<(), MailError> {
    let config = MailConfig {
        connect_timeout: SHORT,
        command_timeout: SHORT,
        ..naming_a_user(dialling(peer, authority))
    };
    let app = signed_in_by(source, config)
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));
    let mailer = app.container().get::<Mailer>().expect("provided");
    let mail = WELCOME.to("ada@home.test").expect("a mail");
    mailer.send(mail).await.map(drop)
}

/// Everything `sent` prints, which is `Unavailable` and quotes no token.
fn unavailable(sent: Result<(), MailError>) -> String {
    let refused = sent.expect_err("the mail does not leave");
    let said = printed(&refused);
    assert!(matches!(refused, MailError::Unavailable(_)), "{said}");
    for quoted in ["marked", "ada@", &BASE64.encode(CHALLENGE), "status"] {
        assert!(!said.contains(quoted), "{said}");
    }
    said
}

/// What a server says of a refused token, its reason marked.
const CHALLENGE: &str = r#"{"status":"401","reason":"JSON-marked"}"#;

fn refuses_a_token(peer: &SmtpPeer) {
    peer.answers("AUTH", &format!("334 {}", BASE64.encode(CHALLENGE)));
    peer.answers("AUTH", "535 5.7.8 Words-marked");
}

#[tokio::test]
async fn a_long_token_waits_for_the_server() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.extensions(&["AUTH XOAUTH2"]);
    let source = Counting {
        padding: 512,
        ..Counting::default()
    };
    let sent = sent(Arc::new(source), &peer, &authority).await;
    sent.expect("accepted");
    let session = peer.commands().remove(0);
    assert_eq!(session[1], "AUTH XOAUTH2");
    let response = decoded(&session[2]);
    assert!(response.contains("Bearer Token-marked-1x"), "{response}");
    assert!(session[3].starts_with("MAIL"), "{session:?}");
}

#[tokio::test]
async fn a_refused_token_is_dropped_and_a_fresh_one_tried_once() {
    let authority = TestAuthority::new();
    let certificate = certificate(&authority);
    for (offered, mechanism, yielded) in [
        ("AUTH OAUTHBEARER", "OAUTHBEARER", "AQ=="),
        ("AUTH XOAUTH2", "XOAUTH2", ""),
    ] {
        let peer = SmtpPeer::implicit_tls(&certificate).await;
        peer.extensions(&[offered]);
        refuses_a_token(&peer);
        let source = Arc::new(Counting::default());
        let accepted = sent(source.clone(), &peer, &authority).await;
        accepted.expect("accepted");
        assert_eq!(peer.connections(), 2);
        assert_eq!(peer.commands()[0][2], yielded);
        assert!(told(&peer, mechanism).contains("Bearer Token-marked-2"));

        let peer = SmtpPeer::implicit_tls(&certificate).await;
        peer.extensions(&[offered]);
        refuses_a_token(&peer);
        refuses_a_token(&peer);
        let source = Arc::new(Counting::default());
        let said = unavailable(sent(source.clone(), &peer, &authority).await);
        assert!(said.contains("refused AUTH with 535 5.7.8"), "{said}");
        assert_eq!(peer.connections(), 2);
        assert_eq!(source.asked.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test]
async fn a_server_taking_no_token_or_asking_again_after_its_challenge_is_said() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let said = unavailable(sent(Arc::new(Counting::default()), &peer, &authority).await);
    let sentence = "offers neither AUTH OAUTHBEARER nor AUTH XOAUTH2";
    assert!(said.contains(sentence), "{said}");

    peer.extensions(&["AUTH XOAUTH2"]);
    peer.answers("AUTH", "334 bWFya2Vk");
    peer.answers("AUTH", "334 bWFya2Vk");
    let said = unavailable(sent(Arc::new(Counting::default()), &peer, &authority).await);
    assert!(said.contains("answered AUTH with 334"), "{said}");
}

#[tokio::test]
async fn a_source_that_fails_panics_or_never_answers_dials_no_server() {
    struct Panicking;
    #[async_trait]
    impl MailTokenSource for Panicking {
        async fn token(&self) -> Result<MailToken, MailError> {
            panic!("the vault client broke")
        }
    }
    struct Failing;
    #[async_trait]
    impl MailTokenSource for Failing {
        async fn token(&self) -> Result<MailToken, MailError> {
            Err(MailError::permanent("the vault is sealed"))
        }
    }
    struct Silent;
    #[async_trait]
    impl MailTokenSource for Silent {
        async fn token(&self) -> Result<MailToken, MailError> {
            std::future::pending().await
        }
    }
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let logs = LogCapture::install_global();
    let sources: [(Arc<dyn MailTokenSource>, &[&str]); 3] = [
        (
            Arc::new(Failing),
            &["no token could be fetched", "the vault is sealed"],
        ),
        (
            Arc::new(Silent),
            &["the token source did not answer within 400ms"],
        ),
        (Arc::new(Panicking), &["the token source panicked"]),
    ];
    for (source, sentences) in sources {
        let said = unavailable(sent(source, &peer, &authority).await);
        for sentence in sentences {
            assert!(said.contains(sentence), "{said}");
        }
    }
    assert_eq!(peer.connections(), 0);
    let filed = logs.expect_one(nest_rs_mail::TARGET, "the token source panicked");
    assert_eq!(filed.level, "error");
    assert_eq!(logs.events_at(tracing::Level::ERROR).len(), 1);
}

/// What stands for a tenant, or an ability, of whoever sends.
struct Caller;

impl AmbientValue for Caller {}

/// A source recording whether it ran in its caller's unit, or beside its values, and
/// under which trace.
#[derive(Default)]
struct Looking {
    ran: Mutex<Option<(bool, Option<TraceId>)>>,
}

#[async_trait]
impl MailTokenSource for Looking {
    async fn token(&self) -> Result<MailToken, MailError> {
        let scoped = current_executor().is_some() || ambient::<Caller>().is_some();
        let trace = current_correlation().map(|it| it.trace_id());
        *self.ran.lock().expect("lock") = Some((scoped, trace));
        Ok(MailToken::new("vault", Duration::from_mins(60)))
    }
}

/// The token is every mail's: what a source writes in the first sender's transaction
/// would roll back with it.
#[tokio::test]
async fn a_source_runs_under_no_caller_s_scope() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.extensions(&["AUTH XOAUTH2"]);
    for correlation in [None, Some(Correlation::minted(None))] {
        let source = Arc::new(Looking::default());
        let sending = sent(source.clone(), &peer, &authority);
        let sending = with_executor(Arc::new(RolledBack), sending);
        let sending = with_ambient(Arc::new(Caller), sending);
        let sent = match correlation.clone() {
            Some(traced) => with_request_scope(None, traced, sending).await,
            None => sending.await,
        };
        sent.expect("accepted");
        let (scoped, trace) = source.ran.lock().expect("lock").expect("asked");
        assert!(!scoped, "{correlation:?}");
        assert_eq!(trace, correlation.map(|it| it.trace_id()));
    }
}

#[tokio::test]
async fn a_boot_is_refused_where_a_user_signs_in_no_way_two_or_in_plaintext() {
    let to = |url: &str| MailConfig {
        url: url.into(),
        ..crate::sending()
    };
    let (tls, plaintext) = (to("smtps://mail.test"), to("smtp://localhost?tls=none"));
    let whole = MailOAuth {
        token_url: "https://login.test/marked".into(),
        client_id: "marked".into(),
        client_secret: "Secret-marked".into(),
        scopes: vec!["mail.send".into()],
        ..MailOAuth::default()
    };
    let asking = |oauth: MailOAuth, config: &MailConfig| MailConfig {
        oauth,
        ..config.clone()
    };
    let user = naming_a_user(tls.clone());
    let both = signing_in(tls.clone());
    let no_user = MailConfig {
        username: Secret::default(),
        ..both.clone()
    };
    let token = |change: fn(&mut MailOAuth)| {
        let mut oauth = whole.clone();
        change(&mut oauth);
        asking(oauth, &user)
    };
    let to_name = "a password or a token signs a user in: name that user";
    let beside = "is set while the app provides a token source: a user signs in one way";
    let shown = "would show the token: drop `?tls=none`";
    for (config, provided, refused_on, why) in [
        (no_user, false, "USERNAME", to_name),
        (asking(whole.clone(), &tls), false, "USERNAME", to_name),
        (tls.clone(), true, "USERNAME", "a token signs a user in"),
        (
            user.clone(),
            false,
            "PASSWORD",
            "or provide a `MailTokenSource`",
        ),
        (
            asking(whole.clone(), &both),
            false,
            "PASSWORD",
            "is set beside a token",
        ),
        (both, true, "PASSWORD", beside),
        (
            asking(whole.clone(), &user),
            true,
            "OAUTH_TOKEN_URL",
            beside,
        ),
        (
            asking(whole.clone(), &naming_a_user(plaintext.clone())),
            false,
            "URL",
            shown,
        ),
        (naming_a_user(plaintext), true, "URL", shown),
        (
            token(|it| it.token_url.clear()),
            false,
            "OAUTH_TOKEN_URL",
            "set the three",
        ),
        (
            token(|it| it.client_id = " ".into()),
            false,
            "OAUTH_CLIENT_ID",
            "set the three",
        ),
        (
            token(|it| it.client_secret = Secret::default()),
            false,
            "OAUTH_CLIENT_SECRET",
            "set the three",
        ),
        (
            token(|it| it.token_url = "http://login.test/marked".into()),
            false,
            "OAUTH_TOKEN_URL",
            "must be an https URL: RFC 6749 section 3.2 requires TLS",
        ),
        (
            token(|it| it.scopes = vec!["mail.send marked".into()]),
            false,
            "OAUTH_SCOPES",
            "holds an entry that is no scope (RFC 6749 section 3.3)",
        ),
    ] {
        let app = if provided {
            signed_in_by(Arc::new(Counting::default()), config)
        } else {
            HeadlessApp::builder()
                .provide(config)
                .module::<MailModule>()
        };
        let Err(refused) = app.build_headless().await else {
            panic!("{refused_on}: {why}: the boot is refused");
        };
        let refused = format!("{refused:#}");
        assert!(refused.contains(&var_name("mail", refused_on)), "{refused}");
        assert!(refused.contains(why), "{refused}");
        assert!(!refused.contains("marked"), "{refused}");
    }
}

/// A token endpoint answering every request `answer`, and the forms it was sent.
async fn token_endpoint(
    authority: &TestAuthority,
    answer: &'static str,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let acceptor = certificate(authority).acceptor(None);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let Ok(mut stream) = acceptor.accept(stream).await else {
                continue;
            };
            let mut request = String::new();
            // The form is the request's last line, and ends no line.
            while !request.contains("grant_type=") {
                let mut read = vec![0; 4096];
                let Ok(length @ 1..) = stream.read(&mut read).await else {
                    break;
                };
                request.push_str(&String::from_utf8_lossy(&read[..length]));
            }
            let form = request.lines().last().unwrap_or_default().to_owned();
            kept.lock().expect("lock").push(form);
            let answer = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n{answer}",
                answer.len()
            );
            stream.write_all(answer.as_bytes()).await.ok();
            stream.shutdown().await.ok();
        }
    });
    (format!("https://localhost:{port}/token"), asked)
}

#[module(imports = [MailModule])]
struct Bare;

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn five_variables_sign_a_mailer_in_with_a_token_of_their_endpoint() {
    figment::Jail::expect_with(|jail| {
        jail.clear_env();
        let authority = TestAuthority::new();
        stand_in_system_store(jail, authority.pem());
        jail.set_env(Environment::var_name(), "test");
        block_on(async {
            let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
            peer.extensions(&["AUTH OAUTHBEARER"]);
            let (endpoint, asked) = token_endpoint(
                &authority,
                r#"{"access_token":"issued","token_type":"Bearer","expires_in":3600}"#,
            )
            .await;
            for (key, value) in [
                ("URL", peer.url().as_str()),
                ("FROM", "no-reply@acme.test"),
                ("USERNAME", "ada@acme.test"),
                ("OAUTH_TOKEN_URL", &endpoint),
                ("OAUTH_CLIENT_ID", "mailer"),
                ("OAUTH_CLIENT_SECRET", "s3cr3t"),
                ("OAUTH_SCOPES", "mail.send"),
            ] {
                jail.set_env(var_name("mail", key), value);
            }
            let send = async || {
                let app = App::builder()
                    .module::<Bare>()
                    .build()
                    .await
                    .unwrap_or_else(|refused| panic!("{refused:#}"));
                let mailer = app.container().get::<Mailer>().expect("provided");
                let mail = WELCOME.to("ada@home.test").expect("a mail");
                mailer.send(mail).await.expect("accepted");
            };
            send().await;
            assert!(told(&peer, "OAUTHBEARER").contains("Bearer issued"));
            jail.set_env(var_name("mail", "OAUTH_REFRESH_TOKEN"), "held");
            send().await;
            let asked = asked.lock().expect("lock").clone();
            assert!(
                asked[0].contains("grant_type=client_credentials"),
                "{asked:?}"
            );
            assert!(asked[0].contains("scope=mail.send"), "{asked:?}");
            assert!(asked[1].contains("grant_type=refresh_token"), "{asked:?}");
            assert!(asked[1].contains("refresh_token=held"), "{asked:?}");
        });
        Ok(())
    });
}

/// The session a token is asked over, until it closes.
#[derive(Default)]
struct VaultClient {
    closed: AtomicBool,
}

struct VaultModule;

impl Module for VaultModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
            .provide_factory::<VaultClient, _, _>(|_| async { Ok(VaultClient::default()) })
            .provide_close::<VaultClient, _, _>(|vault| async move {
                vault.closed.store(true, Ordering::SeqCst);
                Ok(())
            })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}

#[injectable]
struct SessionTokenSource {
    #[inject]
    vault: Arc<VaultClient>,
}

#[async_trait]
impl MailTokenSource for SessionTokenSource {
    async fn token(&self) -> Result<MailToken, MailError> {
        if self.vault.closed.load(Ordering::SeqCst) {
            return Err(MailError::unavailable("the vault is closed"));
        }
        Ok(MailToken::new("vault", Duration::from_mins(60)))
    }
}

#[module(
    imports = [VaultModule, MailModule, LastWordModule],
    providers = [SessionTokenSource as dyn MailTokenSource],
)]
struct VaultFirstModule;

#[module(
    imports = [LastWordModule, MailModule, VaultModule],
    providers = [SessionTokenSource as dyn MailTokenSource],
)]
struct VaultLastModule;

#[tokio::test]
async fn a_last_mail_signs_in_before_what_its_token_comes_from_closes() {
    let authority = TestAuthority::new();
    for app in [
        HeadlessApp::builder().module::<VaultFirstModule>(),
        HeadlessApp::builder().module::<VaultLastModule>(),
    ] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.extensions(&["AUTH OAUTHBEARER"]);
        let app = app.provide(naming_a_user(dialling(&peer, &authority)));
        let app = app.build_headless().await.expect("boots");
        app.init().await.expect("serves");
        app.close().await;
        assert_eq!(peer.messages().len(), 1, "the last mail left");
    }
}

/// Tells by a mail that the vault answers nothing.
#[injectable]
struct AlertsService {
    #[inject]
    _mailer: Arc<Mailer>,
}

#[injectable]
struct AlertingTokenSource {
    #[inject]
    _alerts: Arc<AlertsService>,
}

#[async_trait]
impl MailTokenSource for AlertingTokenSource {
    async fn token(&self) -> Result<MailToken, MailError> {
        Err(MailError::unavailable("the vault answers nothing"))
    }
}

#[module(
    imports = [MailModule],
    providers = [AlertingTokenSource as dyn MailTokenSource, AlertsService],
)]
struct AlertingModule;

#[tokio::test]
async fn a_token_source_that_reaches_its_own_mailer_fails_the_boot_naming_the_chain() {
    let booted = HeadlessApp::builder()
        .provide(naming_a_user(MailConfig {
            url: "smtps://localhost".into(),
            ..sending()
        }))
        .module::<AlertingModule>()
        .build_headless()
        .await;
    let Err(refused) = booted else {
        panic!("a mail would wait on the token its own alert waits on");
    };
    let cycle = refused
        .downcast_ref::<ProviderCycleError>()
        .unwrap_or_else(|| panic!("not the cycle refusal: {refused:#}"));
    assert_eq!(
        cycle.chain,
        [
            "Arc<dyn MailTransport>",
            "AlertingTokenSource",
            "AlertsService",
            "Mailer",
            "Arc<dyn MailTransport>"
        ]
    );
}
