//! [`MailModule`] — the port's own seam: a mailer's config, its [`Mailer`], and
//! the transport its URL names as the default `dyn MailTransport`, which a vendor
//! binding the app imports supersedes.

use std::any::TypeId;
use std::borrow::{Borrow, Cow};
use std::marker::PhantomData;
use std::sync::Arc;

use nest_rs_config::{ConfigError, ConfigModule, ConfigSetup, ForInstance};
use nest_rs_core::__private::{instance_phrase, typed_import};
use nest_rs_core::{
    Budget, CarriesRemedy, Collecting, ContainerBuilder, DependencyRemedy, Instance,
    MissingDependencyError, Module, Registering, Unnamed,
};

use crate::backend::Backend;
use crate::carrier::MailCarrier;
use crate::instance::MailInstance;
use crate::mailer::{self, OpenedMailer};
use crate::signer::MailSigner;
use crate::transport::SeatedTransport;
use crate::transports::{FileTransport, MemoryTransport, SmtpTransport};
use crate::{MailConfig, MailTransport, Mailer, TARGET};

impl<I: Instance> CarriesRemedy for Mailer<I> {
    fn remedy() -> Cow<'static, str> {
        format!(
            "Import `{}`, which provides the mailer of {}, over the transport it is bound to.",
            typed_import::<I>("nest_rs::mail::MailModule"),
            instance_phrase::<I>(),
        )
        .into()
    }
}

nest_rs_core::inventory::submit! {
    DependencyRemedy::new(
        TypeId::of::<Arc<dyn MailTransport>>,
        "Import `nest_rs::mail::MailModule`, which binds the transport its URL names, one a \
         vendor binding supersedes.",
    )
}

/// The mail port: a mailer's config, the injectable [`Mailer`], and the transport
/// its URL names. Imported bare it reads `<PREFIX>_MAIL__*`; a vendor binding
/// beside it takes the transport's place. The boot dials no mail server.
///
/// `MailModule<Newsletter>` opens another mailer, for a marker declared
/// `#[instance] pub struct Newsletter;`: it reads `<PREFIX>_MAIL__NEWSLETTER__*`
/// and inherits nothing from the default one.
///
/// ```
/// use std::sync::Arc;
/// use nest_rs_core::{injectable, instance, module};
/// use nest_rs_mail::{MailModule, Mailer};
///
/// #[instance]
/// pub struct Newsletter;
///
/// #[injectable]
/// pub struct LettersService {
///     #[inject]
///     mailer: Arc<Mailer<Newsletter>>,
/// }
///
/// #[module(imports = [MailModule, MailModule<Newsletter>], providers = [LettersService])]
/// pub struct LettersModule;
/// ```
pub struct MailModule<I = Unnamed>(PhantomData<fn() -> I>);

impl MailModule {
    /// Pin `config` as the base the process's `<PREFIX>_MAIL__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); a named mailer takes
    /// `(Newsletter, config)` and reads its own.
    pub fn for_root<I: Instance>(config: impl Into<ForInstance<I, MailConfig>>) -> MailSetup<I> {
        ConfigModule::setup(config)
    }
}

/// The configured import [`MailModule::for_root`] returns.
pub type MailSetup<I = Unnamed> = ConfigSetup<MailModule<I>, MailConfig, I>;

impl<I: Instance> Module for MailModule<I> {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        let instance = MailInstance::of::<I>();
        seated::<I>(ConfigModule::provide_feature::<I, MailConfig>(builder))
            // An *ordinary* factory, so a vendor binding's declared one supersedes
            // it wherever the two fall in `imports`.
            .provide_factory_after::<I::Of<Arc<dyn MailTransport>>, (I::Of<MailConfig>,), _, _>(
                |container| async move {
                    let held = ConfigModule::resolved_for::<I, MailConfig>(&container)?;
                    let config: &MailConfig = (*held).borrow();
                    let instance = MailInstance::of::<I>();
                    let transport: Arc<dyn MailTransport> =
                        match config.backend(&instance.reader())? {
                            Backend::Memory => Arc::new(MemoryTransport),
                            Backend::File(folder) => {
                                tracing::info!(
                                    target: TARGET,
                                    instance = instance.name(),
                                    list = %folder.list().display(),
                                    "every mail is kept in a folder, and none is sent",
                                );
                                let opened = FileTransport::open(folder).await;
                                Arc::new(opened.map_err(|error| {
                                    ConfigError::parse(
                                        instance.reader().var_name(MailConfig::URL.key()),
                                        format!("names a folder no mail can be kept in, {error}"),
                                    )
                                })?)
                            }
                            Backend::Smtp(server) => {
                                Arc::new(SmtpTransport::new(server, config, instance)?)
                            }
                        };
                    Ok(transport.into())
                },
            )
            .provide_factory_after::<
                Mailer<I>,
                (I::Of<Arc<dyn MailTransport>>, I::Of<MailConfig>),
                _,
                _,
            >(|container| async move {
                let held = ConfigModule::resolved_for::<I, MailConfig>(&container)?;
                let config: &MailConfig = (*held).borrow();
                let bound = container
                    .get::<I::Of<Arc<dyn MailTransport>>>()
                    .ok_or(MissingDependencyError::new(
                        "MailModule",
                        "Mailer",
                        "dyn MailTransport",
                    ))?;
                let transport: &Arc<dyn MailTransport> = (*bound).borrow();
                let instance = MailInstance::of::<I>();
                let send_timeout =
                    MailConfig::SEND_TIMEOUT.check(instance.namespace(), config.send_timeout)?;
                let env = instance.reader();
                let from = config.sender(&env)?.clone();
                let signer = MailSigner::of(&config.dkim, &from, &env)?.map(Arc::new);
                if let Some(signer) = &signer {
                    signer.announce(&instance);
                }
                let redirect = config.redirect_to.resolved(&instance)?;
                let fallback = config.fallback.clone();
                Ok(Mailer::new(
                    MailCarrier::new(instance, Arc::clone(transport), fallback),
                    config,
                    from,
                    redirect,
                    signer,
                    send_timeout,
                ))
            })
            .provide_meta(Budget::of::<Mailer<I>>(
                "the mail server",
                MailConfig::SEND_TIMEOUT.var_or_field(instance.namespace()),
                |mailer| Some(mailer.send_timeout()),
            ))
            .provide_close::<Mailer<I>, _, _>(|mailer| async move { Ok(mailer.close().await?) })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
            .provide_meta(OpenedMailer::of::<I>())
            .provide_wiring("nest_rs::mail::mailers", mailer::wire::<I>)
    }
}

/// `builder` with a test's capture in the place of `I`'s transport, where the
/// suite booting the app seated one: a value provided here supersedes the default
/// factory and a vendor's declared one alike.
fn seated<I: Instance>(builder: ContainerBuilder) -> ContainerBuilder {
    // Asked first: a snapshot copies everything registered so far.
    if !builder.contains(TypeId::of::<SeatedTransport>()) {
        return builder;
    }
    match builder.snapshot().get::<SeatedTransport>() {
        Some(seated) => {
            builder.provide::<I::Of<Arc<dyn MailTransport>>>(Arc::clone(&seated.0).into())
        }
        None => builder,
    }
}
