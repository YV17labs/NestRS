//! [`OAuthResourceConfig`] — who this resource server is, and which
//! authorization servers issue tokens for it (RFC 9728 §2).

use nest_rs_config::__private::{RetiredKey, RetiredKeys, is_loopback, value_carries_userinfo};
use nest_rs_config::{Environment, Namespaced, config};
use nest_rs_core::__private::is_uri_text;
use nest_rs_guards::__private::is_scope_token;
use nest_rs_http::__private::CanonicalHost;
use url::{ParseError, Url};

use crate::metadata::ProtectedResourceMetadata;
use nest_rs_authn::AuthError;

/// RFC 9728 §2 default for `bearer_methods_supported`: the only form the framework reads.
const BEARER_METHOD_HEADER: &str = "header";
/// RFC 9728 §2's closed set for `bearer_methods_supported`, in the order §2
/// lists them — RFC 6750 §2.1, §2.2, §2.3.
const BEARER_METHODS_DEFINED: [&str; 3] = [BEARER_METHOD_HEADER, "body", "query"];

/// Why a URI the document publishes is refused for carrying userinfo.
const USERINFO: &str = "it carries userinfo, which RFC 9110 §4.2.4 forbids a sender to generate \
                        in an http or https URI, and the document would publish it — name the \
                        host alone";

/// Why a URI the document publishes is refused for being no web URL.
const NO_WEB_URL: &str = "it is not an `https://` or `http://` URL naming a host (expected \
                          something like https://api.example.com)";

// A family puts its name first in its namespace: 6.x read `oauth_resource`.
nest_rs_core::inventory::submit! {
    RetiredKeys::under("oauth_resource", &[
        RetiredKey::moved("RESOURCE", "oauth__resource"),
        RetiredKey::moved("AUTHORIZATION_SERVERS", "oauth__resource"),
        RetiredKey::moved("SCOPES_SUPPORTED", "oauth__resource"),
        RetiredKey::moved("BEARER_METHODS_SUPPORTED", "oauth__resource"),
        RetiredKey::moved("RESOURCE_NAME", "oauth__resource"),
        RetiredKey::moved("RESOURCE_DOCUMENTATION", "oauth__resource"),
        RetiredKey::moved("RESOURCE_POLICY_URI", "oauth__resource"),
        RetiredKey::moved("RESOURCE_TOS_URI", "oauth__resource"),
    ])
}

/// Identity of this deployment as an OAuth 2.1 protected resource (namespace
/// `oauth__resource`).
#[config(namespace = "oauth__resource")]
#[derive(Clone, Debug, Default)]
pub struct OAuthResourceConfig {
    /// The canonical URI clients name in their RFC 8707 `resource` parameter, and
    /// the `aud` tokens must carry, compared as written. Required, and refused at
    /// boot unless absolute with a host, free of userinfo and fragment, written in
    /// RFC 3986's characters (any other percent-encoded, as UTF-8 in the path, but a
    /// host in its `xn--` form) and `https`: plain `http` only on loopback under a
    /// declared development or test `<PREFIX>_ENV`. A trailing slash is legal, and
    /// warned.
    pub resource: Option<String>,
    /// Issuers of the authorization servers that mint tokens for this resource; at
    /// least one is required (RFC 9728 §2), each held to
    /// [`resource`](Self::resource)'s rules, what its path's escapes decode to aside.
    pub authorization_servers: Vec<String>,
    /// The minimal scope set, advertised in the metadata document and the
    /// `WWW-Authenticate` challenge; empty, the [`Scope`](nest_rs_guards::Scope)s
    /// an import declares (`OAuthResourceModule::for_root([..])`), and with
    /// none declared both omit it.
    pub scopes_supported: Vec<String>,
    /// How a token may be presented (RFC 9728 §2); defaults to `header`, the only
    /// form this framework accepts.
    pub bearer_methods_supported: Vec<String>,
    /// Human-readable name for a consent screen.
    pub resource_name: Option<String>,
    /// URL of developer documentation for this resource. The document publishes
    /// it, so the boot refuses one carrying userinfo, or one that is no `https`
    /// or `http` URL a client's parser opens.
    pub resource_documentation: Option<String>,
    /// RFC 9728 §2 `resource_policy_uri`: how the resource's data may be used,
    /// held to [`resource_documentation`](Self::resource_documentation)'s rules.
    pub resource_policy_uri: Option<String>,
    /// RFC 9728 §2 `resource_tos_uri`: the terms of service, held to
    /// [`resource_documentation`](Self::resource_documentation)'s rules.
    pub resource_tos_uri: Option<String>,
}

impl OAuthResourceConfig {
    /// Validate the deployment's identity and freeze it into the document the
    /// well-known endpoint serves; the process's `<PREFIX>_ENV` decides whether
    /// plain `http` on loopback is accepted.
    pub fn into_metadata(self) -> Result<ProtectedResourceMetadata, AuthError> {
        self.metadata_in(Environment::from_env())
    }

    /// [`into_metadata`](Self::into_metadata) under `environment`, the profile
    /// that decides whether plain `http` on loopback is accepted.
    fn metadata_in(self, environment: Environment) -> Result<ProtectedResourceMetadata, AuthError> {
        let resource = self.resource.unwrap_or_default();
        let resource = resource.trim();
        let resource_setting = Self::RESOURCE.spellings(Self::NAMESPACE);
        if resource.is_empty() {
            return Err(AuthError::failed(format!(
                "{resource_setting} must name this deployment's canonical URI \
                 (for example https://api.example.com)",
            )));
        }
        validate_canonical_uri(resource, &resource_setting, environment)?;

        let authorization_servers: Vec<String> = self
            .authorization_servers
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        if authorization_servers.is_empty() {
            return Err(AuthError::failed(format!(
                "{} must list at least one issuer — RFC 9728 metadata without \
                 `authorization_servers` tells a client nothing",
                Self::AUTHORIZATION_SERVERS.spellings(Self::NAMESPACE),
            )));
        }
        for (index, issuer) in authorization_servers.iter().enumerate() {
            validate_canonical_uri(
                issuer,
                &entry(index, Self::AUTHORIZATION_SERVERS.key()),
                environment,
            )?;
        }

        // `scope` is space-delimited: a space or a quote would split a scope or
        // break out of the quoted challenge parameter.
        for (index, scope) in self.scopes_supported.iter().enumerate() {
            if !is_scope_token(scope) {
                return Err(AuthError::failed(format!(
                    "{} is not a valid OAuth scope token (RFC 6749 §3.3): the grammar is \
                     `1*( %x21 / %x23-5B / %x5D-7E )` — printable ASCII excluding space, `\"` \
                     and `\\`",
                    entry(index, Self::SCOPES_SUPPORTED.key()),
                )));
            }
        }

        // RFC 9728 §2's set is closed; an unvalidated value would publish a
        // promise the extractor refuses.
        let bearer_methods_supported = if self.bearer_methods_supported.is_empty() {
            vec![BEARER_METHOD_HEADER.to_owned()]
        } else {
            for (index, method) in self.bearer_methods_supported.iter().enumerate() {
                if !BEARER_METHODS_DEFINED.contains(&method.as_str()) {
                    return Err(AuthError::failed(format!(
                        "{} is not an RFC 9728 §2 bearer method: the defined values are \
                         {BEARER_METHODS_DEFINED:?}",
                        entry(index, Self::BEARER_METHODS_SUPPORTED.key()),
                    )));
                }
                // `bearer_token` reads only the `Authorization` header, and a client acts
                // on the document before reaching a handler: refused, not warned.
                if method != BEARER_METHOD_HEADER {
                    return Err(AuthError::failed(format!(
                        "{} is the RFC 9728 bearer method `{method}`, but this framework reads a \
                         bearer token only from the `Authorization` header — advertising it \
                         would tell clients to use a form this server refuses",
                        entry(index, Self::BEARER_METHODS_SUPPORTED.key()),
                    )));
                }
            }
            self.bearer_methods_supported
        };

        for (uri, key) in [
            (
                &self.resource_documentation,
                Self::RESOURCE_DOCUMENTATION.key(),
            ),
            (&self.resource_policy_uri, Self::RESOURCE_POLICY_URI.key()),
            (&self.resource_tos_uri, Self::RESOURCE_TOS_URI.key()),
        ] {
            let Some(uri) = uri else { continue };
            let refused = |why: &str| {
                AuthError::failed(format!(
                    "{} is not a URL the document may publish: {why}",
                    nest_rs_config::spellings(Self::NAMESPACE, key),
                ))
            };
            if carries_userinfo(uri) {
                return Err(refused(USERINFO));
            }
            refuse_unopened(uri).map_err(|why| refused(&why))?;
        }

        ProtectedResourceMetadata::new(
            resource.to_owned(),
            authorization_servers,
            self.scopes_supported,
            bearer_methods_supported,
            crate::metadata::ResourceDescription {
                resource_name: self.resource_name,
                resource_documentation: self.resource_documentation,
                resource_policy_uri: self.resource_policy_uri,
                resource_tos_uri: self.resource_tos_uri,
            },
        )
        .ok_or_else(|| {
            AuthError::failed(format!(
                "{resource_setting} is not a canonical resource URI: the bytes its path \
                 percent-encodes are not UTF-8, so no route serves its document",
            ))
        })
    }
}

/// Entry `index` (from zero) of the list `key` sets, as a refusal names it: by
/// place, never by value.
fn entry(index: usize, key: &str) -> String {
    format!(
        "entry {} of {}",
        index + 1,
        nest_rs_config::spellings(OAuthResourceConfig::NAMESPACE, key)
    )
}

/// The authority of `rest`, a URI after its `://`: everything up to its path,
/// query or fragment (RFC 3986 §3.2).
fn authority_of(rest: &str) -> &str {
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Whether `uri` has an authority carrying userinfo (RFC 3986 §3.2.1), as
/// written, a bare `@` included, or as a client's parser reads it, which opens
/// `https:/user@host` too.
fn carries_userinfo(uri: &str) -> bool {
    uri.split_once("://")
        .is_some_and(|(_, rest)| authority_of(rest).contains('@'))
        || value_carries_userinfo(uri)
}

/// Refuse `uri`, which the document publishes, when a client's URL parser
/// refuses it: RFC 9728 has each name something a client opens or compares. The
/// reason quotes nothing of the value.
fn refuse_unopened(uri: &str) -> Result<(), String> {
    match Url::parse(uri) {
        Ok(url) if matches!(url.scheme(), "https" | "http") => Ok(()),
        Ok(_) | Err(ParseError::RelativeUrlWithoutBase) => Err(NO_WEB_URL.to_owned()),
        Err(unread) => Err(format!("a client's URL parser refuses it: {unread}")),
    }
}

/// The host of an authority holding no userinfo, without its port: `[::1]`
/// holds colons, so an IP-literal's port is whatever follows its `]`. Empty
/// when the authority names none, or leaves an IP-literal unclosed.
fn host_of(authority: &str) -> &str {
    match authority.strip_prefix('[') {
        Some(literal) => literal.split_once(']').map_or("", |(inner, _)| inner),
        None => authority.split(':').next().unwrap_or(authority),
    }
}

/// The MCP authorization spec's canonical-URI rules: absolute, with a scheme
/// and a host, no userinfo, no fragment, and `https` but on loopback outside a
/// deployment; a trailing slash is legal but discouraged, so it only warns. A
/// refusal names `setting` and never the URI, and a log line shows it through
/// [`endpoint_shown`](nest_rs_config::endpoint_shown).
fn validate_canonical_uri(
    uri: &str,
    setting: &str,
    environment: Environment,
) -> Result<(), AuthError> {
    let refused =
        |why: &str| AuthError::failed(format!("{setting} is not a canonical resource URI: {why}"));
    if carries_userinfo(uri) {
        return Err(refused(USERINFO));
    }
    let Some((scheme, rest)) = uri.split_once("://") else {
        return Err(refused(
            "it has no scheme (expected something like https://api.example.com)",
        ));
    };
    // RFC 9110 §4.2.2: an https URI with an empty host is invalid, and the
    // challenge's metadata URL is built on it.
    let host = host_of(authority_of(rest));
    if scheme.is_empty() || host.is_empty() {
        return Err(refused("a scheme and a host are both required"));
    }
    refuse_unopened(uri).map_err(|why| refused(&why))?;
    let local = !environment.is_deployed() && is_loopback(host);
    if !scheme.eq_ignore_ascii_case("https") && !local {
        return Err(refused(&format!(
            "RFC 9728 §1.2 requires the https scheme; plain http is accepted only on localhost, \
             127.0.0.1 or [::1], in a declared development or test profile ({}, here {})",
            Environment::var_name(),
            environment.as_str(),
        )));
    }
    if uri.contains('#') {
        return Err(refused("a fragment is not allowed"));
    }
    // The document publishes the URI, and the challenge quotes the resource's.
    if !is_uri_text(uri.as_bytes()) {
        return Err(refused(
            "it holds a character RFC 3986 gives no URI (a space, a quote, a control character, \
             one outside ASCII) or a `%` no two hex digits follow: percent-encode it in the path \
             or the query (`%25` for a `%`), and write an internationalized host in its `xn--` form",
        ));
    }
    // The MCP allowlist admits the resource's host as this reads it.
    if CanonicalHost::of(uri).is_none() {
        return Err(refused(
            "no request can name its host: write an internationalized one in its `xn--` form, \
             never percent-encoded",
        ));
    }
    if uri.len() > 1 && uri.ends_with('/') {
        tracing::warn!(
            target: crate::TARGET,
            uri = nest_rs_config::endpoint_shown(uri).as_str(),
            "resource URI ends in a trailing slash; clients are told to prefer the form without one",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use nest_rs_config::{Config, ConfigService};

    use super::*;

    fn valid() -> OAuthResourceConfig {
        OAuthResourceConfig {
            resource: Some("https://api.example.com".into()),
            authorization_servers: vec!["https://auth.example.com".into()],
            ..Default::default()
        }
    }

    /// [`valid`] naming `resource`.
    fn resource(resource: &str) -> OAuthResourceConfig {
        OAuthResourceConfig {
            resource: Some(resource.into()),
            ..valid()
        }
    }

    /// [`valid`] trusting `issuers`.
    fn issuers(issuers: &[&str]) -> OAuthResourceConfig {
        OAuthResourceConfig {
            authorization_servers: issuers.iter().map(|&issuer| issuer.into()).collect(),
            ..valid()
        }
    }

    /// [`valid`] publishing `url` as each of its description URLs in turn, with
    /// the setting it stands in.
    fn describing(url: &str) -> [(OAuthResourceConfig, &'static str); 3] {
        let url = Some(url.to_owned());
        [
            (
                OAuthResourceConfig {
                    resource_documentation: url.clone(),
                    ..valid()
                },
                "RESOURCE_DOCUMENTATION",
            ),
            (
                OAuthResourceConfig {
                    resource_policy_uri: url.clone(),
                    ..valid()
                },
                "RESOURCE_POLICY_URI",
            ),
            (
                OAuthResourceConfig {
                    resource_tos_uri: url,
                    ..valid()
                },
                "RESOURCE_TOS_URI",
            ),
        ]
    }

    /// `config` refused under `environment` by `setting` and for `why`, with none
    /// of `hidden` in the refusal or a log line.
    #[track_caller]
    fn refused_for(
        config: OAuthResourceConfig,
        environment: Environment,
        setting: &str,
        why: &str,
        hidden: &[&str],
    ) {
        let logs = nest_rs_testing::LogCapture::install();
        let refused = config
            .metadata_in(environment)
            .map_err(|e| nest_rs_core::error_message(&e))
            .expect_err(why);
        assert!(
            refused.contains(&nest_rs_config::var_name(
                OAuthResourceConfig::NAMESPACE,
                setting
            )),
            "{refused}"
        );
        assert!(refused.contains(why), "{refused}");
        for part in hidden {
            assert!(!refused.contains(part), "{refused}");
            assert!(!logs.quotes(part), "{:#?}", logs.events());
        }
    }

    #[test]
    fn a_complete_config_produces_a_document() {
        let meta = valid().into_metadata().expect("valid config");
        assert_eq!(meta.resource(), "https://api.example.com");
        assert_eq!(
            meta.bearer_methods_supported(),
            ["header"],
            "the only presentation form the framework reads",
        );
    }

    #[test]
    fn a_missing_resource_names_its_env_var() {
        let err = OAuthResourceConfig {
            resource: None,
            ..valid()
        }
        .into_metadata()
        .expect_err("no resource");
        assert!(
            nest_rs_core::error_message(&err).contains("RESOURCE"),
            "the boot error must be actionable: {err}",
        );
    }

    #[test]
    fn an_empty_authorization_server_list_fails_boot() {
        let err = issuers(&[])
            .into_metadata()
            .expect_err("no authorization server");
        assert!(
            nest_rs_core::error_message(&err).contains("AUTHORIZATION_SERVERS"),
            "got: {err:?}",
        );
    }

    #[test]
    fn a_scheme_less_resource_is_refused() {
        let err = resource("api.example.com")
            .into_metadata()
            .expect_err("no scheme");
        assert!(
            nest_rs_core::error_message(&err).contains("no scheme"),
            "got: {err:?}"
        );
    }

    #[test]
    fn a_fragment_in_the_resource_is_refused() {
        let err = resource("https://api.example.com#mcp")
            .into_metadata()
            .expect_err("fragment");
        assert!(
            nest_rs_core::error_message(&err).contains("fragment"),
            "got: {err:?}"
        );
    }

    #[test]
    fn a_malformed_issuer_is_refused_too() {
        let err = issuers(&["auth.example.com"])
            .into_metadata()
            .expect_err("issuer without a scheme");
        assert!(
            nest_rs_core::error_message(&err).contains("no scheme"),
            "got: {err:?}"
        );
    }

    #[test]
    fn a_scope_carrying_a_space_is_refused() {
        let err = OAuthResourceConfig {
            scopes_supported: vec!["posts read".into()],
            ..valid()
        }
        .into_metadata()
        .expect_err("scope with a space");
        assert!(
            nest_rs_core::error_message(&err).contains("RFC 6749 §3.3"),
            "got: {err:?}"
        );
    }

    /// A refused value is described by its setting and place, never quoted: a
    /// resource URI or an issuer may carry userinfo.
    #[test]
    fn a_refused_value_is_named_by_its_setting_and_never_quoted() {
        for (config, setting) in [
            (resource("http://user:s3cr3t@api.example.com"), "RESOURCE"),
            (
                issuers(&[
                    "https://auth.example.com",
                    "http://user:s3cr3t@auth.example.com",
                ]),
                "AUTHORIZATION_SERVERS",
            ),
            (
                OAuthResourceConfig {
                    scopes_supported: vec!["posts:read".into(), "s3cr3t scope".into()],
                    ..valid()
                },
                "SCOPES_SUPPORTED",
            ),
            (
                OAuthResourceConfig {
                    bearer_methods_supported: vec!["s3cr3t".into()],
                    ..valid()
                },
                "BEARER_METHODS_SUPPORTED",
            ),
        ] {
            let err = config
                .into_metadata()
                .map_err(|e| nest_rs_core::error_message(&e))
                .expect_err(setting);
            assert!(
                err.contains(&nest_rs_config::var_name(
                    OAuthResourceConfig::NAMESPACE,
                    setting
                )),
                "{err}"
            );
            assert!(!err.contains("s3cr3t"), "{err}");
        }
    }

    /// RFC 9110 §4.2.4: an `https` URI a sender generates carries no userinfo,
    /// and these are published. Refused in every profile, by setting and
    /// place, with neither half of the credential in the refusal or a log line.
    #[test]
    fn userinfo_in_a_resource_or_an_issuer_is_refused_and_never_shown() {
        for environment in [Environment::Development, Environment::Production] {
            for (config, setting) in [
                (
                    resource("https://admin:s3cr3t@api.example.com/"),
                    "RESOURCE",
                ),
                (
                    issuers(&["https://admin:s3cr3t@auth.example.com/"]),
                    "AUTHORIZATION_SERVERS",
                ),
                (resource("https://s3cr3t@api.example.com/"), "RESOURCE"),
                (resource("https:/admin:s3cr3t@api.example.com"), "RESOURCE"),
                (
                    issuers(&["https:////admin:s3cr3t@auth.example.com"]),
                    "AUTHORIZATION_SERVERS",
                ),
                (
                    resource("https://admin:s3/cr3t@api.example.com"),
                    "RESOURCE",
                ),
                (resource("https://@api.example.com"), "RESOURCE"),
            ] {
                refused_for(config, environment, setting, USERINFO, &["admin", "cr3t"]);
            }
        }
    }

    /// The document publishes these too, so a credential in one is refused as
    /// in the resource: by its setting, with neither half shown.
    #[test]
    fn userinfo_in_a_published_description_url_is_refused_and_never_shown() {
        for url in [
            "https://admin:s3cr3t@docs.example.com/api",
            "https:/admin:s3cr3t@docs.example.com/api",
            "https:////admin:s3cr3t@docs.example.com/api",
            "https://admin:s3/cr3t@docs.example.com/api",
            "https://@docs.example.com/api",
        ] {
            for (config, setting) in describing(url) {
                refused_for(
                    config,
                    Environment::Production,
                    setting,
                    USERINFO,
                    &["admin", "cr3t"],
                );
            }
        }
    }

    /// RFC 9728's document is read by clients: a URI a client's URL parser refuses
    /// names nothing to one.
    #[test]
    fn a_uri_no_client_opens_is_refused_by_its_setting_and_never_quoted() {
        for uri in [
            "https://api.example.com:$PORT/x",
            "https://api.example.com:99999/x",
            "https://[tenant]/x",
        ] {
            let mut published = vec![
                (resource(uri), "RESOURCE"),
                (issuers(&[uri]), "AUTHORIZATION_SERVERS"),
            ];
            published.extend(describing(uri));
            for (config, setting) in published {
                refused_for(
                    config,
                    Environment::Development,
                    setting,
                    "a client's URL parser refuses it",
                    &["api.example.com:", "$PORT", "99999", "tenant"],
                );
            }
        }
        for uri in [
            "docs.example.com/terms",
            "docs.example.com:8443/terms",
            "admin:s3cr3t@docs.example.com/terms",
            "mailto:legal@example.com",
        ] {
            for (config, setting) in describing(uri) {
                refused_for(
                    config,
                    Environment::Development,
                    setting,
                    NO_WEB_URL,
                    &["docs.example.com", "s3cr3t", "legal"],
                );
            }
        }
        // Loopback spares `https` in development, never the web.
        refused_for(
            resource("ftp://localhost"),
            Environment::Development,
            "RESOURCE",
            NO_WEB_URL,
            &["ftp"],
        );
    }

    /// Whatever spelling a client's parser repairs is published as written.
    #[test]
    fn a_description_url_a_client_opens_is_published_as_written() {
        for uri in [
            "https://docs.example.com:/x",
            "https://docs.example.com/a/../b",
            "https://docs.example.com/x?q='a'",
            "https://docs.example.com/x#terms",
            "https://hub.example:8443/@acme",
            "http://docs.example.com/x",
            "https://docs.example.com/api",
        ] {
            for (config, setting) in describing(uri) {
                let published = serde_json::to_value(config.into_metadata().expect(uri))
                    .expect("the document serializes");
                assert_eq!(published[setting.to_lowercase()], uri, "{setting}");
            }
        }
    }

    /// RFC 9110 §4.2.2: an https URI names a host, the one the challenge's
    /// metadata URL is built on. Refused for the resource and an issuer alike.
    #[test]
    fn a_uri_naming_no_host_is_refused() {
        for uri in [
            "https:///api",
            "https://:8443/api",
            "https://?tenant=a",
            "https://[]/api",
        ] {
            for (config, setting) in [
                (resource(uri), "RESOURCE"),
                (issuers(&[uri]), "AUTHORIZATION_SERVERS"),
            ] {
                let refused = config
                    .metadata_in(Environment::Development)
                    .map_err(|e| nest_rs_core::error_message(&e))
                    .expect_err("no host");
                assert!(refused.contains("a host"), "{uri}: {refused}");
                assert!(
                    refused.contains(&nest_rs_config::var_name(
                        OAuthResourceConfig::NAMESPACE,
                        setting
                    )),
                    "{uri}: {refused}"
                );
            }
        }
    }

    /// RFC 9728 §1.2's https rule spares loopback in a declared development or
    /// test profile alone: a deployment speaks https, on loopback too.
    #[test]
    fn plain_http_on_loopback_is_accepted_outside_a_deployment_only() {
        for environment in [
            Environment::Development,
            Environment::Test,
            Environment::Staging,
            Environment::Production,
        ] {
            for uri in [
                "http://localhost:3003",
                "http://127.0.0.1",
                "http://[::1]:8080",
            ] {
                for (config, setting) in [
                    (resource(uri), "RESOURCE"),
                    (issuers(&[uri]), "AUTHORIZATION_SERVERS"),
                ] {
                    let read = config.metadata_in(environment);
                    if !environment.is_deployed() {
                        read.expect("loopback http serves local development");
                        continue;
                    }
                    let refused = read
                        .map_err(|e| nest_rs_core::error_message(&e))
                        .expect_err("a deployment speaks https");
                    assert!(
                        refused.contains(&nest_rs_config::var_name(
                            OAuthResourceConfig::NAMESPACE,
                            setting
                        )) && refused.contains("https"),
                        "{environment:?} {uri}: {refused}"
                    );
                }
            }
        }
    }

    /// Outside loopback, plain http is refused in every profile.
    #[test]
    fn plain_http_elsewhere_is_refused_in_every_profile() {
        for environment in [Environment::Development, Environment::Production] {
            for uri in [
                "http://api.example.com",
                "http://localhost:8080@evil.example",
            ] {
                resource(uri)
                    .metadata_in(environment)
                    .expect_err("plain http off loopback");
            }
        }
    }

    /// The process's own `<PREFIX>_ENV` decides, whichever it is.
    #[test]
    fn into_metadata_reads_the_profile_the_process_declares() {
        let loopback = resource("http://localhost:3003");
        assert_eq!(
            loopback.into_metadata().is_ok(),
            !Environment::from_env().is_deployed(),
        );
    }

    /// RFC 9728 §1.2 and RFC 8707 §2 name a URI, which RFC 3986 §2 writes in a
    /// closed set of ASCII: a quote would also end the challenge's parameter
    /// early. Refused by setting, for the resource and an issuer alike.
    #[test]
    fn a_character_no_uri_holds_is_refused_and_its_percent_encoded_form_accepted() {
        const TRUSTED: &str = "https://auth.example.com";
        for uri in [
            "https://api.example.com/café",
            "https://café.example.com",
            "https://api.example.com/mcp?tenant=é",
            "https://api.example.com/{tenant}",
            "https://api.example.com/a b",
            "https://api.example.com/a\\b",
            "https://api.example.com/\"",
            "https://api.example.com/%TENANT%/mcp",
            "https://api.example.com/100%",
        ] {
            for (config, setting) in [
                (resource(uri), "RESOURCE"),
                (issuers(&[TRUSTED, uri]), "AUTHORIZATION_SERVERS"),
            ] {
                let refused = config
                    .into_metadata()
                    .map_err(|e| nest_rs_core::error_message(&e))
                    .expect_err(uri);
                assert!(
                    refused.contains(&nest_rs_config::var_name(
                        OAuthResourceConfig::NAMESPACE,
                        setting
                    )),
                    "{uri}: {refused}"
                );
                assert!(refused.contains("RFC 3986"), "{uri}: {refused}");
                assert!(!refused.contains(uri), "{refused}");
            }
        }
        for uri in [
            "https://api.example.com/caf%C3%A9",
            "https://xn--caf-dma.example.com",
            "https://[2001:db8::1]:8443/mcp?tenant=a&b=(c)",
        ] {
            resource(uri).into_metadata().expect(uri);
            issuers(&[TRUSTED, uri]).into_metadata().expect(uri);
        }
    }

    /// RFC 3986 §3.2.2 lets a host be percent-encoded, and no request names one
    /// so: refused by its setting, before the MCP allowlist reads the host.
    #[test]
    fn a_host_no_request_names_is_refused_by_its_setting() {
        const ENCODED: &str = "https://caf%C3%A9.example.com";
        for (config, setting) in [
            (resource(ENCODED), "RESOURCE"),
            (issuers(&[ENCODED]), "AUTHORIZATION_SERVERS"),
        ] {
            let refused = config
                .into_metadata()
                .map_err(|e| nest_rs_core::error_message(&e))
                .expect_err(setting);
            assert!(
                refused.contains(&nest_rs_config::var_name(
                    OAuthResourceConfig::NAMESPACE,
                    setting
                )),
                "{refused}"
            );
            assert!(refused.contains("`xn--`"), "{refused}");
            assert!(!refused.contains("caf"), "{refused}");
        }
    }

    /// The router answers `400` to a path decoding to no UTF-8, so no request
    /// could read the document.
    #[test]
    fn a_resource_whose_path_escapes_no_utf_8_is_refused_by_its_setting() {
        let refused = resource("https://api.example.com/caf%E9")
            .into_metadata()
            .map_err(|e| nest_rs_core::error_message(&e))
            .expect_err("no route serves this path");
        assert!(
            refused.contains(&nest_rs_config::var_name(
                OAuthResourceConfig::NAMESPACE,
                "RESOURCE"
            )),
            "{refused}"
        );
        assert!(!refused.contains("caf"), "{refused}");
    }

    #[test]
    fn env_overlays_the_pinned_base_per_field() {
        let cfg = OAuthResourceConfig::from_env(
            &ConfigService::with_vars(
                OAuthResourceConfig::NAMESPACE,
                [("SCOPES_SUPPORTED", "posts:read, posts:write")],
            ),
            valid(),
        )
        .expect("no error");

        assert_eq!(cfg.scopes_supported, ["posts:read", "posts:write"]);
        assert_eq!(
            cfg.resource.as_deref(),
            Some("https://api.example.com"),
            "a field the env does not set keeps the pinned value",
        );
    }

    /// A trailing slash is legal, so it is reported, never refused — the URI
    /// shown as `endpoint_shown` shows one, its query never.
    #[test]
    fn a_trailing_slash_is_accepted_and_reported() {
        for (uri, shown) in [
            ("https://api.example.com/", "https://api.example.com/"),
            (
                "https://api.example.com/tenants/?key=s3cr3t/",
                "https://api.example.com/tenants/",
            ),
        ] {
            let logs = nest_rs_testing::LogCapture::install();
            resource(uri)
                .into_metadata()
                .expect("a trailing slash is discouraged, never refused");

            let event = logs.expect_one(
                crate::TARGET,
                "resource URI ends in a trailing slash; clients are told to prefer the form \
                 without one",
            );
            assert_eq!(event.level, "warn");
            assert_eq!(
                event.field("uri").as_deref(),
                Some(shown),
                "it names the URI, so an operator running several resources knows which one \
                 to fix: {event:?}",
            );
        }
    }

    #[test]
    fn the_canonical_form_is_silent() {
        let logs = nest_rs_testing::LogCapture::install();
        valid().into_metadata().expect("canonical");
        logs.expect_none(
            crate::TARGET,
            "resource URI ends in a trailing slash; clients are told to prefer the \
             form without one",
        );
    }
}
