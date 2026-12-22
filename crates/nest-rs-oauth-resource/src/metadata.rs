//! [`ProtectedResourceMetadata`] — the RFC 9728 document this deployment
//! serves, and the `WWW-Authenticate` challenge that points at it.

use nest_rs_guards::__private::is_scope_token;
use nest_rs_guards::BearerErrorCode;
use nest_rs_http::__private::{DocumentedAnswer, DocumentedPayload, percent_decoded};
use nest_rs_http::challenge::BEARER;
use nest_rs_http::schemars::JsonSchema;
use nest_rs_http::{HeaderValue, IntoResponse, Response, StatusCode};
use serde::Serialize;

/// The well-known path RFC 9728 §3 reserves, served at the resource's root.
pub const WELL_KNOWN_PATH: &str = "/.well-known/oauth-protected-resource";

/// The four RFC 9728 §2 members that describe the resource to a human.
#[derive(Clone, Debug, Default)]
pub(crate) struct ResourceDescription {
    pub resource_name: Option<String>,
    pub resource_documentation: Option<String>,
    pub resource_policy_uri: Option<String>,
    pub resource_tos_uri: Option<String>,
}

/// OAuth 2.0 Protected Resource Metadata (RFC 9728 §2). Every optional member
/// is omitted rather than serialized empty, as §3.2 requires: a client reads
/// absence as "not advertised" and an empty array as "supports nothing".
///
/// Of §2's fourteen members, response signing, DPoP, mTLS binding and
/// `signed_metadata` are not advertised: nothing here implements them.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[schemars(
    crate = "nest_rs_http::schemars",
    description = "RFC 9728 §2 — OAuth 2.0 Protected Resource Metadata."
)]
pub struct ProtectedResourceMetadata {
    resource: String,
    authorization_servers: Vec<String>,
    // The OpenAPI document reads schemas under the deserialize contract, where
    // only a default says a member may be absent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(default)]
    scopes_supported: Vec<String>,
    bearer_methods_supported: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_documentation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_policy_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_tos_uri: Option<String>,
    /// Absolute URL of this document (RFC 9728 §3.1), which the challenge advertises.
    #[serde(skip)]
    metadata_url: String,
    /// The resource's path as the path-aware route is handed it: percent-decoded,
    /// without its leading slash and the slashes ending it, empty for a bare
    /// origin; that route serves only this.
    #[serde(skip)]
    resource_path: String,
    /// Pre-rendered `WWW-Authenticate` value, built once rather than per 401.
    #[serde(skip)]
    challenge: String,
}

impl ProtectedResourceMetadata {
    /// Freeze a configuration validated by
    /// [`OAuthResourceConfig::into_metadata`](super::OAuthResourceConfig::into_metadata).
    /// `None` when the bytes the resource's path percent-encodes are not UTF-8:
    /// the router answers `400` to such a path, so no request could read the
    /// document.
    pub(crate) fn new(
        resource: String,
        authorization_servers: Vec<String>,
        scopes_supported: Vec<String>,
        bearer_methods_supported: Vec<String>,
        description: ResourceDescription,
    ) -> Option<Self> {
        let ResourceDescription {
            resource_name,
            resource_documentation,
            resource_policy_uri,
            resource_tos_uri,
        } = description;
        let (origin, path) = split_resource(&resource);
        // RFC 9728 §3.1: the well-known string goes between the authority and the path.
        let metadata_url = format!("{origin}{WELL_KNOWN_PATH}{path}");
        // The route is handed its tail decoded once and without the query, and
        // the edge trims the slashes ending a path.
        let (path, _) = path.split_once('?').unwrap_or((path, ""));
        let resource_path = percent_decoded(path.strip_prefix('/').unwrap_or(path))?
            .trim_end_matches('/')
            .to_owned();
        let challenge = build_challenge(&metadata_url, &scopes_supported, None);
        Some(Self {
            resource,
            authorization_servers,
            resource_policy_uri,
            resource_tos_uri,
            scopes_supported,
            bearer_methods_supported,
            resource_name,
            resource_documentation,
            metadata_url,
            resource_path,
            challenge,
        })
    }

    /// The canonical URI clients name in their RFC 8707 `resource` parameter —
    /// and the `aud` every accepted token must carry.
    pub fn resource(&self) -> &str {
        &self.resource
    }

    /// Issuers a client may obtain a token from.
    pub fn authorization_servers(&self) -> &[String] {
        &self.authorization_servers
    }

    /// The advertised minimal scope set; empty when the deployment names none.
    pub fn scopes_supported(&self) -> &[String] {
        &self.scopes_supported
    }

    /// How a token may be presented (RFC 9728 §2).
    pub fn bearer_methods_supported(&self) -> &[String] {
        &self.bearer_methods_supported
    }

    /// Absolute URL of this document — what the challenge's `resource_metadata`
    /// points at.
    pub fn metadata_url(&self) -> &str {
        &self.metadata_url
    }

    /// The path the path-aware route serves, percent-decoded, empty for a bare origin.
    pub(crate) fn resource_path(&self) -> &str {
        &self.resource_path
    }

    /// The `WWW-Authenticate` value for a `401`: `Bearer` plus
    /// `resource_metadata`, and `scope` when the deployment advertises one.
    pub fn challenge(&self) -> &str {
        &self.challenge
    }

    /// The `WWW-Authenticate` value for a `403` whose token is valid but too
    /// narrow: RFC 6750 §3.1's `insufficient_scope`, the pointer, and `scope`
    /// naming `required` — left out when one of them is not an RFC 6749 §3.3
    /// `scope-token`, which the quoted attribute could not carry.
    pub fn insufficient_scope_challenge(&self, required: &[String]) -> String {
        build_challenge(
            &self.metadata_url,
            if required.is_empty() {
                &self.scopes_supported
            } else {
                required
            },
            Some(BearerErrorCode::INSUFFICIENT_SCOPE),
        )
    }
}

/// Split a canonical resource URI into its `scheme://authority` origin and its
/// path (`""` or `/…`, trailing slash trimmed) — the two halves RFC 9728 §3.1
/// puts on either side of the well-known string.
fn split_resource(resource: &str) -> (&str, &str) {
    let Some((scheme, rest)) = resource.split_once("://") else {
        // Unreachable via `into_metadata`, which refuses a scheme-less URI.
        return (resource, "");
    };
    // RFC 9728 §3.1 splits at a path *or query* component; §1.2 admits query-only identifiers.
    match rest.find(['/', '?']) {
        Some(at) => {
            let split = scheme.len() + "://".len() + at;
            // A trailing slash would publish at `…/oauth-protected-resource/`, missing the request.
            (&resource[..split], resource[split..].trim_end_matches('/'))
        }
        None => (resource, ""),
    }
}

/// Assemble a `WWW-Authenticate: Bearer …` value, `error` first as in the MCP
/// authorization spec's examples.
fn build_challenge(
    metadata_url: &str,
    scopes: &[String],
    error: Option<BearerErrorCode>,
) -> String {
    let mut params = Vec::with_capacity(3);
    if let Some(error) = error {
        params.push(format!("error=\"{error}\""));
    }
    params.push(format!("resource_metadata=\"{metadata_url}\""));
    if !scopes.is_empty() && scopes.iter().all(|scope| is_scope_token(scope)) {
        params.push(format!("scope=\"{}\"", scopes.join(" ")));
    }
    format!("{BEARER} {}", params.join(", "))
}

/// RFC 9728 §3.2 answers `200`.
impl DocumentedAnswer for &ProtectedResourceMetadata {}

impl DocumentedPayload for &ProtectedResourceMetadata {
    type Payload = ProtectedResourceMetadata;
}

impl IntoResponse for &ProtectedResourceMetadata {
    fn into_response(self) -> Response {
        // Never an empty 200: a client would read it as a resource with no
        // authorization server and abandon the flow.
        match serde_json::to_vec(self) {
            Ok(body) => Response::builder()
                .status(StatusCode::OK)
                .content_type(HeaderValue::from_static("application/json"))
                .body(body),
            Err(error) => {
                tracing::error!(
                    target: crate::TARGET,
                    %error,
                    resource = nest_rs_config::endpoint_shown(self.resource()).as_str(),
                    "protected resource metadata failed to serialize",
                );
                Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .finish()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The route returns it borrowed, so the frozen document is not copied per
    /// request: the probe still reads the `200` off the reference.
    #[test]
    fn a_route_returning_the_document_states_its_200() {
        assert_eq!(
            nest_rs_http::__answer_of!(&ProtectedResourceMetadata),
            nest_rs_http::__private::AnswerDoc::OK,
        );
    }

    fn meta(resource: &str, scopes: &[&str]) -> ProtectedResourceMetadata {
        ProtectedResourceMetadata::new(
            resource.to_owned(),
            vec!["https://auth.example.com".into()],
            scopes.iter().map(|s| (*s).to_owned()).collect(),
            vec!["header".into()],
            Default::default(),
        )
        .expect("the path decodes")
    }

    #[test]
    fn the_well_known_string_goes_between_the_authority_and_the_path() {
        assert_eq!(
            meta("https://api.example.com/mcp", &[]).metadata_url(),
            "https://api.example.com/.well-known/oauth-protected-resource/mcp",
        );
        assert_eq!(
            meta("https://api.example.com:8443", &[]).metadata_url(),
            "https://api.example.com:8443/.well-known/oauth-protected-resource",
        );
    }

    #[test]
    fn a_bare_origin_publishes_at_the_unsuffixed_path() {
        let meta = meta("https://api.example.com", &[]);
        assert_eq!(
            meta.metadata_url(),
            "https://api.example.com/.well-known/oauth-protected-resource",
        );
        assert_eq!(
            meta.resource_path(),
            "",
            "nothing for the tail route to match"
        );
    }

    #[test]
    fn a_trailing_slash_does_not_leak_into_the_published_url() {
        let meta = meta("https://api.example.com/mcp/", &[]);
        assert_eq!(
            meta.metadata_url(),
            "https://api.example.com/.well-known/oauth-protected-resource/mcp",
        );
        assert_eq!(meta.resource_path(), "mcp");
    }

    #[test]
    fn a_multi_segment_resource_path_survives_whole() {
        let meta = meta("https://api.example.com/v1/mcp", &[]);
        assert_eq!(
            meta.metadata_url(),
            "https://api.example.com/.well-known/oauth-protected-resource/v1/mcp",
        );
        assert_eq!(meta.resource_path(), "v1/mcp");
    }

    #[test]
    fn the_challenge_carries_the_metadata_url() {
        assert_eq!(
            meta("https://api.example.com", &[]).challenge(),
            "Bearer resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\"",
        );
    }

    #[test]
    fn advertised_scopes_ride_the_challenge() {
        assert_eq!(
            meta("https://api.example.com", &["posts:read", "posts:write"]).challenge(),
            "Bearer resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\", \
             scope=\"posts:read posts:write\"",
        );
    }

    #[test]
    fn an_insufficient_scope_challenge_names_the_error_and_the_missing_scope() {
        let challenge = meta("https://api.example.com", &["posts:read"])
            .insufficient_scope_challenge(&["posts:write".to_owned()]);
        assert_eq!(
            challenge,
            "Bearer error=\"insufficient_scope\", \
             resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\", \
             scope=\"posts:write\"",
        );
    }

    /// A quote would end the attribute early and a space split one scope in
    /// two: a required set outside RFC 6749 §3.3's grammar is not said at all.
    #[test]
    fn an_insufficient_scope_challenge_leaves_out_a_scope_outside_the_grammar() {
        let meta = meta("https://api.example.com", &["posts:read"]);
        for refused in [
            &["posts\"write"][..],
            &["posts write"],
            &["posts:write", ""],
        ] {
            let required: Vec<String> = refused.iter().map(|&scope| scope.to_owned()).collect();
            assert_eq!(
                meta.insufficient_scope_challenge(&required),
                "Bearer error=\"insufficient_scope\", \
                 resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\"",
                "{refused:?}",
            );
        }
    }

    #[test]
    fn empty_optional_fields_are_omitted_from_the_document() {
        let json = serde_json::to_value(meta("https://api.example.com", &[])).expect("serializes");
        assert!(json.get("scopes_supported").is_none());
        assert!(json.get("resource_name").is_none());
        assert_eq!(json["resource"], "https://api.example.com");
        assert_eq!(json["authorization_servers"][0], "https://auth.example.com");
        assert_eq!(json["bearer_methods_supported"][0], "header");
    }

    /// RFC 9728 §3.1: a query component is split like a path.
    #[test]
    fn a_query_component_is_split_like_a_path() {
        assert_eq!(
            split_resource("https://api.example.com?tenant=a"),
            ("https://api.example.com", "?tenant=a"),
        );
        assert_eq!(
            meta("https://api.example.com?tenant=a", &[]).metadata_url(),
            "https://api.example.com/.well-known/oauth-protected-resource?tenant=a",
        );
        assert_eq!(
            split_resource("https://api.example.com/mcp?tenant=a"),
            ("https://api.example.com", "/mcp?tenant=a"),
        );
    }

    /// The router hands the route its tail decoded once, without the query, and
    /// the published URL keeps the resource as written.
    #[test]
    fn the_path_the_route_serves_is_held_as_the_route_reads_it() {
        for (resource, published, served) in [
            (
                "https://api.example.com/caf%C3%A9/mcp",
                "/caf%C3%A9/mcp",
                "café/mcp",
            ),
            ("https://api.example.com/a%2Fb", "/a%2Fb", "a/b"),
            (
                "https://api.example.com/mcp/?tenant=a",
                "/mcp/?tenant=a",
                "mcp",
            ),
        ] {
            let meta = meta(resource, &[]);
            assert_eq!(
                meta.metadata_url(),
                format!("https://api.example.com{WELL_KNOWN_PATH}{published}"),
            );
            assert_eq!(meta.resource_path(), served, "{resource}");
        }
    }

    #[test]
    fn the_document_never_leaks_the_internal_challenge_fields() {
        let json = serde_json::to_value(meta("https://api.example.com", &["a"])).expect("json");
        let object = json.as_object().expect("an object");
        assert!(!object.contains_key("challenge"));
        assert!(!object.contains_key("metadata_url"));
    }
}
