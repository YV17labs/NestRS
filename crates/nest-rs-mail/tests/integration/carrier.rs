use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nest_rs_config::{Environment, Namespaced as _, var_name};
use nest_rs_core::{
    Instance, Instanced, TaskContext, Unnamed, async_trait, injectable, instance, module,
};
use nest_rs_events::{EventBus, EventsModule, listeners};
use nest_rs_mail::{
    MailConfig, MailDelivery, MailError, MailMessage, MailModule, MailReceipt, MailTransport,
    Mailer, mail,
};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::{HeadlessApp, LogCapture, TestAppBuilder, TestAuthority, printed};
use tokio::task::JoinHandle;

use crate::module::{AcmeMailTransport, block_on, refused_at_boot};
use crate::smtp_peer::{CONNECT, MESSAGE, SmtpPeer};
use crate::transports::smtp::{SHORT, certificate, dialling, heard, signing_in, verbs};
use crate::{Newsletter, Recorder, WELCOME, newsletter, over, sending};

/// The mailer standing in for the default one.
#[instance]
struct Backup;

const NOT_TAKEN: &str = "the mail server did not take the mail";

fn welcome() -> MailMessage {
    WELCOME.to("ada@home.test").expect("a mail")
}

fn mailer<I: Instance>(app: &HeadlessApp) -> Arc<Mailer<I>> {
    app.container().get::<Mailer<I>>().expect("provided")
}

/// `config`, sending as the backup and handing over to nobody.
fn standing_in(config: MailConfig) -> MailConfig {
    MailConfig {
        from: "backup@elsewhere.test".parse().ok(),
        ..config
    }
}

/// The default mailer over `own`, `Backup`'s taking over from it.
fn followed(own: MailConfig, backup: MailConfig) -> TestAppBuilder {
    HeadlessApp::builder()
        .provide(MailConfig {
            fallback: Some("backup".to_owned()),
            ..own
        })
        .provide(Instanced::<Backup, MailConfig>::from(standing_in(backup)))
        .module::<MailModule>()
        .module::<MailModule<Backup>>()
}

/// The default mailer over a peer scripted by `script`, a second one standing in.
async fn two_servers(script: impl Fn(&SmtpPeer)) -> (HeadlessApp, SmtpPeer, SmtpPeer) {
    let authority = TestAuthority::new();
    let [own, backup] = [
        SmtpPeer::implicit_tls(&certificate(&authority)).await,
        SmtpPeer::implicit_tls(&certificate(&authority)).await,
    ];
    script(&own);
    let app = followed(
        signing_in(dialling(&own, &authority)),
        dialling(&backup, &authority),
    )
    .build_headless()
    .await
    .unwrap_or_else(|refused| panic!("{refused:#}"));
    (app, own, backup)
}

type Scripted = fn(&SmtpPeer);

#[tokio::test]
async fn a_mail_the_first_server_cannot_have_taken_leaves_by_the_second() {
    let scripts: [(&str, Scripted); 3] = [
        ("refused for now", |peer| peer.answers("MAIL", "451 later")),
        ("lost at DATA", |peer| peer.hangs_up("DATA")),
        ("signed in to nobody", |peer| {
            peer.answers("AUTH", "535 5.7.8 Words-marked");
        }),
    ];
    for (why, script) in scripts {
        let logs = LogCapture::install();
        let (app, own, backup) = two_servers(script).await;
        let receipt = mailer::<Unnamed>(&app)
            .send(welcome())
            .await
            .unwrap_or_else(|refused| panic!("{why}: {refused:?}"));
        let id = receipt.message_id();
        assert!(own.messages().is_empty(), "{why}");
        let accepted = backup.messages().remove(0);
        assert_eq!(accepted.from, "no-reply@acme.test", "{why}");
        assert!(accepted.data.contains("From: Acme <no-reply@acme.test>"));
        assert!(accepted.data.contains(&format!("Message-ID: {id}")));
        assert!(id.to_string().ends_with("@acme.test>"), "{id}");

        let line = logs.expect_one(nest_rs_mail::TARGET, NOT_TAKEN);
        assert_eq!(line.level, "warn");
        assert_eq!(line.field("instance"), None);
        for (field, value) in [
            ("backend", "smtp".to_owned()),
            ("fallback", "backup".to_owned()),
            ("mail", "WelcomeMail".to_owned()),
            ("message_id", id.to_string()),
        ] {
            assert_eq!(line.field(field), Some(value), "{why}");
        }
        assert!(line.field("error").is_some(), "{why}");
        let sent = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
        assert_eq!(sent.field("fallback").as_deref(), Some("backup"));
        assert_eq!(sent.field("instance"), None);
        for marked in ["home.test", "no-reply", "backup@", "marked"] {
            assert!(!logs.quotes(marked), "{why}: a line quotes {marked}");
        }
    }
}

#[tokio::test]
async fn a_mail_that_may_have_left_is_asked_of_no_other_server() {
    let (app, _own, backup) = two_servers(|peer| peer.hangs_up(MESSAGE)).await;
    let failed = mailer::<Unnamed>(&app)
        .send(welcome())
        .await
        .expect_err("its answer was lost");
    assert!(matches!(failed, MailError::Unconfirmed(_)), "{failed:?}");
    assert_eq!(backup.connections(), 0);
}

#[tokio::test]
async fn a_mail_the_first_server_refused_for_good_is_asked_of_no_other() {
    let logs = LogCapture::install();
    let (app, _own, backup) = two_servers(|peer| peer.answers("RCPT", "550 5.1.1 never")).await;
    let failed = mailer::<Unnamed>(&app)
        .send(welcome())
        .await
        .expect_err("refused");
    assert!(matches!(failed, MailError::Permanent(_)), "{failed:?}");
    assert_eq!(backup.connections(), 0);
    logs.expect_none(nest_rs_mail::TARGET, NOT_TAKEN);
}

/// The mail waiting for the one connection would else be given it, and dial a server
/// another mail just found unusable.
#[tokio::test]
async fn a_mail_waiting_on_a_server_that_proves_unusable_moves_on() {
    let authority = TestAuthority::new();
    let own = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    own.falls_silent(CONNECT);
    let backup = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        max_connections: 1,
        connect_timeout: SHORT,
        command_timeout: SHORT,
        ..dialling(&own, &authority)
    };
    let app = followed(config, dialling(&backup, &authority))
        .build_headless()
        .await
        .expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    let clock = StillClock::hold();
    let (first, second, ()) = tokio::join!(mailer.send(welcome()), mailer.send(welcome()), async {
        clock.until(|| own.taken(CONNECT)).await;
        clock.advance(SHORT + Duration::from_millis(1)).await;
    });
    first.expect("the second server takes it");
    second.expect("the second server takes it");
    assert_eq!(backup.messages().len(), 2);
    assert_eq!(own.connections(), 1);
}

/// What a mail or a check ran out of says nothing of the server: only what it did does.
#[tokio::test]
async fn a_bound_running_out_on_a_server_or_waiting_for_it_rests_nothing() {
    let authority = TestAuthority::new();
    let own = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    own.hold(MESSAGE);
    let backup = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        max_connections: 1,
        connect_timeout: SHORT / 2,
        command_timeout: SHORT / 2,
        send_timeout: SHORT,
        ..dialling(&own, &authority)
    };
    let app = followed(config, dialling(&backup, &authority))
        .build_headless()
        .await
        .expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    let sent = async || mailer.send(welcome()).await.map(drop);
    let clock = StillClock::hold();
    let asked = async { tokio::join!(sent(), sent(), mailer.check()) };
    let (on_it, waiting, checking) = clock.elapse_once(|| heard(&own, "DATA") > 0, asked).await;
    for cut in [on_it, waiting, checking] {
        assert!(matches!(cut, Err(MailError::Unanswered { .. })), "{cut:?}");
    }

    own.release();
    sent().await.expect("the first server is asked first");
    assert_eq!(backup.connections(), 0);
}

#[tokio::test]
async fn a_mail_none_took_fails_as_the_first_server_said() {
    let logs = LogCapture::install();
    let (app, _own, backup) = two_servers(|peer| peer.answers("MAIL", "451 later")).await;
    backup.answers("MAIL", "550 5.7.1 relaying denied");
    let failed = mailer::<Unnamed>(&app)
        .send(welcome())
        .await
        .expect_err("neither took it");
    assert!(matches!(failed, MailError::Transient(_)), "{failed:?}");
    assert!(printed(&failed).contains("451"), "{failed:?}");
    assert_eq!(verbs(&backup)[0][1], "MAIL");
    let lines: Vec<_> = logs
        .events()
        .into_iter()
        .filter(|event| event.message == NOT_TAKEN)
        .map(|line| {
            (
                line.field("instance"),
                line.field("fallback"),
                line.field("error").unwrap_or_default(),
            )
        })
        .collect();
    let [(own, own_next, own_error), (stood_in, next, error)] = &lines[..] else {
        panic!("{lines:?}");
    };
    assert_eq!(
        (own.as_deref(), own_next.as_deref()),
        (None, Some("backup"))
    );
    assert!(own_error.contains("451"), "{own_error}");
    assert_eq!(
        (stood_in.as_deref(), next.as_deref()),
        (Some("backup"), None)
    );
    assert!(error.contains("550"), "{error}");
}

/// `Backup`'s mailer over `transport`, in `app`.
fn backed(app: TestAppBuilder, transport: Arc<dyn MailTransport<Backup>>) -> TestAppBuilder {
    app.provide(Instanced::<Backup, MailConfig>::from(
        standing_in(sending()),
    ))
    .provide_dyn(transport)
    .module::<MailModule<Backup>>()
}

fn handing_to(name: &str) -> MailConfig {
    MailConfig {
        fallback: Some(name.to_owned()),
        ..sending()
    }
}

/// A server that cannot be used for as long as its flag stands.
fn down_for_now() -> (Arc<AtomicBool>, Arc<Recorder>) {
    let down = Arc::new(AtomicBool::new(true));
    let read = Arc::clone(&down);
    let server = Recorder::answering(move || {
        if read.load(Ordering::SeqCst) {
            return Err(MailError::unavailable("the server is down"));
        }
        Ok(())
    });
    (down, server)
}

#[tokio::test(start_paused = true)]
async fn a_server_that_could_not_be_used_rests_and_is_asked_last() {
    let (down, own) = down_for_now();
    let backup = Arc::new(Recorder::default());
    let app = backed(over(own.clone(), handing_to("backup")), backup.clone())
        .build_headless()
        .await
        .expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    let sent = async || mailer.send(welcome()).await.map(drop);
    sent().await.expect("the second takes it");
    down.store(false, Ordering::SeqCst);
    tokio::time::advance(Duration::from_millis(3900)).await;
    sent().await.expect("the second is asked first");
    assert_eq!((own.asked(), backup.asked()), (1, 2));
    tokio::time::advance(Duration::from_millis(2200)).await;
    sent().await.expect("the first is back");
    assert_eq!((own.asked(), backup.asked()), (2, 2));
}

#[tokio::test(start_paused = true)]
async fn a_check_asks_its_own_server_alone_and_says_whether_it_rests() {
    let (down, own) = down_for_now();
    let backup = Arc::new(Recorder::default());
    let app = backed(over(own.clone(), handing_to("backup")), backup.clone())
        .build_headless()
        .await
        .expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    let failed = mailer.check().await.expect_err("the second is not asked");
    assert!(matches!(failed, MailError::Unavailable(_)), "{failed:?}");
    mailer.send(welcome()).await.expect("the second takes it");
    assert_eq!((own.asked(), backup.asked()), (0, 1), "the first rests");

    down.store(false, Ordering::SeqCst);
    mailer.check().await.expect("the server is back");
    mailer.send(welcome()).await.expect("the first takes it");
    assert_eq!((own.asked(), backup.asked()), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn a_resting_server_is_still_asked_where_no_other_takes_the_mail() {
    let own = Recorder::answering(|| Err(MailError::unavailable("the server is down")));
    let backup = Recorder::answering(|| Err(MailError::permanent("unknown sender")));
    let app = backed(over(own.clone(), handing_to("backup")), backup.clone())
        .build_headless()
        .await
        .expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    for asked in 1..=2 {
        let failed = mailer.send(welcome()).await.expect_err("none takes it");
        assert!(matches!(failed, MailError::Unavailable(_)), "{failed:?}");
        assert_eq!((own.asked(), backup.asked()), (asked, asked));
    }
}

/// A server refusing each mail once `after` passed.
struct Late {
    after: Duration,
    refusal: fn() -> MailError,
}

#[async_trait]
impl<I: Instance> MailTransport<I> for Late {
    async fn deliver(&self, _: &MailDelivery) -> Result<MailReceipt, MailError> {
        tokio::time::sleep(self.after).await;
        Err((self.refusal)())
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn no_server_is_asked_once_the_bound_is_over() {
    let bound = Duration::from_secs(1);
    let config = || MailConfig {
        send_timeout: bound,
        ..handing_to("backup")
    };
    let own = Late {
        after: bound,
        refusal: || MailError::transient("later"),
    };
    let backup = Arc::new(Recorder::default());
    let app = backed(over(Arc::new(own), config()), backup.clone())
        .build_headless()
        .await
        .expect("boots");
    let sent = mailer::<Unnamed>(&app).send(welcome()).await;
    let failed = sent.expect_err("refused as the bound ended");
    assert!(matches!(failed, MailError::Transient(_)), "{failed:?}");
    assert_eq!(backup.asked(), 0);

    // The own server, resting, is asked last: the bound ends before.
    let (_, own) = down_for_now();
    let backup = Late {
        after: bound,
        refusal: || MailError::permanent("unknown sender"),
    };
    let app = backed(over(own.clone(), config()), Arc::new(backup))
        .build_headless()
        .await
        .expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    mailer.check().await.expect_err("it is down");
    let logs = LogCapture::install();
    let failed = mailer.send(welcome()).await.expect_err("none took it");
    assert!(matches!(failed, MailError::Unanswered { .. }), "{failed:?}");
    assert_eq!(own.asked(), 0);
    let line = logs.expect_one(nest_rs_mail::TARGET, NOT_TAKEN);
    assert_eq!(line.field("instance").as_deref(), Some("backup"));
    assert_eq!(line.field("fallback"), None);
}

/// An app whose own server hands over to `Backup`'s, then to `Newsletter`'s.
async fn chain_of(
    own: Arc<dyn MailTransport>,
    backup: Arc<dyn MailTransport<Backup>>,
    third: Arc<dyn MailTransport<Newsletter>>,
) -> HeadlessApp {
    let app = over(own, handing_to("backup"))
        .provide(Instanced::<Backup, MailConfig>::from(handing_to(
            "newsletter",
        )))
        .provide_dyn(backup)
        .module::<MailModule<Backup>>();
    newsletter(app, third)
        .module::<MailModule<Newsletter>>()
        .build_headless()
        .await
        .expect("boots")
}

#[tokio::test(start_paused = true)]
async fn a_server_found_unusable_since_the_send_began_is_asked_last() {
    let own = Late {
        after: Duration::from_secs(1),
        refusal: || MailError::transient("later"),
    };
    let (_, backup) = down_for_now();
    let third = Arc::new(Recorder::default());
    let app = chain_of(Arc::new(own), backup.clone(), third.clone()).await;
    let (own, second) = (mailer::<Unnamed>(&app), mailer::<Backup>(&app));
    let (sent, checked) = tokio::join!(own.send(welcome()), second.check());
    checked.expect_err("the second is down");
    sent.expect("the third takes it");
    assert_eq!((backup.asked(), third.asked()), (0, 1));
}

#[tokio::test]
async fn a_fallback_s_receipt_is_the_one_answered() {
    let own = Recorder::answering(|| Err(MailError::unavailable("the server is down")));
    let backup = Arc::new(Recorder {
        backend_id: Some("acme-42"),
        ..Recorder::default()
    });
    let app = backed(over(own, handing_to("backup")), backup.clone())
        .build_headless()
        .await
        .expect("boots");
    let receipt = mailer::<Unnamed>(&app)
        .send(welcome())
        .await
        .expect("the second takes it");
    assert_eq!(receipt.backend_id(), Some("acme-42"));
    assert_eq!(receipt.message_id().to_string(), backup.accepted()[0].0);
}

#[module(
    imports = [MailModule, MailModule<Backup>, MailModule<Newsletter>],
    providers = [AcmeMailTransport as dyn MailTransport<Backup>],
)]
struct ListedForBackup;

#[tokio::test(start_paused = true)]
async fn a_fallback_reaches_a_transport_the_app_lists_and_it_rests_as_any_other() {
    let own = Recorder::answering(|| Err(MailError::unavailable("the server is down")));
    let (down, listed) = down_for_now();
    down.store(false, Ordering::SeqCst);
    let third = Arc::new(Recorder::default());
    let app = over(own, handing_to("backup"))
        .provide(Instanced::<Backup, MailConfig>::from(handing_to(
            "newsletter",
        )))
        .provide_arc(listed.clone());
    let app = newsletter(app, third.clone())
        .module::<ListedForBackup>()
        .build_headless()
        .await
        .expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    let sent = async || mailer.send(welcome()).await.map(drop);
    sent().await.expect("the listed one takes it");
    assert_eq!((listed.asked(), third.asked()), (1, 0));

    down.store(true, Ordering::SeqCst);
    sent().await.expect("the third takes it");
    assert_eq!((listed.asked(), third.asked()), (2, 1));
    sent().await.expect("the third is asked first");
    assert_eq!(
        (listed.asked(), third.asked()),
        (2, 2),
        "the listed one rests"
    );
}

/// Sends each mail by another mailer.
#[injectable]
struct ForwardingMailTransport {
    #[inject]
    letters: Arc<Mailer<Newsletter>>,
}

#[async_trait]
impl MailTransport for ForwardingMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        self.letters.send(welcome()).await?;
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        self.letters.check().await
    }
}

#[module(
    imports = [MailModule, MailModule<Newsletter>],
    providers = [ForwardingMailTransport as dyn MailTransport],
)]
struct ForwardedModule;

#[tokio::test]
async fn a_mailer_whose_transport_sends_by_one_falling_back_to_it_is_not_asked_again() {
    let logs = LogCapture::install();
    let (down, letters) = down_for_now();
    let own_config = Instanced::<Newsletter, MailConfig>::from(handing_to("default"));
    let app = HeadlessApp::builder()
        .provide(sending())
        .provide(own_config)
        .provide_dyn(letters.clone() as Arc<dyn MailTransport<Newsletter>>)
        .module::<ForwardedModule>()
        .build_headless()
        .await
        .expect("boots");
    let failed = mailer::<Unnamed>(&app).send(welcome()).await;
    let failed = failed.expect_err("both lead to the server that is down");
    assert!(printed(&failed).contains("the server is down"), "{failed}");
    assert_eq!(letters.asked(), 1);
    let lines = logs.events().into_iter();
    let refused: Vec<_> = lines.filter(|line| line.message == NOT_TAKEN).collect();
    let [_, own] = &refused[..] else {
        panic!("two servers, each asked once: {refused:?}");
    };
    assert_eq!(own.field("instance"), None);
    assert!(
        own.field("error")
            .expect("why")
            .contains("leads back to it")
    );

    down.store(false, Ordering::SeqCst);
    let sent = mailer::<Unnamed>(&app).send(welcome()).await;
    sent.expect("the next mail is another one");
}

#[mail(subject = "A mail left", text = "It left.")]
struct AuditMail;

fn audit() -> MailMessage {
    AuditMail.to("audit@home.test").expect("a mail")
}

#[derive(Clone)]
struct WelcomedEvent;

/// Takes every mail, and has each welcome audited by another: a listener it waits on sends
/// one by this very mailer, and a task it leaves one by a mailer falling back to it.
#[injectable]
struct AuditedMailTransport {
    #[inject]
    letters: Arc<Mailer<Newsletter>>,
    #[inject]
    bus: Arc<EventBus>,
    left: Mutex<Option<JoinHandle<Result<MailReceipt, MailError>>>>,
}

#[async_trait]
impl MailTransport for AuditedMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        if delivery.message().name() == welcome().name() {
            self.bus.emit(WelcomedEvent).await;
            let letters = Arc::clone(&self.letters);
            let sending = async move { letters.send(audit()).await };
            let left = tokio::spawn(TaskContext::current().carry(sending));
            *self.left.lock().expect("lock") = Some(left);
        }
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }
}

#[injectable]
struct AuditListener {
    #[inject]
    mailer: Arc<Mailer>,
    sent: Mutex<Option<Result<MailReceipt, MailError>>>,
}

#[listeners]
impl AuditListener {
    #[on_event]
    async fn on_welcomed(&self, _: WelcomedEvent) {
        let sent = self.mailer.send(audit()).await;
        *self.sent.lock().expect("lock") = Some(sent);
    }
}

#[module(
    imports = [EventsModule, MailModule, MailModule<Newsletter>],
    providers = [AuditedMailTransport as dyn MailTransport, AuditListener],
)]
struct AuditedModule;

/// An app that audits, `Newsletter`'s server down and falling back to the audited one, once
/// a welcome left.
async fn audited() -> HeadlessApp {
    let app = HeadlessApp::builder()
        .provide(sending())
        .provide(Instanced::<Newsletter, MailConfig>::from(handing_to(
            "default",
        )))
        .provide_dyn(down_for_now().1 as Arc<dyn MailTransport<Newsletter>>)
        .module::<AuditedModule>()
        .build_headless()
        .await
        .expect("boots");
    let sent = mailer::<Unnamed>(&app).send(welcome()).await;
    sent.expect("the welcome leaves");
    app
}

#[tokio::test]
async fn a_task_a_transport_leaves_sends_another_mail_by_a_mailer_falling_back_to_it() {
    let app = audited().await;
    let transport = app.container().get::<AuditedMailTransport>();
    let left = transport.expect("listed").left.lock().expect("lock").take();
    let sent = left.expect("a task").await.expect("joined");
    sent.expect("another mail is not the one being handed over");
}

#[tokio::test]
async fn a_listener_a_transport_waits_on_sends_another_mail_by_its_mailer() {
    let app = audited().await;
    let listener = app.container().get::<AuditListener>().expect("listed");
    let sent = listener.sent.lock().expect("lock").take();
    sent.expect("heard")
        .expect("another mail is not the one being handed over");
}

#[tokio::test]
async fn a_mailer_with_no_fallback_says_nothing_of_its_failure() {
    let logs = LogCapture::install();
    let own = Recorder::answering(|| Err(MailError::unavailable("the server is down")));
    let app = over(own, sending()).build_headless().await.expect("boots");
    let mailer = mailer::<Unnamed>(&app);
    mailer.send(welcome()).await.expect_err("no server");
    logs.expect_none(nest_rs_mail::TARGET, NOT_TAKEN);
}

#[module(imports = [MailModule, MailModule<Backup>])]
struct Both;

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_fallback_naming_no_opened_mailer_or_leading_back_is_refused() {
    figment::Jail::expect_with(|jail| {
        jail.clear_env();
        jail.set_env(Environment::var_name(), "test");
        let gone = "smtps://mail.test";
        for namespace in [MailConfig::NAMESPACE, "mail__backup"] {
            jail.set_env(var_name(namespace, "URL"), gone);
            jail.set_env(var_name(namespace, "FROM"), "no-reply@acme.test");
        }
        let own = var_name("mail", "FALLBACK");
        let named = var_name("mail__backup", "FALLBACK");

        jail.set_env(&own, "s3cr3t");
        let said = block_on(refused_at_boot::<Both>());
        for part in [
            own.as_str(),
            "names no mailer this app opens (it opens default, backup)",
        ] {
            assert!(said.contains(part), "{said}");
        }
        assert!(!said.contains("s3cr3t"), "{said}");

        // To itself, then through the other.
        jail.set_env(&own, "default");
        let said = block_on(refused_at_boot::<Both>());
        assert!(said.contains(&own) && said.contains("leads back"), "{said}");
        jail.set_env(&own, "backup");
        jail.set_env(&named, "default");
        let said = block_on(refused_at_boot::<Both>());
        assert!(
            said.contains(&named) && said.contains("leads back"),
            "{said}"
        );
        Ok(())
    });
}
