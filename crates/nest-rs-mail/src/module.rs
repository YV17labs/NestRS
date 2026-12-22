//! [`MailModule`] — the port's own seam: its config (`<PREFIX>_MAIL__*`), the
//! [`Mailer`], and the transport the URL names as the default
//! `dyn MailTransport`, which a vendor binding the app imports supersedes.

use std::any::TypeId;
use std::sync::Arc;

use nest_rs_config::{ConfigModule, ConfigSetup, Namespaced as _};
use nest_rs_core::{
    Budget, Collecting, ContainerBuilder, DependencyRemedy, MissingDependencyError, Module,
    Registering, Unnamed,
};

use crate::backend::Backend;
use crate::transports::{MemoryTransport, SmtpTransport};
use crate::{MailConfig, MailTransport, Mailer};

nest_rs_core::inventory::submit! {
    DependencyRemedy::new(
        TypeId::of::<Mailer>,
        "Import `nest_rs::mail::MailModule`, which provides it over the transport the app is \
         bound to.",
    )
}

nest_rs_core::inventory::submit! {
    DependencyRemedy::new(
        TypeId::of::<Arc<dyn MailTransport>>,
        "Import `nest_rs::mail::MailModule`, which binds the transport its URL names, one a \
         vendor binding supersedes.",
    )
}

/// The mail port: its config, the injectable [`Mailer`], and the transport the
/// URL names. Imported bare it reads `<PREFIX>_MAIL__*`; a vendor binding beside
/// it takes the transport's place. The boot dials no mail server.
pub struct MailModule;

impl MailModule {
    /// Pin `config` as the base the process's `<PREFIX>_MAIL__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_MAIL__*` over [`MailConfig`]'s defaults.
    pub fn for_root(config: MailConfig) -> MailSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`MailModule::for_root`] returns.
pub type MailSetup = ConfigSetup<MailModule, MailConfig>;

impl Module for MailModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, MailConfig>(builder)
            // An *ordinary* factory, so a vendor binding's declared one supersedes
            // it wherever the two fall in `imports`.
            .provide_factory_after::<Arc<dyn MailTransport>, (MailConfig,), _, _>(
                |container| async move {
                    let config = ConfigModule::resolved::<MailConfig>(&container)?;
                    Ok(match config.backend()? {
                        Backend::Memory => Arc::new(MemoryTransport) as Arc<dyn MailTransport>,
                        Backend::Smtp(server) => Arc::new(SmtpTransport::new(server, &config)?),
                    })
                },
            )
            .provide_factory_after::<Mailer, (Arc<dyn MailTransport>, MailConfig), _, _>(
                |container| async move {
                    let config = ConfigModule::resolved::<MailConfig>(&container)?;
                    let transport = container.get_dyn::<dyn MailTransport>().ok_or(
                        MissingDependencyError::new("MailModule", "Mailer", "dyn MailTransport"),
                    )?;
                    let send_timeout = MailConfig::SEND_TIMEOUT
                        .check(MailConfig::NAMESPACE, config.send_timeout)?;
                    Ok(Mailer::new(
                        transport,
                        config.sender()?.clone(),
                        send_timeout,
                    ))
                },
            )
            .provide_meta(Budget::of::<Mailer>(
                "the mail server",
                MailConfig::SEND_TIMEOUT.var_or_field(MailConfig::NAMESPACE),
                |mailer| Some(mailer.send_timeout()),
            ))
            .provide_close::<Mailer, _, _>(|mailer| async move { Ok(mailer.close().await?) })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}
