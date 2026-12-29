//! Covers `src/mail_capture.rs`: what a test reads of the mails an app sent
//! and pushed, what each assertion says, and the apps the capture refuses.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use nest_rs_config::{config, var_name};
use nest_rs_core::{
    ContainerBuilder, Instance, Instanced, Module, Registering, Secret, async_trait, injectable,
    instance, module,
};
use nest_rs_database::{
    AtomicBlock, Deferred, Executor, HeldTransaction, Holds, OpenUnit, Outbox, OutboxError,
    OutboxKept, OutboxRecord, Settlement, UnhonouredError, UnitOfWork, UnitSpec,
};
use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey};
use nest_rs_mail::{
    MailConfig, MailDelivery, MailDkim, MailError, MailMessage, MailModule, MailQueue, MailReceipt,
    MailTransport, Mailer, mail,
};
use nest_rs_queue::{
    Capabilities, Capability, Envelope, JobId, JobProducer, Jobs, PushOptions, QueueBackend,
    QueueError, QueueName,
};
use nest_rs_testing::{HeadlessApp, LogCapture, MailCapture, TestApp, TestAppBuilder};
use nest_rs_ws::WsModule;

#[mail(subject = "Your post is published", text = "Hello {author}")]
struct PostPublishedMail<'a> {
    author: &'a str,
}

#[mail(subject = "Welcome", text = "Hello")]
struct WelcomeMail;

const ADA: &str = "ada@acme.test";

fn published() -> MailMessage {
    PostPublishedMail { author: "Ada" }
        .to("Ada <ada@acme.test>")
        .expect("a mail")
}

fn sending() -> MailConfig {
    MailConfig {
        from: "no-reply@acme.test".parse().ok(),
        ..MailConfig::default()
    }
}

#[module(imports = [MailModule])]
struct SendingModule;

#[module]
struct PushingModule;

#[module(imports = [MailModule, WsModule])]
struct GatewayModule;

static FILING: QueueBackend =
    QueueBackend::new("filing", Capabilities::NONE.with(Capability::Cancellation));

/// A queue backend accepting every job.
struct Filing;

#[async_trait]
impl JobProducer for Filing {
    fn backend(&self) -> &'static QueueBackend {
        &FILING
    }

    async fn enqueue(
        &self,
        _queue: &QueueName,
        _envelopes: Vec<Envelope>,
        _options: &PushOptions,
    ) -> Result<(), QueueError> {
        Ok(())
    }

    async fn remove(&self, _queue: &QueueName, _id: &JobId) -> Result<bool, QueueError> {
        Ok(true)
    }
}

fn filing() -> Jobs {
    let ring = EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..EncryptionConfig::default()
    };
    Jobs::new(Arc::new(Filing), Encrypter::new(&ring))
}

/// The data driver of an app whose pushes its units keep.
struct Keeping;

/// One unit: the work it holds until it settles, over an outbox.
#[derive(Clone, Default)]
struct Unit(Arc<Mutex<Vec<Deferred>>>);

impl Unit {
    fn held(&self) -> Vec<Deferred> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl UnitOfWork for Keeping {
    fn open(&self, _spec: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        Ok(Box::new(Unit::default()))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

impl OpenUnit for Unit {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::new(self.clone())
    }

    fn settle(self: Box<Self>, ok: bool) -> Pin<Box<dyn Future<Output = Settlement> + Send>> {
        Box::pin(async move {
            let held = self.held();
            if ok {
                for work in held {
                    work.await;
                }
            }
            Settlement::Settled
        })
    }
}

impl Executor for Unit {
    fn holds(&self) -> Holds<'_> {
        Holds::Transaction(self)
    }
}

impl HeldTransaction for Unit {
    fn after_commit(&self, work: Deferred) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(work);
    }

    fn savepoint(&self) -> Arc<dyn AtomicBlock> {
        unreachable!("no test opens a savepoint on this unit")
    }

    fn outbox(&self) -> Option<&dyn Outbox> {
        Some(self)
    }
}

impl Outbox for Unit {
    fn write(
        &self,
        _records: Vec<OutboxRecord>,
    ) -> Pin<Box<dyn Future<Output = Result<(), OutboxError>> + Send + '_>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

impl OutboxKept for Unit {
    fn remove<'a>(
        &'a self,
        _queue: &'a str,
        _id: uuid::Uuid,
    ) -> Pin<Box<dyn Future<Output = Result<bool, OutboxError>> + Send + 'a>> {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn remove_unique<'a>(
        &'a self,
        _queue: &'a str,
        _key: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<bool, OutboxError>> + Send + 'a>> {
        unreachable!("no test cancels by a key")
    }
}

fn capturing() -> TestAppBuilder {
    HeadlessApp::builder().provide(sending()).mail_capture()
}

async fn sender() -> (HeadlessApp, Arc<Mailer>) {
    let app = capturing()
        .module::<SendingModule>()
        .build_headless()
        .await
        .expect("an app sending mail boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    (app, mailer)
}

async fn pusher() -> (HeadlessApp, Arc<Jobs>) {
    let app = capturing()
        .module::<PushingModule>()
        .provide(filing())
        .provide_dyn::<dyn UnitOfWork>(Arc::new(Keeping))
        .build_headless()
        .await
        .expect("an app pushing mail boots");
    let jobs = app.container().get::<Jobs>().expect("provided");
    (app, jobs)
}

/// What the assertion `failing` panicked with.
fn said(failing: impl FnOnce()) -> String {
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(failing))
        .expect_err("the assertion fails");
    nest_rs_core::panic::panic_message(payload.as_ref())
}

#[tokio::test]
async fn a_mail_sent_is_read_back_by_its_type_and_its_recipient() {
    let (app, mailer) = sender().await;
    mailer.send(published()).await.expect("captured");
    let mail: MailMessage = app.mail().assert_sent::<PostPublishedMail>(ADA);
    assert_eq!(mail.text(), "Hello Ada");
    assert_eq!(app.mail().sent::<PostPublishedMail>().len(), 1);
    assert!(app.mail().sent::<WelcomeMail>().is_empty());
    app.mail().assert_not_sent::<WelcomeMail>(ADA);
    app.mail()
        .assert_not_sent::<PostPublishedMail>("bob@acme.test");
}

#[tokio::test]
async fn each_reader_is_a_recipient_written_to_or_in_copy_blind_or_not() {
    let (app, mailer) = sender().await;
    let mail = published()
        .with_to("eli@acme.test")
        .and_then(|mail| mail.with_cc("bob@acme.test"))
        .and_then(|mail| mail.with_bcc("cat@acme.test"))
        .expect("a mail");
    mailer.send(mail).await.expect("captured");
    for reader in [ADA, "eli@acme.test", "bob@acme.test", "Cat <cat@acme.test>"] {
        let _ = app.mail().assert_sent::<PostPublishedMail>(reader);
    }
}

#[tokio::test]
async fn a_failed_assertion_names_the_mails_by_type_and_no_address_but_its_own() {
    let (app, mailer) = sender().await;
    let nothing = said(|| {
        let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
    });
    assert_eq!(
        nothing,
        "expected exactly one `PostPublishedMail` sent to ada@acme.test, found 0 — nothing was sent"
    );

    let hidden = |mail: MailMessage| mail.with_cc("hidden@acme.test").expect("a mail");
    for _ in 0..2 {
        mailer.send(hidden(published())).await.expect("captured");
    }
    mailer
        .send(hidden(WelcomeMail.to("bob@acme.test").expect("a mail")))
        .await
        .expect("captured");
    let twice = said(|| {
        let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
    });
    assert_eq!(
        twice,
        "expected exactly one `PostPublishedMail` sent to ada@acme.test, found 2 — sent so far: \
         `PostPublishedMail` 2, `WelcomeMail` 1"
    );
    let unexpected = said(|| app.mail().assert_not_sent::<PostPublishedMail>(ADA));
    assert_eq!(
        unexpected,
        "expected no `PostPublishedMail` sent to ada@acme.test, found 2"
    );
    assert_eq!(
        said(|| app.mail().assert_nothing_sent()),
        "expected no mail sent — sent so far: `PostPublishedMail` 2, `WelcomeMail` 1"
    );
}

#[tokio::test]
async fn the_next_mails_fail_in_the_order_asked_and_are_listed_nowhere() {
    let (app, mailer) = sender().await;
    app.mail()
        .fail_next(MailError::permanent(std::io::Error::other("no such box")));
    app.mail()
        .fail_next(MailError::transient(std::io::Error::other("busy")));
    let first = mailer.send(published()).await.expect_err("refused");
    let second = mailer.send(published()).await.expect_err("refused");
    assert_eq!([first.is_permanent(), second.is_permanent()], [true, false]);
    app.mail().assert_not_sent::<PostPublishedMail>(ADA);
    mailer.send(published()).await.expect("the third leaves");
    let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
}

#[tokio::test]
async fn a_mail_pushed_in_a_unit_is_read_back_once_it_committed() {
    let (app, jobs) = pusher().await;
    let rolled_back: Result<(), &str> = app
        .system_unit(|| async {
            jobs.push(MailQueue, published()).await.expect("kept");
            Err("the service refused")
        })
        .await;
    rolled_back.expect_err("rolled back");
    app.mail().assert_not_pushed::<PostPublishedMail>(ADA);
    app.mail().assert_nothing_pushed();

    app.system_unit(|| async {
        jobs.push(MailQueue, published()).await?;
        app.mail().assert_not_pushed::<PostPublishedMail>(ADA);
        Ok::<_, QueueError>(())
    })
    .await
    .expect("committed");
    let mail: MailMessage = app.mail().assert_pushed::<PostPublishedMail>(ADA);
    assert_eq!(mail.text(), "Hello Ada");
    assert_eq!(app.mail().pushed::<PostPublishedMail>().len(), 1);
    app.mail().assert_not_sent::<PostPublishedMail>(ADA);
    app.mail().assert_nothing_sent();

    let to_a_named_one = WelcomeMail.to("bob@acme.test").expect("a mail");
    jobs.push(MailQueue::of(Newsletter), to_a_named_one)
        .await
        .expect("filed");
    let _ = app.mail().assert_pushed::<WelcomeMail>("bob@acme.test");

    let missing = said(|| {
        let _ = app.mail().assert_pushed::<WelcomeMail>(ADA);
    });
    assert_eq!(
        missing,
        "expected exactly one `WelcomeMail` pushed to ada@acme.test, found 0 — pushed so far: \
         `PostPublishedMail` 1, `WelcomeMail` 1"
    );
    let unexpected = said(|| app.mail().assert_not_pushed::<PostPublishedMail>(ADA));
    assert_eq!(
        unexpected,
        "expected no `PostPublishedMail` pushed to ada@acme.test, found 1"
    );
    assert_eq!(
        said(|| app.mail().assert_nothing_pushed()),
        "expected no mail pushed — pushed so far: `PostPublishedMail` 1, `WelcomeMail` 1"
    );
}

#[tokio::test]
async fn a_push_cancelled_since_stays_listed() {
    let (app, jobs) = pusher().await;
    let receipt = jobs.push(MailQueue, published()).await.expect("filed");
    assert!(jobs.cancel(&receipt).await.expect("cancelled"));
    let _ = app.mail().assert_pushed::<PostPublishedMail>(ADA);

    app.system_unit(|| async {
        let mail = WelcomeMail.to(ADA).expect("a mail");
        let receipt = jobs.push(MailQueue, mail).await?;
        assert!(jobs.cancel(&receipt).await?);
        Ok::<_, QueueError>(())
    })
    .await
    .expect("committed");
    let _ = app.mail().assert_pushed::<WelcomeMail>(ADA);
}

#[tokio::test]
async fn a_mail_sent_in_a_unit_leaves_before_it_settles_whatever_becomes_of_it() {
    let app = capturing()
        .module::<SendingModule>()
        .provide_dyn::<dyn UnitOfWork>(Arc::new(Keeping))
        .build_headless()
        .await
        .expect("an app sending mail boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    let rolled_back: Result<(), &str> = app
        .system_unit(|| async {
            mailer.send(published()).await.expect("captured");
            let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
            Err("the service refused")
        })
        .await;
    rolled_back.expect_err("rolled back");
    let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
}

fn refused(booted: anyhow::Result<HeadlessApp>) -> String {
    let Err(error) = booted else {
        panic!("the boot is refused");
    };
    error.to_string()
}

#[tokio::test]
async fn an_app_sending_and_pushing_no_mail_is_refused() {
    let booted = capturing().module::<PushingModule>().build_headless().await;
    assert_eq!(
        refused(booted),
        "mail_capture records the mails an app sends or pushes, and this app provides neither \
         `Mailer` nor `Jobs`: import `MailModule`, `MailQueueModule` or the queue backend its \
         pushes go through"
    );
}

#[tokio::test]
async fn an_app_sharing_its_jobs_with_a_captured_one_is_refused() {
    let jobs = filing();
    let boot = |jobs: Jobs| {
        capturing()
            .module::<PushingModule>()
            .provide(jobs)
            .build_headless()
    };
    let first = boot(jobs.clone()).await.expect("the first one boots");
    assert_eq!(
        refused(boot(jobs).await),
        "this app's `Jobs` is shared with an app whose capture already records its pushes: boot \
         one of the two without `mail_capture`"
    );
    first.close().await;
}

static CLOSED: AtomicUsize = AtomicUsize::new(0);

struct Opened;

/// Opens a resource, which the end of its app closes.
struct OpeningModule;

impl Module for OpeningModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
            .provide(Opened)
            .provide_close::<Opened, _, _>(|_| async {
                CLOSED.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
    }
}

#[tokio::test]
async fn a_refused_app_is_closed_before_its_refusal_returns() {
    refused(capturing().module::<OpeningModule>().build_headless().await);
    assert_eq!(CLOSED.load(Ordering::SeqCst), 1, "neither sends nor pushes");

    let jobs = filing();
    let first = capturing()
        .module::<PushingModule>()
        .provide(jobs.clone())
        .build_headless()
        .await
        .expect("the first one boots");
    let sharing = capturing().module::<OpeningModule>().provide(jobs);
    refused(sharing.build_headless().await);
    assert_eq!(CLOSED.load(Ordering::SeqCst), 2, "its jobs are shared");
    first.close().await;
}

/// How many transports the capture stood in for were closed.
static TRANSPORTS_CLOSED: AtomicUsize = AtomicUsize::new(0);

/// A vendor's transport, bound as its module binds it.
#[derive(Clone)]
struct Vendor;

#[async_trait]
impl MailTransport for Vendor {
    async fn close(&self) -> Result<(), MailError> {
        TRANSPORTS_CLOSED.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn deliver(&self, _: &MailDelivery) -> Result<MailReceipt, MailError> {
        unreachable!("the capture takes its place")
    }

    async fn check(&self) -> Result<(), MailError> {
        unreachable!("the capture takes its place")
    }
}

struct VendorModule;

impl Module for VendorModule {
    fn collect(builder: ContainerBuilder, _: nest_rs_core::Collecting<Self>) -> ContainerBuilder {
        builder.provide_declared_factory::<Arc<dyn MailTransport>, _, _>(
            nest_rs_mail::BACKEND_REMEDY,
            |_| async { Ok(Arc::new(Vendor) as Arc<dyn MailTransport>) },
        )
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}

#[module(imports = [MailModule, VendorModule])]
struct VendorSendingModule;

#[tokio::test]
async fn the_capture_takes_the_place_of_a_vendor_s_transport() {
    let app = capturing()
        .module::<VendorSendingModule>()
        .build_headless()
        .await
        .expect("an app over a vendor's transport boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer.send(published()).await.expect("captured");
    let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
}

#[tokio::test]
async fn the_capture_takes_the_place_of_a_transport_the_test_seeded() {
    let app = capturing()
        .provide_dyn::<dyn MailTransport>(Arc::new(Vendor))
        .module::<SendingModule>()
        .build_headless()
        .await
        .expect("a seeded transport is no second one");
    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer.send(published()).await.expect("captured");
    let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
}

#[instance]
struct Newsletter;

struct NewsletterVendorModule;

impl Module for NewsletterVendorModule {
    fn collect(builder: ContainerBuilder, _: nest_rs_core::Collecting<Self>) -> ContainerBuilder {
        builder.provide_declared_factory::<Arc<dyn MailTransport<Newsletter>>, _, _>(
            nest_rs_mail::BACKEND_REMEDY,
            |_| async { unreachable!("no transport of any mailer is built") },
        )
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}

#[module(imports = [MailModule<Newsletter>, NewsletterVendorModule])]
struct LettersModule;

#[tokio::test]
async fn the_capture_keeps_what_a_named_mailer_sends() {
    let app = HeadlessApp::builder()
        .provide(Instanced::<Newsletter, MailConfig>::from(sending()))
        .mail_capture()
        .module::<LettersModule>()
        .build_headless()
        .await
        .expect("an app opening a named mailer alone boots");
    let mailer = app
        .container()
        .get::<Mailer<Newsletter>>()
        .expect("provided");
    mailer.send(published()).await.expect("captured");
    let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
}

/// What a listed transport signs in with, unset here.
#[config(namespace = "keyed_mail")]
#[derive(Clone, Debug, Default)]
struct KeyedMailConfig {
    #[validate(length(min = 1))]
    key: String,
}

#[injectable]
struct KeyedMailTransport {
    #[inject]
    _config: Arc<KeyedMailConfig>,
}

#[async_trait]
impl<I: Instance> MailTransport<I> for KeyedMailTransport {
    async fn close(&self) -> Result<(), MailError> {
        TRANSPORTS_CLOSED.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn deliver(&self, _: &MailDelivery) -> Result<MailReceipt, MailError> {
        unreachable!("the capture takes its place")
    }

    async fn check(&self) -> Result<(), MailError> {
        unreachable!("the capture takes its place")
    }
}

#[module(
    imports = [MailModule, MailModule<Newsletter>],
    providers = [
        KeyedMailTransport as dyn MailTransport,
        KeyedMailTransport as dyn MailTransport<Newsletter>,
    ],
)]
struct ListedSendingModule;

#[derive(Default)]
struct OwnDouble {
    taken: AtomicUsize,
}

#[async_trait]
impl MailTransport for OwnDouble {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        self.taken.fetch_add(1, Ordering::SeqCst);
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }
}

#[tokio::test]
async fn a_listed_transport_is_never_built_under_the_capture() {
    let listed = || {
        let config = || MailConfig {
            url: "smtps://mail.test".into(),
            username: "ada".into(),
            password: "s3cr3t".into(),
            ..sending()
        };
        HeadlessApp::builder()
            .provide(config())
            .provide(Instanced::<Newsletter, MailConfig>::from(config()))
            .module::<ListedSendingModule>()
    };
    let logs = LogCapture::install();
    let app = listed()
        .mail_capture()
        .build_headless()
        .await
        .expect("nothing the listed transport injects is asked for");
    assert!(app.container().get::<KeyedMailConfig>().is_none());
    assert!(logs.events_at(tracing::Level::WARN).is_empty());
    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer.send(published()).await.expect("captured");
    let named = app
        .container()
        .get::<Mailer<Newsletter>>()
        .expect("provided");
    named.send(published()).await.expect("captured");
    assert_eq!(app.mail().sent::<PostPublishedMail>().len(), 2);

    let Err(refused) = listed().build_headless().await else {
        panic!("without the capture, the transport is built");
    };
    let refused = format!("{refused:#}");
    let key = var_name("keyed_mail", "KEY");
    assert!(refused.contains(&key), "{refused}");

    let logs = LogCapture::install();
    let double = Arc::new(OwnDouble::default());
    let app = listed()
        .mail_capture()
        .override_dyn::<dyn MailTransport>(double.clone())
        .build_headless()
        .await
        .expect("the test's own double stays");
    assert!(logs.events_at(tracing::Level::WARN).is_empty());
    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer.send(published()).await.expect("taken");
    assert_eq!(double.taken.load(Ordering::SeqCst), 1);
    app.mail().assert_nothing_sent();
}

/// Reads the bounces of the vendor its transport sends by.
#[injectable]
struct BouncesService {
    #[inject]
    _transport: Arc<KeyedMailTransport>,
}

#[module(
    imports = [MailModule],
    providers = [KeyedMailTransport as dyn MailTransport, BouncesService],
)]
struct BouncingModule;

#[tokio::test]
async fn a_listed_transport_injected_by_its_own_type_is_built_beside_the_capture() {
    let app = capturing()
        .provide(KeyedMailConfig { key: "k3y".into() })
        .module::<BouncingModule>()
        .build_headless()
        .await
        .expect("the service has its transport");
    assert!(app.container().get::<KeyedMailTransport>().is_some());
    let mailer = app.container().get::<Mailer>().expect("provided");
    mailer.send(published()).await.expect("captured");
    let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);

    let unset = capturing().module::<BouncingModule>();
    let Err(refused) = unset.build_headless().await else {
        panic!("the transport is built, and its key is unset");
    };
    let (refused, key) = (format!("{refused:#}"), var_name("keyed_mail", "KEY"));
    assert!(refused.contains(&key), "{refused}");
}

struct OpenedVendorModule;

impl Module for OpenedVendorModule {
    fn collect(builder: ContainerBuilder, _: nest_rs_core::Collecting<Self>) -> ContainerBuilder {
        builder.provide_factory_dyn::<Vendor, dyn MailTransport, _, _>(
            |_| async { Ok(Vendor) },
            |vendor| Arc::new(vendor),
        )
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}

#[module(imports = [MailModule, OpenedVendorModule])]
struct OpenedVendorSendingModule;

#[tokio::test]
async fn a_transport_built_all_the_same_is_closed_with_the_app_the_capture_records() {
    for (built, app) in [
        (
            "listed, and injected by its own type",
            capturing()
                .provide(KeyedMailConfig { key: "k3y".into() })
                .module::<BouncingModule>(),
        ),
        (
            "seeded",
            capturing()
                .provide_dyn::<dyn MailTransport>(Arc::new(Vendor))
                .module::<SendingModule>(),
        ),
        (
            "opened by a module, beside its own type",
            capturing().module::<OpenedVendorSendingModule>(),
        ),
    ] {
        let app = app.build_headless().await.expect("boots");
        assert_eq!(TRANSPORTS_CLOSED.load(Ordering::SeqCst), 0, "{built}");
        app.close().await;
        assert_eq!(TRANSPORTS_CLOSED.swap(0, Ordering::SeqCst), 1, "{built}");
    }
}

#[tokio::test]
async fn the_capture_holds_a_sender_to_the_signed_domain_where_the_server_it_stands_for_signs() {
    let signing = || {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).expect("a key");
        let config = MailConfig {
            dkim: MailDkim {
                selector: "s2026".into(),
                key: Secret::new(key.serialize_pem()),
                ..MailDkim::default()
            },
            ..sending()
        };
        HeadlessApp::builder()
            .provide(config)
            .provide(Instanced::<Newsletter, MailConfig>::from(sending()))
            .mail_capture()
    };
    let outside = || {
        let mail = published().with_from("news@letters.test");
        mail.expect("an address")
    };

    let by_its_url = signing().module::<SendingModule>();
    let app = by_its_url.build_headless().await.expect("boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    let refused = mailer.send(outside()).await.expect_err("held");
    assert!(refused.is_permanent(), "{refused:?}");
    app.mail().assert_nothing_sent();

    for (its_own, app) in [
        ("listed", signing().module::<ListedSendingModule>()),
        ("declared", signing().module::<VendorSendingModule>()),
        ("opened", signing().module::<OpenedVendorSendingModule>()),
        (
            "seeded",
            signing()
                .provide_dyn::<dyn MailTransport>(Arc::new(Vendor))
                .module::<SendingModule>(),
        ),
    ] {
        let app = app.build_headless().await.expect(its_own);
        let mailer = app.container().get::<Mailer>().expect("provided");
        mailer.send(outside()).await.expect(its_own);
        let _ = app.mail().assert_sent::<PostPublishedMail>(ADA);
    }
}

#[tokio::test]
async fn every_app_the_harness_boots_reads_its_capture() {
    let http = TestApp::builder()
        .provide(sending())
        .mail_capture()
        .module::<SendingModule>()
        .build()
        .await
        .expect("the HTTP app boots");
    let _: &MailCapture = http.mail();
    http.close().await;

    let ws = TestApp::builder()
        .provide(sending())
        .mail_capture()
        .module::<GatewayModule>()
        .build_ws()
        .await
        .expect("the gateway app serves");
    let _: &MailCapture = ws.mail();
    ws.close().await;
}

#[tokio::test]
#[should_panic(
    expected = "the app was booted with no mail capture: add `.mail_capture()` to its \
                           builder"
)]
async fn an_app_booted_without_a_capture_says_how_to_have_one() {
    let app = HeadlessApp::builder()
        .provide(sending())
        .module::<PushingModule>()
        .build_headless()
        .await
        .expect("boots");
    app.mail();
}
