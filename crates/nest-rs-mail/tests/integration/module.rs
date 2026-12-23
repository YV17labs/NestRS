use std::sync::Arc;
use std::time::Duration;

use nest_rs_authn::{AUTHENTICATE_TIMEOUT, AuthError, AuthnGuard, Strategy};
use nest_rs_config::{Environment, Namespaced as _, var_name};
use nest_rs_core::{
    App, BudgetPastNetError, Collecting, ContainerBuilder, ContestedDeclarationError, Instanced,
    Module, Registering, async_trait, injectable, module,
};
use nest_rs_http::Request;
use nest_rs_mail::{
    BACKEND_REMEDY, MailConfig, MailDelivery, MailError, MailModule, MailTransport, Mailer,
};
use nest_rs_testing::{HeadlessApp, LogCapture};

use crate::{Newsletter, Recorder, WELCOME, newsletter, over, sending, stopped};

/// A vendor's transport: the two methods a transport writes, over whatever the
/// vendor's own client is.
struct AcmeMailTransport {
    sent: Arc<Recorder>,
}

#[async_trait]
impl MailTransport for AcmeMailTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<(), MailError> {
        let message = delivery.message();
        if message.subject().is_empty() {
            return Err(MailError::permanent("a mail has a subject here"));
        }
        self.sent.deliver(delivery).await
    }

    async fn check(&self) -> Result<(), MailError> {
        self.sent.check().await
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
        builder.provide_declared_factory::<Instanced<Newsletter, Arc<dyn MailTransport>>, _, _>(
            BACKEND_REMEDY,
            |container| async move {
                let sent = container.get::<Recorder>().unwrap_or_default();
                let transport: Arc<dyn MailTransport> = Arc::new(AcmeMailTransport { sent });
                Ok(transport.into())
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
        assert!(*transport.closed.lock().expect("lock"));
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
            assert!(sent.to_string().ends_with("@acme.test>"), "{sent}");
            let named = container.get::<Mailer<Newsletter>>().expect("provided");
            let sent = named.send(mail()).await.expect("accepted");
            assert!(sent.to_string().ends_with("@letters.test>"), "{sent}");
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
