//! [`SocialModule`] — the module that owns the social provider registry. It
//! provides [`SocialRegistry`]; the boot's wiring step, before the first
//! lifecycle hook, activates every provider whose module the app imports and
//! whose credentials are configured.
//!
//! It takes no configuration: each provider reads its own namespace, and a
//! hermetic test seeds that config on the builder.

use nest_rs_config::ConfigModule;
use nest_rs_core::{Collecting, Container, ContainerBuilder, Module, Registering, Unnamed, module};
use nest_rs_encryption::EncryptionConfig;

use crate::registry::SocialRegistry;

/// Provides the [`SocialRegistry`]. Import it beside each provider's module
/// (`GithubSocialModule`), so every imported, configured provider is validated
/// and activated at boot.
#[module(imports = [SocialWiring], providers = [SocialRegistry])]
pub struct SocialModule;

/// Attaches the provider wiring: `#[module]` takes only imports and providers,
/// so this hand-written module carries the step for [`SocialModule`], and queues
/// the keys a configured provider keeps its flows under.
struct SocialWiring;

impl Module for SocialWiring {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, EncryptionConfig>(builder)
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.provide_wiring("nest_rs::social::providers", install)
    }
}

fn install(container: &Container) -> anyhow::Result<()> {
    match container.get::<SocialRegistry>() {
        Some(providers) => providers.install(container),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::{App, AppBuilder};

    use super::*;
    use crate::providers::github::{GithubSocialConfig, GithubSocialModule};
    use crate::providers::google::GoogleSocialModule;

    #[module(imports = [SocialModule, GithubSocialModule, GoogleSocialModule])]
    struct LoginModule;

    fn configured_github() -> GithubSocialConfig {
        GithubSocialConfig {
            client_id: "seeded-client".into(),
            client_secret: "seeded-secret".into(),
            redirect_url: "https://acme.example.com/auth/github/callback".into(),
            scopes: Vec::new(),
            authorization_parameters: Default::default(),
        }
    }

    /// The registered keys of [`LoginModule`]'s app.
    async fn registered(app: AppBuilder) -> anyhow::Result<Vec<&'static str>> {
        let app = app.module::<LoginModule>().build().await?;
        let registry = app
            .container()
            .get::<SocialRegistry>()
            .expect("SocialModule provides the registry");
        Ok(registry.keys())
    }

    /// Both providers imported: the seeded GitHub activates, the unconfigured
    /// Google stays inert — by the time the boot returns.
    #[tokio::test]
    async fn discovery_configures_each_imported_provider_from_its_own_config() {
        let app = App::builder()
            .provide(configured_github())
            .provide(crate::testing::ring());

        assert_eq!(
            registered(app).await.expect("one configured, one inert"),
            ["github"],
            "the configured provider activates and the unconfigured one stays inert",
        );
    }

    /// The key is asked for by the first provider that signs anyone in: an app
    /// whose providers have no credentials keeps no flow.
    #[tokio::test]
    async fn only_a_configured_provider_needs_the_encryption_key() {
        assert!(
            registered(App::builder())
                .await
                .expect("inert providers boot with no key")
                .is_empty()
        );

        let refused = registered(App::builder().provide(configured_github()))
            .await
            .expect_err("a configured provider keeps each flow encrypted");
        let said = format!("{refused:#}");
        assert!(
            said.contains("social provider `github`")
                && said.contains(&nest_rs_config::var_name("encryption", "KEY")),
            "{said}"
        );
    }
}
