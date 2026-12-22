//! [`OAuthServerConfig`] — the clients registered at this authorization server
//! (RFC 6749 §2), under `<PREFIX>_OAUTH__SERVER__*`.

use std::collections::HashSet;

use nest_rs_config::__private::{RetiredKey, RetiredKeys, value_carries_userinfo};
use nest_rs_config::{Config, ConfigService, Field, config};
use nest_rs_guards::__private::is_scope_token;
use serde::de::DeserializeOwned;
use validator::{Validate, ValidationError, ValidationErrors, ValidationErrorsKind};

use crate::registry::RegisteredClient;

// A family puts its name first in its namespace: 6.x's app read `oauth`.
nest_rs_core::inventory::submit! {
    RetiredKeys::under("oauth", &[RetiredKey::moved("CLIENTS", "oauth__server")])
}

/// The clients this authorization server registers (RFC 6749 §2), generic over
/// the payload `P` each carries onto its principal — the product's own data,
/// which the framework never reads.
///
/// `<PREFIX>_OAUTH__SERVER__CLIENTS` holds them as a JSON array of
/// [`RegisteredClient`]s (or `_FILE`, a path to one); a value that does not
/// parse fails the boot naming the variable, never quoting it. The boot also
/// refuses a registry that could serve no token — no client, a client
/// registered for no resource (RFC 8707: a token names its audience) — and one
/// that could serve the wrong one: a client id registered twice, a client with
/// no id, a client whose secret is empty, which an empty `Basic` password would
/// match, a scope outside RFC 6749 §3.3's grammar, which a token would grant
/// whole and a request could never name, or a client registered for a resource
/// carrying userinfo, which each token minted for it would name. Each refusal names
/// the client by its id, never its secret, the scope or the resource.
///
/// ```
/// use nest_rs_oauth_server::{OAuthServerConfig, RegisteredClient};
///
/// let config = OAuthServerConfig {
///     clients: vec![RegisteredClient::new(
///         "billing",
///         "s3cret",
///         ["invoices:read"],
///         ["https://invoices.example.com"],
///         (),
///     )],
/// };
/// # use validator::Validate as _;
/// # config.validate().expect("a registry that serves");
/// ```
#[config(namespace = "oauth__server", validate = "manual", from_env = "manual")]
#[derive(Clone, Debug)]
pub struct OAuthServerConfig<P> {
    /// The registered clients, each with its scope, its resources and its
    /// payload.
    pub clients: Vec<RegisteredClient<P>>,
}

impl<P> Default for OAuthServerConfig<P> {
    fn default() -> Self {
        Self {
            clients: Vec::new(),
        }
    }
}

impl<P> OAuthServerConfig<P> {
    /// [`clients`](Self::clients)' key and path, bound as `#[config]` binds a
    /// field: the overlay is written by hand.
    pub const CLIENTS: Field = Field::new("CLIENTS", "OAuthServerConfig::clients");
}

impl<P: DeserializeOwned + Clone + Send + Sync + 'static> Config for OAuthServerConfig<P> {
    fn from_env(env: &ConfigService, base: Self) -> nest_rs_config::Result<Self> {
        Ok(Self {
            clients: env.json(Self::CLIENTS.key())?.unwrap_or(base.clients),
        })
    }
}

impl<P> Validate for OAuthServerConfig<P> {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut errors = ValidationErrors::new();
        if self.clients.is_empty() {
            errors.add("clients", ValidationError::new("at_least_one_client"));
        }
        let mut seen = HashSet::new();
        for client in &self.clients {
            let mut refuse = |field: &str, code: &'static str| {
                errors.errors_mut().insert(
                    format!("clients[{}].{field}", client.client_id).into(),
                    ValidationErrorsKind::Field(vec![ValidationError::new(code)]),
                );
            };
            if client.client_id.is_empty() {
                refuse("client_id", "required");
            } else if !seen.insert(client.client_id.as_str()) {
                refuse("client_id", "duplicate");
            }
            if client.client_secret.expose_secret().is_empty() {
                refuse("client_secret", "required");
            }
            if client.resources.is_empty() {
                refuse("resources", "at_least_one_resource");
            } else if client
                .resources
                .iter()
                .any(|resource| value_carries_userinfo(resource))
            {
                refuse("resources", "carries_userinfo");
            }
            if !client.scopes.iter().all(|scope| is_scope_token(scope)) {
                refuse("scopes", "not_a_scope_token");
            }
        }
        errors.is_empty().ok_or(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESOURCE: &str = "https://api.example.com";

    fn client(id: &str, secret: &str, resources: &[&str]) -> RegisteredClient<u32> {
        RegisteredClient::new(id, secret, ["posts:read"], resources.iter().copied(), 7)
    }

    fn refused(config: &OAuthServerConfig<u32>) -> Vec<String> {
        let mut keys: Vec<String> = config
            .validate()
            .expect_err("refused")
            .errors()
            .keys()
            .map(ToString::to_string)
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn a_registry_of_distinct_clients_each_with_a_secret_and_a_resource_passes() {
        let config = OAuthServerConfig {
            clients: vec![
                client("ci", "s3cret", &[RESOURCE]),
                client("ci-prod", "s3cret", &[RESOURCE]),
            ],
        };
        config.validate().expect("valid");
    }

    #[test]
    fn an_empty_registry_is_refused() {
        assert_eq!(refused(&OAuthServerConfig::default()), ["clients"]);
    }

    #[test]
    fn each_client_that_could_serve_no_token_or_the_wrong_one_is_refused_by_its_id() {
        let config = OAuthServerConfig {
            clients: vec![
                client("ci", "s3cret-never-shown", &[RESOURCE]),
                client("ci", "other-secret-never-shown", &[RESOURCE]),
                client("nowhere", "s3cret-never-shown", &[]),
                client("open", "", &[RESOURCE]),
                client("", "s3cret-never-shown", &[RESOURCE]),
            ],
        };

        assert_eq!(
            refused(&config),
            [
                "clients[].client_id",
                "clients[ci].client_id",
                "clients[nowhere].resources",
                "clients[open].client_secret",
            ]
        );
        let rendered = nest_rs_config::ConfigError::validation(
            <OAuthServerConfig<u32> as nest_rs_config::Namespaced>::NAMESPACE,
            config.validate().expect_err("refused"),
        )
        .to_string();
        assert!(!rendered.contains("never-shown"), "{rendered}");
    }

    /// RFC 6749 §3.3: `"a b"` is two scopes on the wire, granted whole when
    /// none is asked and refused when asked by name, so it never boots.
    #[test]
    fn a_client_scope_outside_the_token_grammar_is_refused() {
        let scoped =
            |id: &str, scope: &str| RegisteredClient::new(id, "s3cret", [scope], [RESOURCE], 7);
        let config = OAuthServerConfig {
            clients: vec![
                scoped("spaced", "never-shown two"),
                scoped("empty", ""),
                scoped("quoted", "never\"shown"),
                scoped("fine", "posts:read"),
            ],
        };

        assert_eq!(
            refused(&config),
            [
                "clients[empty].scopes",
                "clients[quoted].scopes",
                "clients[spaced].scopes",
            ]
        );
        let rendered = nest_rs_config::ConfigError::validation(
            <OAuthServerConfig<u32> as nest_rs_config::Namespaced>::NAMESPACE,
            config.validate().expect_err("refused"),
        )
        .to_string();
        assert!(!rendered.contains("never"), "{rendered}");
    }

    /// A token minted for a client names its resource, so a credential there reaches
    /// whoever holds one, whichever of the client's resources carries it.
    #[test]
    fn a_client_registered_for_a_resource_carrying_a_credential_is_refused_by_its_id() {
        let config = OAuthServerConfig {
            clients: vec![
                client(
                    "keyed",
                    "s3cret",
                    &[RESOURCE, "https://user:never-shown@api.example.com"],
                ),
                client("named", "s3cret", &["https://never-shown@api.example.com"]),
                client(
                    "unread",
                    "s3cret",
                    &["https://user:never/shown@api.example.com"],
                ),
                client(
                    "fine",
                    "s3cret",
                    &[RESOURCE, "urn:acme:api", "https://hub.example:8443/@acme"],
                ),
            ],
        };

        assert_eq!(
            refused(&config),
            [
                "clients[keyed].resources",
                "clients[named].resources",
                "clients[unread].resources",
            ]
        );
        let rendered = nest_rs_config::ConfigError::validation(
            <OAuthServerConfig<u32> as nest_rs_config::Namespaced>::NAMESPACE,
            config.validate().expect_err("refused"),
        )
        .to_string();
        assert!(rendered.contains("carries_userinfo"), "{rendered}");
        assert!(!rendered.contains("shown"), "{rendered}");
    }

    #[test]
    fn the_namespace_is_the_crates_stem() {
        use nest_rs_config::Namespaced as _;
        assert_eq!(OAuthServerConfig::<u32>::NAMESPACE, "oauth__server");
    }

    #[test]
    fn the_clients_are_read_from_their_variable_and_never_quoted_when_they_do_not_parse() {
        let env = ConfigService::with_vars(
            "oauth__server",
            [(
                "CLIENTS",
                r#"[{"client_id":"web","client_secret":"s3cret","scopes":["posts:read"],"resources":["https://api.example.com"],"payload":7}]"#,
            )],
        );
        let config = OAuthServerConfig::<u32>::from_env(&env, OAuthServerConfig::default())
            .expect("the clients parse");
        assert_eq!(config.clients.len(), 1);
        assert_eq!(config.clients[0].client_id, "web");
        assert_eq!(config.clients[0].payload, 7);

        let env = ConfigService::with_vars(
            "oauth__server",
            [(
                "CLIENTS",
                r#"[{"client_id":"web","client_secret":"hunter2-SECRET","scopes":"hunter2-SECRET","resources":[],"payload":7}]"#,
            )],
        );
        let refusal = OAuthServerConfig::<u32>::from_env(&env, OAuthServerConfig::default())
            .err()
            .map(|e| e.to_string())
            .expect("mistyped clients are refused");
        assert!(refusal.contains(&env.var_name("CLIENTS")), "{refusal}");
        assert!(!refusal.contains("hunter2"), "{refusal}");
    }
}
