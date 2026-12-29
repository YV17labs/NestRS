use std::sync::{Arc, Mutex};
use std::time::Duration;

use nest_rs_authn::{AUTHENTICATE_TIMEOUT, AuthError, AuthnGuard, Strategy};
use nest_rs_config::{Environment, Namespaced as _, var_name};
use nest_rs_core::{
    App, BudgetPastNetError, Collecting, ContainerBuilder, ContestedDeclarationError,
    DuplicateProviderError, Instance, Module, ProviderCycleError, Registering, async_trait,
    injectable, module,
};
use nest_rs_http::Request;
use nest_rs_mail::{
    BACKEND_REMEDY, MailConfig, MailDelivery, MailDkim, MailError, MailMessage, MailModule,
    MailReceipt, MailTransport, Mailer,
};
use nest_rs_testing::{HeadlessApp, LogCapture, TestAppBuilder, TestAuthority, printed};

use crate::transports::smtp::signing_in;
use crate::{Newsletter, Recorder, WELCOME, newsletter, over, sending, stopped};

/// A vendor's transport, for any mailer, over whatever the vendor's own client is.
#[injectable]
pub(crate) struct AcmeMailTransport {
    #[inject]
    sent: Arc<Recorder>,
}

#[async_trait]
impl<I: Instance> MailTransport<I> for AcmeMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        let message = delivery.message();
        if message.subject().is_empty() {
            return Err(MailError::permanent("a mail has a subject here"));
        }
        self.sent.take(delivery)?;
        Ok(MailReceipt::new(delivery).with_backend_id("acme-42"))
    }

    async fn check(&self) -> Result<(), MailError> {
        self.sent.answer()
    }

    async fn close(&self) -> Result<(), MailError> {
        self.sent.close();
        Ok(())
    }
}

/// The vendor's binding: a module declaring its transport, which supersedes the
/// one the URL names.
struct AcmeMailModule;

impl Module for AcmeMailModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder.provide_declared_factory::<Arc<dyn MailTransport>, _, _>(
            BACKEND_REMEDY,
            |container| async move {
                let sent = container.get::<Recorder>().unwrap_or_default();
                Ok(Arc::new(AcmeMailTransport { sent }) as Arc<dyn MailTransport>)
            },
        )
    }
}

fn in_memory() -> MailConfig {
    MailConfig {
        url: "memory:///".into(),
        ..sending()
    }
}

#[module(imports = [MailModule::for_root(in_memory()), AcmeMailModule])]
struct VendorAfterThePort;

#[module(imports = [AcmeMailModule, MailModule::for_root(in_memory())])]
struct VendorBeforeThePort;

#[tokio::test]
async fn a_vendor_s_transport_supersedes_the_url_s_wherever_it_is_imported() {
    for app in [
        HeadlessApp::builder().module::<VendorAfterThePort>(),
        HeadlessApp::builder().module::<VendorBeforeThePort>(),
    ] {
        let sent = Arc::new(Recorder::default());
        let app = app
            .provide_arc(sent.clone())
            .build_headless()
            .await
            .expect("one binding boots");
        let mailer = app.container().get::<Mailer>().expect("provided");
        mailer
            .send(WELCOME.to("ada@acme.test").expect("a mail"))
            .await
            .expect("accepted");
        assert_eq!(sent.accepted().len(), 1, "the vendor's transport sent it");
    }
}

struct OtherMailModule;

impl Module for OtherMailModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
            .provide_declared_factory::<Arc<dyn MailTransport>, _, _>(BACKEND_REMEDY, |_| async {
                Ok(Arc::new(Recorder::default()) as Arc<dyn MailTransport>)
            })
    }
}

#[module(imports = [MailModule::for_root(in_memory()), AcmeMailModule, OtherMailModule])]
struct TwoVendors;

#[tokio::test]
async fn two_vendors_fail_the_boot_naming_both() {
    let Err(refused) = App::builder().module::<TwoVendors>().build().await else {
        panic!("two transports, one port");
    };
    assert!(
        refused
            .downcast_ref::<ContestedDeclarationError>()
            .is_some(),
        "{refused:#}"
    );
    let said = format!("{refused:#}");
    for named in ["AcmeMailModule", "OtherMailModule", BACKEND_REMEDY] {
        assert!(said.contains(named), "{named} in {said}");
    }
}

#[module(providers = [AcmeMailTransport as dyn MailTransport])]
struct ListedModule;

#[module(imports = [MailModule], providers = [AcmeMailTransport as dyn MailTransport])]
struct ListedBesideThePort;

#[module(imports = [ListedModule, MailModule])]
struct ListedBeforeThePort;

#[module(imports = [MailModule, ListedModule])]
struct ListedAfterThePort;

fn welcome() -> MailMessage {
    WELCOME.to("ada@acme.test").expect("a mail")
}

#[tokio::test]
async fn a_listed_transport_sends_wherever_it_stands_and_asks_for_no_url() {
    for config in [sending, in_memory] {
        for app in [
            HeadlessApp::builder().module::<ListedBesideThePort>(),
            HeadlessApp::builder().module::<ListedBeforeThePort>(),
            HeadlessApp::builder().module::<ListedAfterThePort>(),
        ] {
            let logs = LogCapture::install();
            let sent = Arc::new(Recorder::default());
            let app = app
                .provide(config())
                .provide_arc(sent.clone())
                .build_headless()
                .await
                .expect("the listed transport is the mailer's");
            let mailer = app.container().get::<Mailer>().expect("provided");
            mailer.check().await.expect("it answers");
            let receipt = mailer.send(welcome()).await.expect("accepted");
            assert_eq!(receipt.backend_id(), Some("acme-42"));
            assert_eq!(sent.accepted().len(), 1, "the listed transport sent it");
            let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
            assert_eq!(line.field("backend").as_deref(), Some("AcmeMailTransport"));
            assert_eq!(sent.closed(), 0);
            stopped(app).await;
            assert_eq!(sent.closed(), 1, "closed with the app");
        }
    }

    let app = HeadlessApp::builder()
        .provide(sending())
        .provide_arc(Recorder::answering(|| Err(MailError::transient("later"))))
        .module::<ListedBesideThePort>()
        .build_headless()
        .await
        .expect("boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    let failed = mailer.check().await.expect_err("what it answers a check");
    assert!(matches!(failed, MailError::Transient(_)), "{failed:?}");
}

/// What a vendor's client is opened over, keeping what ended in order.
#[derive(Default)]
struct Broker(Mutex<Vec<&'static str>>);

impl Broker {
    fn ended(&self, what: &'static str) {
        self.0.lock().expect("lock").push(what);
    }
}

struct BrokerModule;

impl Module for BrokerModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
            .provide_factory(|_| async { Ok(Broker::default()) })
            .provide_close::<Broker, _, _>(|broker| async move {
                broker.ended("closed");
                Ok(())
            })
    }
}

/// A transport handing its last mails to the broker as it closes.
#[injectable]
struct BrokerMailTransport {
    #[inject]
    broker: Arc<Broker>,
}

#[async_trait]
impl MailTransport for BrokerMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }

    async fn close(&self) -> Result<(), MailError> {
        self.broker.ended("flushed");
        Ok(())
    }
}

#[module(
    imports = [MailModule, BrokerModule],
    providers = [BrokerMailTransport as dyn MailTransport],
)]
struct BrokerAfterThePort;

#[module(
    imports = [BrokerModule, MailModule],
    providers = [BrokerMailTransport as dyn MailTransport],
)]
struct BrokerBeforeThePort;

#[tokio::test]
async fn a_listed_transport_closes_while_what_it_injects_is_open_wherever_that_is_imported() {
    for app in [
        HeadlessApp::builder().module::<BrokerAfterThePort>(),
        HeadlessApp::builder().module::<BrokerBeforeThePort>(),
    ] {
        let app = app
            .provide(sending())
            .build_headless()
            .await
            .expect("boots");
        let broker = app.container().get::<Broker>().expect("provided");
        stopped(app).await;
        assert_eq!(*broker.0.lock().expect("lock"), ["flushed", "closed"]);
    }
}

/// Where an app's AMQP client keeps what ended, in order.
#[derive(Clone, Default)]
struct AmqpConfig(Arc<Mutex<Vec<&'static str>>>);

struct AmqpConnection(AmqpConfig);
struct AmqpChannel(AmqpConfig);

/// Opens a connection and a channel over it in its `register`, which declares nothing.
struct AmqpModule;

impl Module for AmqpModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        let config = builder.snapshot().get::<AmqpConfig>().expect("seeded");
        builder
            .provide(AmqpConnection((*config).clone()))
            .provide_close::<AmqpConnection, _, _>(|connection| async move {
                connection.0.ended("connection");
                Ok(())
            })
            .provide(AmqpChannel((*config).clone()))
            .provide_close::<AmqpChannel, _, _>(|channel| async move {
                channel.0.ended("channel");
                Ok(())
            })
    }
}

impl AmqpConfig {
    fn ended(&self, what: &'static str) {
        self.0.lock().expect("lock").push(what);
    }
}

#[injectable]
struct AmqpMailTransport {
    #[inject]
    channel: Arc<AmqpChannel>,
}

#[async_trait]
impl MailTransport for AmqpMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        self.channel.0.ended("mail");
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }

    async fn close(&self) -> Result<(), MailError> {
        self.channel.0.ended("transport");
        Ok(())
    }
}

#[module(
    imports = [MailModule, AmqpModule],
    providers = [AmqpMailTransport as dyn MailTransport],
)]
struct AmqpAfterThePort;

#[module(
    imports = [AmqpModule, MailModule],
    providers = [AmqpMailTransport as dyn MailTransport],
)]
struct AmqpBeforeThePort;

/// What ends as an app over the AMQP transport stops, in order.
async fn ended_over_amqp(app: TestAppBuilder) -> Vec<&'static str> {
    let logs = LogCapture::install();
    let config = AmqpConfig::default();
    let app = app
        .provide(sending())
        .provide(config.clone())
        .build_headless()
        .await
        .expect("boots");
    stopped(app).await;
    assert!(logs.events_at(tracing::Level::WARN).is_empty());
    config.0.lock().expect("lock").clone()
}

#[tokio::test]
async fn a_listed_transport_closes_before_what_a_register_opened_for_it() {
    for app in [
        HeadlessApp::builder().module::<AmqpAfterThePort>(),
        HeadlessApp::builder().module::<AmqpBeforeThePort>(),
    ] {
        let ended = ended_over_amqp(app).await;
        assert_eq!(ended, ["transport", "channel", "connection"]);
    }
}

/// Says a last word, by a mail, as it closes.
struct LastWord(Arc<Mailer>);

pub(crate) struct LastWordModule;

impl Module for LastWordModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
            .provide_factory_after::<LastWord, (Mailer,), _, _>(|container| async move {
                Ok(LastWord(container.get::<Mailer>().expect("declared")))
            })
            .provide_close::<LastWord, _, _>(|last| async move {
                last.0.send(welcome()).await?;
                Ok(())
            })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}

#[module(
    imports = [LastWordModule, MailModule, AmqpModule],
    providers = [AmqpMailTransport as dyn MailTransport],
)]
struct LastWordBeforeThePort;

#[module(
    imports = [AmqpModule, MailModule, LastWordModule],
    providers = [AmqpMailTransport as dyn MailTransport],
)]
struct LastWordAfterThePort;

#[tokio::test]
async fn what_a_factory_opened_over_the_mailer_sends_its_last_mail_before_the_transport_closes() {
    for app in [
        HeadlessApp::builder().module::<LastWordBeforeThePort>(),
        HeadlessApp::builder().module::<LastWordAfterThePort>(),
    ] {
        let ended = ended_over_amqp(app).await;
        assert_eq!(ended, ["mail", "transport", "channel", "connection"]);
    }
}

#[module(
    imports = [
        MailModule::for_root(in_memory()),
        MailModule::for_root((Newsletter, sending())),
    ],
    providers = [AcmeMailTransport as dyn MailTransport<Newsletter>],
)]
struct ListedForNewsletter;

#[tokio::test]
async fn a_transport_listed_for_a_named_mailer_is_that_one_s_alone() {
    let logs = LogCapture::install();
    let sent = Arc::new(Recorder::default());
    let app = HeadlessApp::builder()
        .provide_arc(sent.clone())
        .module::<ListedForNewsletter>()
        .build_headless()
        .await
        .expect("boots");
    let default = app.container().get::<Mailer>().expect("provided");
    default.send(welcome()).await.expect("accepted");
    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.field("backend").as_deref(), Some("memory"));
    assert!(sent.accepted().is_empty(), "the default keeps its URL's");

    let named = app
        .container()
        .get::<Mailer<Newsletter>>()
        .expect("provided");
    named.send(welcome()).await.expect("accepted");
    assert_eq!(sent.accepted().len(), 1, "the listed transport sent it");
}

/// Answers the bounces its transport reads, by a mail.
#[injectable]
struct BouncesService {
    #[inject]
    _mailer: Arc<Mailer>,
}

#[injectable]
struct BouncingMailTransport {
    #[inject]
    _bounces: Arc<BouncesService>,
}

#[async_trait]
impl<I: Instance> MailTransport<I> for BouncingMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }
}

#[module(
    imports = [MailModule],
    providers = [BouncingMailTransport as dyn MailTransport, BouncesService],
)]
struct BouncingItselfModule;

#[module(
    imports = [
        MailModule::for_root(in_memory()),
        MailModule::for_root((Newsletter, sending())),
    ],
    providers = [BouncingMailTransport as dyn MailTransport<Newsletter>, BouncesService],
)]
struct BouncingByAnotherModule;

#[tokio::test]
async fn a_listed_transport_that_reaches_its_own_mailer_fails_the_boot_naming_the_chain() {
    let app = HeadlessApp::builder().provide(sending());
    let booted = app.module::<BouncingItselfModule>().build_headless().await;
    let Err(refused) = booted else {
        panic!("the mailer and its transport would hold each other for ever");
    };
    let cycle = refused
        .downcast_ref::<ProviderCycleError>()
        .unwrap_or_else(|| panic!("not the cycle refusal: {refused:#}"));
    assert_eq!(cycle.module, "BouncingItselfModule");
    assert_eq!(
        cycle.chain,
        [
            "Mailer",
            "BouncingMailTransport",
            "BouncesService",
            "Mailer"
        ]
    );

    HeadlessApp::builder()
        .module::<BouncingByAnotherModule>()
        .build_headless()
        .await
        .expect("one mailer's transport may send by another");
}

#[tokio::test]
async fn an_app_with_nothing_to_report_skips_no_hook_of_the_framework() {
    let logs = LogCapture::install();
    let app = HeadlessApp::builder()
        .provide(in_memory())
        .module::<MailModule>()
        .build_headless();
    crate::stopped(app.await.expect("boots")).await;
    let mut lines = logs.events();
    lines.retain(|line| {
        let host = line.field("host").unwrap_or_default();
        line.message.starts_with("skipped lifecycle hook") && host.ends_with("Module")
    });
    assert!(lines.is_empty(), "{lines:#?}");
}

pub(crate) const UNREAD: &str =
    "nothing the mailer opens reads this setting: the app binds a transport of its own";

#[module(
    imports = [MailModule, MailModule::for_root((Newsletter, in_memory()))],
    providers = [
        AcmeMailTransport as dyn MailTransport,
        AcmeMailTransport as dyn MailTransport<Newsletter>,
    ],
)]
struct ListedForBoth;

#[tokio::test]
async fn a_transport_serving_two_mailers_is_closed_once_for_each() {
    let sent = Arc::new(Recorder::default());
    let app = HeadlessApp::builder()
        .provide(sending())
        .provide_arc(sent.clone())
        .module::<ListedForBoth>()
        .build_headless()
        .await
        .expect("boots");
    stopped(app).await;
    assert_eq!(sent.closed(), 2);
}

#[tokio::test]
async fn each_setting_beside_a_listed_transport_is_said_once_to_be_read_by_nothing() {
    let of_a_server = || MailConfig {
        url: "smtps://marked.test".into(),
        hostname: Some("marked.acme.test".into()),
        tls: TestAuthority::new().client_tls(),
        connect_timeout: Duration::from_secs(3),
        max_connections: 3,
        send_timeout: Duration::from_secs(12),
        ..signing_in(sending())
    };
    let logs = LogCapture::install();
    HeadlessApp::builder()
        .provide(of_a_server())
        .provide(Recorder::default())
        .module::<ListedForBoth>()
        .build_headless()
        .await
        .expect("boots");
    let said: Vec<_> = logs
        .events()
        .into_iter()
        .filter(|line| line.message == UNREAD)
        .map(|line| {
            assert_eq!(
                (line.level.as_str(), &*line.target),
                ("warn", "nest_rs::mail")
            );
            assert_eq!(line.field("backend").as_deref(), Some("AcmeMailTransport"));
            (line.field("instance"), line.field("variable"))
        })
        .collect();
    let of_the_default = [
        "URL",
        "HOSTNAME",
        "USERNAME",
        "PASSWORD",
        "TLS_CA_CERT",
        "CONNECT_TIMEOUT_SECS",
    ]
    .map(|key| (None, Some(var_name("mail", key))));
    let named = Some("newsletter".to_owned());
    let of_the_named = (named, Some(var_name("mail__newsletter", "URL")));
    assert_eq!(said.len(), of_the_default.len() + 1, "{said:?}");
    for line in of_the_default.into_iter().chain([of_the_named]) {
        assert!(said.contains(&line), "{line:?} in {said:?}");
    }
    for quoted in ["marked", "Password", "memory:", "BEGIN CERTIFICATE"] {
        assert!(!logs.quotes(quoted), "a line quotes {quoted}");
    }

    let blank = MailConfig {
        url: "  ".into(),
        ..sending()
    };
    let logs = LogCapture::install();
    for app in [
        HeadlessApp::builder()
            .provide(blank)
            .module::<ListedBesideThePort>(),
        HeadlessApp::builder()
            .provide(in_memory())
            .module::<MailModule>(),
        HeadlessApp::builder()
            .provide(of_a_server())
            .module::<MailModule>(),
        HeadlessApp::builder()
            .provide(of_a_server())
            .override_dyn::<dyn MailTransport>(Arc::new(Recorder::default()))
            .module::<MailModule>(),
    ] {
        let booted = app.provide(Recorder::default()).build_headless().await;
        booted.expect("boots");
    }
    logs.expect_none(nest_rs_mail::TARGET, UNREAD);
}

/// An app's client over the server the mailer's settings name.
#[injectable]
struct RelayClient {
    #[inject]
    _config: Arc<MailConfig>,
}

#[injectable]
struct RelayMailTransport {
    #[inject]
    _client: Arc<RelayClient>,
}

#[async_trait]
impl<I: Instance> MailTransport<I> for RelayMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }
}

#[module(
    imports = [MailModule],
    providers = [RelayMailTransport as dyn MailTransport, RelayClient],
)]
struct RelayedModule;

#[module(
    imports = [
        MailModule::for_root(in_memory()),
        MailModule::for_root((Newsletter, MailConfig {
            url: "smtps://marked.test".into(),
            ..sending()
        })),
    ],
    providers = [RelayMailTransport as dyn MailTransport<Newsletter>, RelayClient],
)]
struct RelayedForNewsletter;

#[tokio::test]
async fn a_transport_that_reads_its_mailer_s_settings_leaves_none_to_say() {
    let logs = LogCapture::install();
    let of_a_server = MailConfig {
        url: "smtps://marked.test".into(),
        ..sending()
    };
    HeadlessApp::builder()
        .provide(of_a_server)
        .module::<RelayedModule>()
        .build_headless()
        .await
        .expect("boots");
    logs.expect_none(nest_rs_mail::TARGET, UNREAD);

    HeadlessApp::builder()
        .module::<RelayedForNewsletter>()
        .build_headless()
        .await
        .expect("boots");
    let line = logs.expect_one(nest_rs_mail::TARGET, UNREAD);
    assert_eq!(line.field("instance").as_deref(), Some("newsletter"));
}

#[module(
    imports = [MailModule::for_root(in_memory())],
    providers = [AcmeMailTransport as dyn MailTransport<Newsletter>],
)]
struct ListedForOneUnopened;

#[module(providers = [AcmeMailTransport as dyn MailTransport])]
struct ListedWithNoPort;

/// Hands each mail to another mailer's transport, whose mailer nobody opens.
#[injectable]
struct WrappingMailTransport {
    #[inject]
    inner: Arc<dyn MailTransport<Newsletter>>,
}

#[async_trait]
impl MailTransport for WrappingMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        self.inner.deliver(delivery).await
    }

    async fn check(&self) -> Result<(), MailError> {
        self.inner.check().await
    }
}

#[module(
    imports = [MailModule::for_root(in_memory())],
    providers = [
        AcmeMailTransport as dyn MailTransport<Newsletter>,
        WrappingMailTransport as dyn MailTransport,
    ],
)]
struct WrappingAListedOne;

/// The same, each opened by a factory.
struct WrappingADeclaredOne;

impl Module for WrappingADeclaredOne {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        type Inner = Arc<dyn MailTransport<Newsletter>>;
        builder
            .import::<MailModule>()
            .provide_declared_factory::<Inner, _, _>(BACKEND_REMEDY, |container| async move {
                let sent = container.get::<Recorder>().unwrap_or_default();
                Ok(Arc::new(AcmeMailTransport { sent }) as Inner)
            })
            .provide_declared_factory_after::<Arc<dyn MailTransport>, (Inner,), _, _>(
                BACKEND_REMEDY,
                |container| async move {
                    let inner = container.get_dyn().expect("declared above");
                    Ok(Arc::new(WrappingMailTransport { inner }) as Arc<dyn MailTransport>)
                },
            )
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.import::<MailModule>()
    }
}

async fn served(app: TestAppBuilder) -> LogCapture {
    let logs = LogCapture::install();
    let app = app.provide(Recorder::default()).build_headless().await;
    app.expect("boots").init().await.expect("serves");
    logs
}

const UNOPENED: &str = "no module opens the mailer this transport is bound for";

#[tokio::test]
async fn a_transport_bound_for_a_mailer_nobody_opens_is_said_once_naming_it() {
    let newsletter = "nest_rs::mail::MailModule<Newsletter>";
    let default = "nest_rs::mail::MailModule";
    let acme = Some("AcmeMailTransport");
    for (app, mailer, import, transport, module) in [
        (
            HeadlessApp::builder().module::<ListedForOneUnopened>(),
            "Mailer<Newsletter>",
            newsletter,
            acme,
            Some("ListedForOneUnopened"),
        ),
        (
            HeadlessApp::builder().module::<ListedWithNoPort>(),
            "Mailer",
            default,
            acme,
            Some("ListedWithNoPort"),
        ),
        // A factory's value has no name of its own.
        (
            HeadlessApp::builder().module::<AcmeMailModule>(),
            "Mailer",
            default,
            None,
            None,
        ),
    ] {
        let line = served(app).await.expect_one(nest_rs_mail::TARGET, UNOPENED);
        assert_eq!(line.level, "warn");
        assert_eq!(line.field("mailer").as_deref(), Some(mailer));
        assert_eq!(line.field("import").as_deref(), Some(import));
        assert_eq!(line.field("transport").as_deref(), transport);
        assert_eq!(line.field("module").as_deref(), module);
    }
}

#[tokio::test]
async fn a_transport_that_takes_mails_is_not_said_to_take_none() {
    for app in [
        HeadlessApp::builder().module::<ListedForNewsletter>(),
        HeadlessApp::builder().module::<WrappingAListedOne>(),
        HeadlessApp::builder()
            .provide(sending())
            .module::<WrappingADeclaredOne>(),
    ] {
        served(app)
            .await
            .expect_none(nest_rs_mail::TARGET, UNOPENED);
    }
}

/// Another vendor's.
#[injectable]
struct OtherMailTransport {
    #[inject]
    sent: Arc<Recorder>,
}

#[async_trait]
impl MailTransport for OtherMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        self.sent.take(delivery)?;
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        self.sent.answer()
    }
}

#[module(providers = [OtherMailTransport as dyn MailTransport])]
struct OtherListedModule;

#[module(imports = [MailModule::for_root(in_memory()), ListedModule, OtherListedModule])]
struct TwoListed;

#[module(imports = [MailModule::for_root(in_memory()), OtherMailModule, ListedModule])]
struct ListedAndDeclared;

#[tokio::test]
async fn two_transports_bound_for_one_mailer_fail_the_boot_naming_both() {
    async fn duplicate<M: Module + 'static>() -> String {
        let app = HeadlessApp::builder()
            .provide(Recorder::default())
            .module::<M>();
        let Err(refused) = app.build_headless().await else {
            panic!("two transports, one mailer");
        };
        assert!(refused.is::<DuplicateProviderError>(), "{refused:#}");
        format!("{refused:#}")
    }
    for (said, named) in [
        (duplicate::<TwoListed>().await, "`OtherListedModule`"),
        (duplicate::<ListedAndDeclared>().await, "`OtherMailModule`"),
    ] {
        assert!(said.contains(named), "{named} in {said}");
        assert!(said.contains("`ListedModule`"), "{said}");
    }
}

/// What a mail sent while the app boots became.
struct SentAtBoot(Result<(), MailError>);

/// Sends a mail once the mailer is built, before any provider is.
struct SendingAtBootModule;

impl Module for SendingAtBootModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.import::<MailModule>()
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
            .import::<MailModule>()
            .provide_factory_after::<SentAtBoot, (Mailer,), _, _>(|container| async move {
                let mailer = container.get::<Mailer>().expect("built before");
                Ok(SentAtBoot(mailer.send(welcome()).await.map(drop)))
            })
    }
}

#[module(imports = [SendingAtBootModule, ListedModule, MailModule<Newsletter>])]
struct SendingAtBootOverListed;

#[tokio::test]
async fn a_mail_sent_while_the_app_boots_waits_for_no_listed_transport() {
    let app = HeadlessApp::builder()
        .provide(in_memory())
        .module::<SendingAtBootModule>()
        .build_headless()
        .await
        .expect("boots");
    let sent = app.container().get::<SentAtBoot>().expect("sent");
    assert!(sent.0.is_ok(), "the URL's transport is open: {:?}", sent.0);

    let [own, other] = [(); 2].map(|()| Arc::new(Recorder::default()));
    let app = HeadlessApp::builder()
        .provide(MailConfig {
            fallback: Some("newsletter".into()),
            ..sending()
        })
        .provide_arc(own.clone());
    let app = newsletter(app, other.clone())
        .module::<SendingAtBootOverListed>()
        .build_headless()
        .await
        .expect("boots");
    let sent = app.container().get::<SentAtBoot>().expect("sent");
    let Err(failed @ MailError::Unavailable(_)) = &sent.0 else {
        panic!("the transport is built with the providers: {:?}", sent.0);
    };
    assert!(printed(failed).contains("still booting"), "{failed:?}");

    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer.send(welcome()).await.expect("accepted");
    assert_eq!((own.asked(), other.asked()), (1, 0), "its server rests not");
}

struct Unopened;

/// Fails once the mailer is built.
struct FailingModule;

impl Module for FailingModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder.provide_factory_after::<Unopened, (Mailer,), _, _>(|_| async {
            Err(std::io::Error::other("nothing answers").into())
        })
    }
}

#[tokio::test]
async fn a_boot_refused_once_the_transport_opened_closes_it() {
    let transport = Arc::new(Recorder::default());
    let booted = over(transport.clone(), sending())
        .module::<FailingModule>()
        .build_headless()
        .await;
    assert!(booted.is_err(), "a factory failed");
    assert_eq!(transport.closed(), 1);
}

#[module(imports = [MailModule, AcmeMailModule])]
struct DeclaredAfterThePort;

#[module(imports = [AcmeMailModule, MailModule::for_root(MailConfig::default())])]
struct DeclaredBeforeAnUnreadConfig;

/// Refuses the boot once every module it follows built its providers.
struct RefusingModule;

impl Module for RefusingModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.refuse(std::io::Error::other("nothing answers"))
    }
}

#[module(imports = [MailModule, ListedModule, RefusingModule])]
struct ListedBeforeARefusal;

#[tokio::test]
async fn a_boot_refused_before_a_mailer_has_its_transport_closes_it() {
    // A key with no selector: the mailer's own factory refuses it.
    let unsigned = || MailConfig {
        dkim: MailDkim {
            key: "no key".into(),
            ..MailDkim::default()
        },
        ..sending()
    };
    let app = || {
        let opened = Arc::new(Recorder::default());
        let app = HeadlessApp::builder().provide_arc(opened.clone());
        (app, opened)
    };
    let declared = {
        let (app, opened) = app();
        let app = app.provide(unsigned()).module::<DeclaredAfterThePort>();
        (app, opened, "DKIM_SELECTOR")
    };
    let unread = {
        let (app, opened) = app();
        let app = app.module::<DeclaredBeforeAnUnreadConfig>();
        (app, opened, "FROM")
    };
    let seeded = {
        let opened = Arc::new(Recorder::default());
        (over(opened.clone(), unsigned()), opened, "DKIM_SELECTOR")
    };
    let listed = {
        let (app, opened) = app();
        let app = app.provide(sending()).module::<ListedBeforeARefusal>();
        (app, opened, "nothing answers")
    };
    for (app, opened, why) in [declared, unread, seeded, listed] {
        let Err(refused) = app.build_headless().await else {
            panic!("{why}");
        };
        let refused = format!("{refused:#}");
        assert!(refused.contains(why), "{refused}");
        assert_eq!(opened.closed(), 1, "{refused}");
    }
}

#[tokio::test]
async fn overriding_the_type_a_module_lists_is_refused_with_the_override_to_write() {
    let Err(refused) = HeadlessApp::builder()
        .provide(sending())
        .override_value(AcmeMailTransport {
            sent: Arc::default(),
        })
        .module::<ListedBesideThePort>()
        .build_headless()
        .await
    else {
        panic!("the mailer has no transport");
    };
    let said = format!("{refused:#}");
    for named in [
        "`Mailer` (in module `MailModule`) depends on `dyn MailTransport`",
        "override_dyn::<dyn MailTransport>",
    ] {
        assert!(said.contains(named), "{named} in {said}");
    }

    let Err(refused) = HeadlessApp::builder()
        .override_value(AcmeMailTransport {
            sent: Arc::default(),
        })
        .module::<ListedForNewsletter>()
        .build_headless()
        .await
    else {
        panic!("the newsletter's mailer has no transport");
    };
    let said = format!("{refused:#}");
    for named in [
        "`Mailer<Newsletter>`",
        "`MailModule<Newsletter>`",
        "override_dyn::<dyn MailTransport<Newsletter>>",
    ] {
        assert!(said.contains(named), "{named} in {said}");
    }

    let recorder = Arc::new(Recorder::default());
    let app = HeadlessApp::builder()
        .override_dyn::<dyn MailTransport<Newsletter>>(recorder.clone())
        .module::<ListedForNewsletter>()
        .build_headless()
        .await
        .expect("the override the refusal writes boots");
    let mailer = app
        .container()
        .get::<Mailer<Newsletter>>()
        .expect("provided");
    mailer.send(welcome()).await.expect("accepted");
    assert_eq!(recorder.accepted().len(), 1);
}

#[tokio::test]
async fn an_app_naming_no_server_or_no_sender_is_refused_naming_the_variable() {
    for (config, key) in [
        (sending(), "URL"),
        (
            MailConfig {
                url: "memory:///".into(),
                ..MailConfig::default()
            },
            "FROM",
        ),
    ] {
        let Err(refused) = HeadlessApp::builder()
            .provide(config)
            .module::<MailModule>()
            .build_headless()
            .await
        else {
            panic!("{key} is unset");
        };
        let said = format!("{refused:#}");
        assert!(
            said.contains(&var_name(MailConfig::NAMESPACE, key)),
            "{said}"
        );
        assert!(said.contains("must be set"), "{said}");
    }
    over(Arc::new(Recorder::default()), sending())
        .build_headless()
        .await
        .expect("a seeded transport asks for no server");
}

#[injectable]
struct NewsletterService {
    #[inject]
    #[expect(
        dead_code,
        reason = "declared for the container to resolve, never read"
    )]
    mailer: Arc<Mailer>,
}

#[module(providers = [NewsletterService])]
struct WithoutThePort;

#[tokio::test]
async fn an_app_injecting_the_mailer_alone_is_told_the_import() {
    let Err(refused) = App::builder().module::<WithoutThePort>().build().await else {
        panic!("no module provides the mailer");
    };
    let said = format!("{refused:#}");
    assert!(said.contains("`nest_rs::mail::MailModule`"), "{said}");
}

/// The vendor bound to the named mailer alone.
struct AcmeNewsletterModule;

impl Module for AcmeNewsletterModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder.provide_declared_factory::<Arc<dyn MailTransport<Newsletter>>, _, _>(
            BACKEND_REMEDY,
            |container| async move {
                let sent = container.get::<Recorder>().unwrap_or_default();
                Ok(Arc::new(AcmeMailTransport { sent }) as Arc<dyn MailTransport<Newsletter>>)
            },
        )
    }
}

#[module(imports = [
    MailModule::for_root(in_memory()),
    MailModule::for_root((Newsletter, in_memory())),
    AcmeNewsletterModule,
])]
struct VendorOfOne;

#[tokio::test]
async fn a_vendor_declared_for_one_mailer_replaces_that_one_s_transport_alone() {
    let logs = LogCapture::install();
    let sent = Arc::new(Recorder::default());
    let app = HeadlessApp::builder()
        .provide_arc(sent.clone())
        .module::<VendorOfOne>()
        .build_headless()
        .await
        .expect("boots");
    let mail = || WELCOME.to("ada@acme.test").expect("a mail");
    let default = app.container().get::<Mailer>().expect("provided");
    default.send(mail()).await.expect("accepted");
    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.field("backend").as_deref(), Some("memory"));
    assert_eq!(line.field("instance"), None);
    assert!(sent.accepted().is_empty(), "the default keeps its URL's");

    let named = app
        .container()
        .get::<Mailer<Newsletter>>()
        .expect("provided");
    named.send(mail()).await.expect("accepted");
    assert_eq!(sent.accepted().len(), 1, "the vendor's transport sent it");
    let line = logs.events().pop().expect("its own line");
    assert_eq!(line.field("instance").as_deref(), Some("newsletter"));
}

/// A strategy mailing on a sign-in, so the authentication guard's net reaches
/// the mailer.
#[injectable]
struct MailingStrategy {
    #[inject]
    #[expect(
        dead_code,
        reason = "injected only so the strategy's code reaches the mailer"
    )]
    mailer: Arc<Mailer>,
}

#[derive(Clone)]
struct Anyone;

impl nest_rs_core::AmbientValue for Anyone {}

impl nest_rs_authn::PrincipalIdentity for Anyone {
    fn actor_id(&self) -> Option<String> {
        None
    }
}

#[async_trait]
impl Strategy for MailingStrategy {
    type Principal = Anyone;

    async fn authenticate(&self, _: &mut Request) -> Result<Anyone, AuthError> {
        Err(AuthError::MissingCredentials)
    }
}

#[module(
    imports = [MailModule],
    providers = [MailingStrategy, AuthnGuard<MailingStrategy>],
)]
struct GuardedMailModule;

#[tokio::test]
async fn a_send_waiting_as_long_as_the_guard_around_it_fails_the_boot() {
    let boot = |send_timeout| {
        App::builder()
            .provide(MailConfig {
                send_timeout,
                ..sending()
            })
            .provide_dyn::<dyn MailTransport>(Arc::new(Recorder::default()))
            .module::<GuardedMailModule>()
            .build()
    };
    let Err(refused) = boot(AUTHENTICATE_TIMEOUT).await else {
        panic!("a send waiting as long as the guard must not boot");
    };
    let refused = refused
        .downcast::<BudgetPastNetError>()
        .unwrap_or_else(|other| panic!("not a budget refusal: {other:#}"));
    assert_eq!(refused.resource, "the mail server");
    assert!(
        refused
            .setting
            .contains(&var_name("mail", "SEND_TIMEOUT_SECS")),
        "{refused}"
    );
    if let Err(refused) = boot(MailConfig::default().send_timeout).await {
        panic!("the default sits under every net: {refused:#}");
    }
}

/// With no bus in the app no listener is waited for, and no hook is said to have run.
#[tokio::test]
async fn closing_the_app_closes_every_mailer_s_transport_and_that_alone() {
    let logs = LogCapture::install();
    let transports = [(); 2].map(|()| Arc::new(Recorder::default()));
    let app = over(transports[0].clone(), sending());
    let app = newsletter(app, transports[1].clone())
        .module::<MailModule<Newsletter>>()
        .build_headless()
        .await
        .expect("boots");
    stopped(app).await;
    for transport in transports {
        assert_eq!(transport.closed(), 1);
    }
    let said = logs.events_at(tracing::Level::INFO);
    let ran = |it: &str| {
        said.iter()
            .any(|line| line.field("method").as_deref() == Some(it))
    };
    assert!(!ran("hear_listeners_out"));
}

#[module(imports = [MailModule, MailModule<Newsletter>])]
struct Both;

/// Boot `M` on the process's variables, and answer what it was refused with.
pub(crate) async fn refused_at_boot<M: Module>() -> String {
    let Err(refused) = App::builder().module::<M>().build().await else {
        panic!("the boot is refused");
    };
    format!("{refused:#}")
}

pub(crate) fn block_on<T>(run: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(run)
}

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn each_mailer_reads_its_own_variables_and_is_refused_by_their_names() {
    figment::Jail::expect_with(|jail| {
        jail.clear_env();
        jail.set_env(Environment::var_name(), "test");
        let named = |key| var_name("mail__newsletter", key);
        for (key, value) in [("URL", "memory:///"), ("FROM", "no-reply@acme.test")] {
            jail.set_env(var_name("mail", key), value);
        }
        jail.set_env(named("URL"), "memory:///");
        let refused = block_on(refused_at_boot::<Both>());
        assert!(
            refused.contains(&named("FROM")) && refused.contains("a mail names who sends it"),
            "nothing is inherited: {refused}"
        );

        jail.set_env(named("FROM"), "news@letters.test");
        block_on(async {
            let app = App::builder()
                .module::<Both>()
                .build()
                .await
                .unwrap_or_else(|refused| panic!("{refused:#}"));
            let container = app.container();
            let mail = || WELCOME.to("ada@acme.test").expect("a mail");
            let default = container.get::<Mailer>().expect("provided");
            let sent = default.send(mail()).await.expect("accepted");
            let sent = sent.message_id().to_string();
            assert!(sent.ends_with("@acme.test>"), "{sent}");
            let named = container.get::<Mailer<Newsletter>>().expect("provided");
            let sent = named.send(mail()).await.expect("accepted");
            let sent = sent.message_id().to_string();
            assert!(sent.ends_with("@letters.test>"), "{sent}");
        });

        jail.set_env(named("URL"), "smtps://ada:s3cr3t@mail.test");
        let refused = block_on(refused_at_boot::<Both>());
        for key in ["URL", "USERNAME", "PASSWORD"] {
            assert!(refused.contains(&named(key)), "{refused}");
        }
        assert!(!refused.contains("s3cr3t"), "{refused}");
        Ok(())
    });
}

#[module(imports = [MailModule::for_root(MailConfig { send_timeout: Duration::from_secs(9), ..in_memory() })])]
struct Pinned;

#[module(imports = [MailModule])]
struct Bare;

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_pin_is_the_base_the_process_s_variables_overlay_and_a_bare_import_reads_them() {
    async fn config<M: Module + 'static>() -> (String, String, u64) {
        let app = App::builder()
            .module::<M>()
            .build()
            .await
            .unwrap_or_else(|e| panic!("{e:#}"));
        let config = app.container().get::<MailConfig>().expect("resolved");
        let from = config.from.as_ref().map(|from| from.address().to_owned());
        (
            config.url.clone(),
            from.unwrap_or_default(),
            config.send_timeout.as_secs(),
        )
    }
    figment::Jail::expect_with(|jail| {
        let var = |key| var_name(MailConfig::NAMESPACE, key);
        jail.set_env(Environment::var_name(), "test");
        jail.set_env(var("FROM"), "Ops <ops@acme.test>");
        block_on(async {
            assert_eq!(
                config::<Pinned>().await,
                ("memory:///".into(), "ops@acme.test".into(), 9)
            );
        });
        jail.set_env(var("URL"), "memory:///");
        jail.set_env(var("SEND_TIMEOUT_SECS"), "12");
        block_on(async {
            assert_eq!(
                config::<Bare>().await,
                ("memory:///".into(), "ops@acme.test".into(), 12)
            );
        });
        Ok(())
    });
}
