//! Activation seam for the app's languages: a crate's `locales/` brings [`I18nModule`].

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::__private::RuntimeModule;
use nest_rs_core::{Collecting, ContainerBuilder, Module, Registering, Unnamed};

use crate::config::I18nConfig;
use crate::languages;

/// The languages the app speaks. A crate whose `locales/` holds a file brings it through
/// its modules; the app imports [`I18nModule::for_root`] only to pin its config.
pub struct I18nModule;

/// What a module of a crate holding sentences runs on.
pub const RUNTIME: &[RuntimeModule] = &[RuntimeModule::of::<I18nModule>()];

impl I18nModule {
    /// Pin `config`.
    pub fn for_root(config: I18nConfig) -> I18nSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`I18nModule::for_root`] returns.
pub type I18nSetup = ConfigSetup<I18nModule, I18nConfig>;

impl Module for I18nModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, I18nConfig>(builder)
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        // An interceptor costs a request more than reading one language could.
        #[cfg(feature = "http")]
        let builder = if languages::links_several() {
            use nest_rs_core::__private::register_interceptor;
            use nest_rs_http::HttpView;

            use crate::http::I18nHttpInterceptor;

            register_interceptor::<HttpView, I18nHttpInterceptor>(
                builder.provide(I18nHttpInterceptor),
            )
        } else {
            builder
        };
        builder.provide_wiring("nest_rs::i18n::languages", languages::wire)
    }
}
