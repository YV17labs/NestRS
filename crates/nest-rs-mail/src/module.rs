//! [`MailModule`] — the port's own seam: a mailer's config, its [`Mailer`], and
//! the transport its URL names as the default `dyn MailTransport`, which the app's
//! own, listed or declared, supersedes.

use std::any::TypeId;
use std::borrow::{Borrow, Cow};
use std::marker::PhantomData;
use std::sync::Arc;

use nest_rs_config::{ConfigError, ConfigModule, ConfigSetup, ForInstance};
use nest_rs_core::__private::{
    close_bound, instance_phrase, overrides_any, reads_through, stand_in, typed_import, yielding,
};
use nest_rs_core::{
    Budget, CarriesRemedy, Collecting, ContainerBuilder, DependencyRemedy, Instance, Module,
    Registering, Unnamed,
};

use crate::backend::Backend;
use crate::carrier::MailCarrier;
use crate::instance::MailInstance;
use crate::mailer::{self, OpenedMailer};
use crate::signer::MailSigner;
use crate::transport::{OwnTransport, SeatedTransport};
use crate::transports::{FileTransport, MemoryTransport, SmtpTransport};
use crate::{MailConfig, MailTokenSource, MailTransport, Mailer, TARGET};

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
        "Import `nest_rs::mail::MailModule`, which binds the transport its URL names, one the \
         app's own supersedes.",
    )
}

/// The mail port: a mailer's config, the injectable [`Mailer`], and the transport
/// its URL names. Imported bare it reads `<PREFIX>_MAIL__*`; a [`MailTransport`] of the
/// app's own, listed or declared, takes that transport's place. The boot dials no mail
/// server.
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

/// What the transport the URL names reads: its settings, and the token source the wiring
/// hands it, so neither closes before it and one reaching the mailer is refused.
type DefaultReads<I> = (Arc<dyn MailTokenSource<I>>, <I as Instance>::Of<MailConfig>);

impl<I: Instance> Module for MailModule<I> {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        let instance = MailInstance::of::<I>();
        let builder = seated::<I>(ConfigModule::provide_feature::<I, MailConfig>(builder));
        // A test's double, or its capture, is in place before any module collects.
        let doubled = overrides_any(&builder, &[TypeId::of::<Arc<dyn MailTransport<I>>>()]);
        // The transport's own close, not its mailer's: a boot may fail between the two.
        let builder = close_bound::<dyn MailTransport<I>, _, _>(builder, |bound| async move {
            Ok(bound.close().await?)
        });
        // An *ordinary* factory, so a declared one supersedes it wherever the two fall in
        // `imports`; it yields, so one the app lists does too.
        yielding::<Arc<dyn MailTransport<I>>>(
            builder.provide_factory_after::<Arc<dyn MailTransport<I>>, DefaultReads<I>, _, _>(
                |container| async move {
                    let held = ConfigModule::resolved_for::<I, MailConfig>(&container)?;
                    let config: &MailConfig = (*held).borrow();
                    let instance = MailInstance::of::<I>();
                    let transport: Arc<dyn MailTransport<I>> =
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
                    Ok(transport)
                },
            ),
        )
        .provide_factory_after::<Mailer<I>, (Arc<dyn MailTransport<I>>, I::Of<MailConfig>), _, _>(
            move |container| async move {
                let held = ConfigModule::resolved_for::<I, MailConfig>(&container)?;
                let config: &MailConfig = (*held).borrow();
                let instance = MailInstance::of::<I>();
                let send_timeout =
                    MailConfig::SEND_TIMEOUT.check(instance.namespace(), config.send_timeout)?;
                let env = instance.reader();
                let from = config.sender(&env)?.clone();
                let signer = MailSigner::of(&config.dkim, &from, &env)?.map(Arc::new);
                let redirect = config.redirect_to.resolved(&instance)?;
                let carrier = MailCarrier::new(instance, config.fallback.clone(), doubled);
                // One the app lists is built with its providers: the wiring binds it.
                if let Some(transport) = container.get_dyn::<dyn MailTransport<I>>() {
                    carrier.leaves_by(transport);
                }
                Ok(Mailer::new(
                    carrier,
                    config,
                    from,
                    redirect,
                    signer,
                    send_timeout,
                ))
            },
        )
        .provide_meta(Budget::of::<Mailer<I>>(
            "the mail server",
            MailConfig::SEND_TIMEOUT.var_or_field(instance.namespace()),
            |mailer| Some(mailer.send_timeout()),
        ))
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        let own = TypeId::of::<Arc<dyn MailTransport<I>>>();
        let reads_config = reads_through(&builder, own, TypeId::of::<I::Of<MailConfig>>());
        let wire = if reads_config {
            mailer::wire::<I>
        } else {
            mailer::wire_and_report::<I>
        };
        builder
            .provide_meta(OpenedMailer::of::<I>())
            .provide_wiring("nest_rs::mail::mailers", wire)
    }
}

/// `builder` with a test's capture in the place of `I`'s transport, where the
/// suite booting the app seated one: it stands for the default factory, a declared one
/// and a listed one alike.
fn seated<I: Instance>(builder: ContainerBuilder) -> ContainerBuilder {
    // Asked first: a snapshot copies everything registered so far.
    if !builder.contains(TypeId::of::<SeatedTransport>()) {
        return builder;
    }
    match builder.snapshot().get::<SeatedTransport>() {
        Some(seated) => {
            stand_in::<dyn MailTransport<I>>(builder, Arc::new(OwnTransport(Arc::clone(&seated.0))))
        }
        None => builder,
    }
}
