//! [`ResourceChallenge`] — completes the `Bearer` challenge of every refusal an
//! HTTP unit answers: the RFC 9728 discovery pointer on a `401`, and the RFC
//! 6750 `insufficient_scope` step-up on a `403` whose token was merely too
//! narrow. What else the refusal's `WWW-Authenticate` holds leaves as it was.
//!
//! It runs at the unit stage of every HTTP unit, where each `401` converges — a
//! guard's denial, the MCP fallback, rmcp, a handler, what the router answers.
//! GraphQL answers `200` + `UNAUTHENTICATED`, so a GraphQL client discovers
//! through the well-known document instead.

use std::sync::Arc;

use nest_rs_core::operation_log::Unit;
use nest_rs_core::{
    Edge, Interceptor, Layer, Next, Outcome, UnitContext, async_trait, interceptor,
};
use nest_rs_guards::__private::is_scope_token;
use nest_rs_guards::{BearerErrorCode, RequiredScopes};
use nest_rs_http::challenge::{BEARER, NoBearerChallenge};
use nest_rs_http::{HeaderMap, HeaderValue, HttpView, Response, StatusCode, header};

use crate::challenge::Challenge;
use crate::metadata::ProtectedResourceMetadata;

/// Infra interceptor brought by
/// [`OAuthResourceModule`](crate::OAuthResourceModule), at the unit stage of
/// every HTTP unit, around its guards.
#[interceptor(stage = unit)]
pub(crate) struct ResourceChallenge {
    #[inject]
    metadata: Arc<ProtectedResourceMetadata>,
}

impl Layer for ResourceChallenge {
    fn serves(&self, unit: Unit) -> bool {
        unit.edge() == Some(Edge::Http)
    }
}

#[async_trait]
impl Interceptor for ResourceChallenge {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        if let Some(response) = HttpView::of(cx)?.response_mut() {
            self.stamp(response);
        }
        outcome
    }
}

impl ResourceChallenge {
    fn stamp(&self, res: &mut Response) {
        match res.status() {
            StatusCode::UNAUTHORIZED => self.stamp_discovery(res),
            StatusCode::FORBIDDEN => self.stamp_insufficient_scope(res),
            _ => {}
        }
    }

    /// The `401` half: where a client obtains the token it lacks (RFC 9728
    /// §5.1). One challenging for other schemes alone asks for no bearer token.
    fn stamp_discovery(&self, res: &mut Response) {
        if res.extensions().get::<NoBearerChallenge>().is_some() {
            return;
        }
        let owed = self.metadata.challenge();
        let headers = res.headers_mut();
        if !complete(headers, owed) && !headers.contains_key(header::WWW_AUTHENTICATE) {
            write(headers, owed);
        }
    }

    /// The `403` half of RFC 6750 §3.1: a token that verified but is too narrow.
    /// Only a response carrying [`RequiredScopes`] qualifies; an ordinary `403`
    /// cannot be fixed by a wider token, so it gets no challenge.
    fn stamp_insufficient_scope(&self, res: &mut Response) {
        let Some(required) = res.extensions().get::<RequiredScopes>() else {
            return;
        };
        if required.is_empty() {
            return;
        }
        let required = required.as_slice().to_vec();

        // A required scope the document never advertises is a dead end for the
        // client; this is the one place both halves are known.
        let advertised = self.metadata.scopes_supported();
        if !advertised.is_empty() {
            let unadvertised: Vec<&str> = required
                .iter()
                .filter(|scope| !advertised.contains(scope))
                .map(String::as_str)
                .collect();
            if !unadvertised.is_empty() {
                tracing::warn!(
                    target: crate::TARGET,
                    scopes = unadvertised.join(" "),
                    reason = "scope_not_advertised",
                    "denied for a scope this resource does not advertise — a client following \
                     the metadata document cannot request it",
                );
            }
        }

        // The scopes are the rule's literals, never a client's value; the edge
        // filed this line already where it stamped the step-up itself.
        if !required.iter().all(|scope| is_scope_token(scope)) && !carries_step_up(res) {
            tracing::warn!(
                target: crate::TARGET,
                scopes = required.join(" "),
                "a required scope is not a scope-token; the challenge is sent without its scope \
                 attribute",
            );
        }
        let owed = self.metadata.insufficient_scope_challenge(&required);
        let headers = res.headers_mut();
        if !complete(headers, &owed) {
            write(headers, &owed);
        }
    }
}

/// Gives each `Bearer` challenge standing in `headers` the parameters of `owed`
/// it does not name, and says whether one stands. One naming its own
/// `resource_metadata` is whole: the scopes of this resource go with its own
/// document, never with another's.
fn complete(headers: &mut HeaderMap, owed: &str) -> bool {
    let header::Entry::Occupied(values) = headers.entry(header::WWW_AUTHENTICATE) else {
        return false;
    };
    let owed = Challenge::listed(owed.as_bytes());
    let mut stands = false;
    for value in values {
        let mut listed = Challenge::listed(value.as_bytes());
        let mut gains = false;
        for challenge in listed.iter_mut().filter(|challenge| challenge.is(BEARER)) {
            stands = true;
            if challenge.parameter(b"resource_metadata").is_none() {
                challenge.complete(&owed);
                gains = true;
            }
        }
        if gains && let Some(completed) = header_value(&Challenge::written(&listed)) {
            *value = completed;
        }
    }
    stands
}

/// Adds `owed` to `headers` as a value of its own, beside any standing.
fn write(headers: &mut HeaderMap, owed: &str) {
    if let Some(value) = header_value(owed.as_bytes()) {
        headers.append(header::WWW_AUTHENTICATE, value);
    }
}

/// `challenge` as a header's value, from its bytes. One no header carries is
/// said and stays out of the line: its pointer holds the resource's URI.
fn header_value(challenge: &[u8]) -> Option<HeaderValue> {
    match HeaderValue::from_bytes(challenge) {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::error!(
                target: crate::TARGET,
                error = %nest_rs_core::error_message(&error),
                "protected resource challenge is not a valid header value",
            );
            None
        }
    }
}

/// Whether `res` already carries RFC 6750 §3.1's `insufficient_scope`
/// challenge, in whichever value.
fn carries_step_up(res: &Response) -> bool {
    let step_up = BearerErrorCode::INSUFFICIENT_SCOPE.as_str().as_bytes();
    res.headers()
        .get_all(header::WWW_AUTHENTICATE)
        .iter()
        .flat_map(|value| Challenge::listed(value.as_bytes()))
        .any(|challenge| challenge.is(BEARER) && challenge.parameter(b"error") == Some(step_up))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `resource_metadata` parameter of [`stamped`]'s resource.
    const POINTER: &str =
        "resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\"";

    fn challenge_for(res: Response) -> Option<String> {
        challenge_advertising(res, Vec::new())
    }

    fn challenge_advertising(res: Response, scopes_supported: Vec<String>) -> Option<String> {
        let left = stamped(res, scopes_supported);
        assert!(left.len() < 2, "one value at most: {left:?}");
        left.first()
            .map(|value| value.to_str().expect("ascii").to_owned())
    }

    /// Every value `res` leaves with under the name, as it stands.
    fn stamped(mut res: Response, scopes_supported: Vec<String>) -> Vec<HeaderValue> {
        let metadata = ProtectedResourceMetadata::new(
            "https://api.example.com".into(),
            vec!["https://auth.example.com".into()],
            scopes_supported,
            vec!["header".into()],
            Default::default(),
        )
        .expect("the path decodes");
        ResourceChallenge {
            metadata: Arc::new(metadata),
        }
        .stamp(&mut res);
        res.headers()
            .get_all(header::WWW_AUTHENTICATE)
            .iter()
            .cloned()
            .collect()
    }

    /// A refusal holding each of `challenges` as a line of its own.
    fn refused(code: StatusCode, challenges: &[&str]) -> Response {
        let mut res = status(code);
        for challenge in challenges {
            res.headers_mut().append(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_bytes(challenge.as_bytes()).expect("a header value"),
            );
        }
        res
    }

    fn status(code: StatusCode) -> Response {
        Response::builder().status(code).finish()
    }

    #[test]
    fn a_bare_bearer_challenge_is_upgraded_to_carry_the_pointer() {
        let res = refused(StatusCode::UNAUTHORIZED, &["Bearer"]);
        assert_eq!(challenge_for(res), Some(format!("Bearer {POINTER}")));
    }

    /// RFC 9110 §5.6.4: a quoted string may hold text outside ASCII, a `realm`
    /// an app writes, in UTF-8 or in Latin-1.
    #[test]
    fn a_bearer_challenge_quoting_text_outside_ascii_keeps_its_bytes_and_gains_the_pointer() {
        for held in [
            "Bearer realm=\"café\"".as_bytes(),
            b"Bearer realm=\"caf\xe9\"".as_slice(),
        ] {
            let mut res = status(StatusCode::UNAUTHORIZED);
            res.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_bytes(held).expect("a header value"),
            );
            let expected = [held, b", ".as_slice(), POINTER.as_bytes()].concat();
            assert_eq!(
                stamped(res, Vec::new()),
                [HeaderValue::from_bytes(&expected).expect("a header value")],
            );
        }
    }

    /// RFC 9110 §11.6.1: a value lists several challenges, and a refusal holds
    /// several values.
    #[test]
    fn the_pointer_joins_each_bearer_challenge_a_list_holds() {
        for (sent, expected) in [
            (
                &["Bearer realm=\"api\", Basic realm=\"api\""][..],
                vec![format!(
                    "Bearer realm=\"api\", {POINTER}, Basic realm=\"api\""
                )],
            ),
            (
                &["Bearer, Basic realm=\"api\""],
                vec![format!("Bearer {POINTER}, Basic realm=\"api\"")],
            ),
            (
                &["Basic realm=\"api\", charset=\"UTF-8\", Bearer error=\"invalid_token\""],
                vec![format!(
                    "Basic realm=\"api\", charset=\"UTF-8\", Bearer error=\"invalid_token\", \
                     {POINTER}"
                )],
            ),
            (
                &["Basic realm=\"api\"", "Bearer"],
                vec![
                    "Basic realm=\"api\"".to_owned(),
                    format!("Bearer {POINTER}"),
                ],
            ),
            (
                &["Bearer", "Basic realm=\"api\""],
                vec![
                    format!("Bearer {POINTER}"),
                    "Basic realm=\"api\"".to_owned(),
                ],
            ),
            (
                &["Bearer error_description=\"no resource_metadata here\""],
                vec![format!(
                    "Bearer error_description=\"no resource_metadata here\", {POINTER}"
                )],
            ),
        ] {
            let res = refused(StatusCode::UNAUTHORIZED, sent);
            assert_eq!(stamped(res, Vec::new()), expected, "{sent:?}");
        }
    }

    /// RFC 9110 §11.2: a challenge names a parameter once, in any case.
    #[test]
    fn a_parameter_the_challenge_names_is_named_once_and_keeps_its_value() {
        const SCOPE: &str = "scope=\"posts:read posts:write\"";
        for (sent, expected) in [
            (
                "Bearer scope=\"posts:read\"",
                format!("Bearer scope=\"posts:read\", {POINTER}"),
            ),
            (
                "Bearer error=\"invalid_token\", Scope=\"audit\"",
                format!("Bearer error=\"invalid_token\", Scope=\"audit\", {POINTER}"),
            ),
            (
                "Bearer error=\"invalid_token\"",
                format!("Bearer error=\"invalid_token\", {POINTER}, {SCOPE}"),
            ),
            (
                "Bearer error_description=\"scope=audit\"",
                format!("Bearer error_description=\"scope=audit\", {POINTER}, {SCOPE}"),
            ),
            (
                "Bearer, DPoP scope=\"audit\"",
                format!("Bearer {POINTER}, {SCOPE}, DPoP scope=\"audit\""),
            ),
        ] {
            let res = refused(StatusCode::UNAUTHORIZED, &[sent]);
            let advertised = vec!["posts:read".into(), "posts:write".into()];
            assert_eq!(stamped(res, advertised), [expected], "{sent}");
        }
    }

    #[test]
    fn a_401_with_no_challenge_at_all_gets_one() {
        assert!(challenge_for(status(StatusCode::UNAUTHORIZED)).is_some());
    }

    #[test]
    fn a_non_401_is_left_alone() {
        assert!(challenge_for(status(StatusCode::FORBIDDEN)).is_none());
        assert!(challenge_for(status(StatusCode::OK)).is_none());
    }

    #[test]
    fn a_scope_denial_names_the_error_and_the_missing_scope() {
        let mut res = status(StatusCode::FORBIDDEN);
        res.extensions_mut()
            .insert(RequiredScopes::new(["posts:write"]));
        let challenge = challenge_for(res).expect("a scope denial carries a challenge");

        assert!(
            challenge.contains("error=\"insufficient_scope\""),
            "{challenge}"
        );
        assert!(challenge.contains("scope=\"posts:write\""), "{challenge}");
        assert!(
            challenge.contains(POINTER),
            "the step-up challenge points at the same document as the 401: {challenge}",
        );
    }

    /// The step-up joins what a handler or the edge wrote, as the pointer does.
    #[test]
    fn a_scope_denial_completes_the_bearer_challenge_standing_and_drops_no_other() {
        const EDGE: &str = "Bearer error=\"insufficient_scope\", scope=\"posts:write\"";
        const BASIC: &str = "Basic realm=\"api\"";
        const ELSEWHERE: &str = "Bearer resource_metadata=\"https://other.example/x\"";
        let whole =
            format!("Bearer error=\"insufficient_scope\", {POINTER}, scope=\"posts:write\"");
        for (sent, expected) in [
            (&[EDGE][..], vec![format!("{EDGE}, {POINTER}")]),
            (
                &["Bearer realm=\"café\""],
                vec![format!(
                    "Bearer realm=\"café\", error=\"insufficient_scope\", {POINTER}, \
                     scope=\"posts:write\""
                )],
            ),
            (&[BASIC], vec![BASIC.to_owned(), whole.clone()]),
            (
                &[BASIC, EDGE],
                vec![BASIC.to_owned(), format!("{EDGE}, {POINTER}")],
            ),
            (&[ELSEWHERE], vec![ELSEWHERE.to_owned()]),
            (&[], vec![whole]),
        ] {
            let mut res = refused(StatusCode::FORBIDDEN, sent);
            res.extensions_mut()
                .insert(RequiredScopes::new(["posts:write"]));
            assert_eq!(stamped(res, Vec::new()), expected, "{sent:?}");
        }
    }

    /// A scope outside the grammar is said once: here for a `403` built by
    /// hand, never again where the edge stamped the step-up and said it.
    #[test]
    fn a_scope_outside_the_grammar_is_said_where_no_edge_said_it() {
        const LEFT_OUT: &str = "a required scope is not a scope-token; the challenge is sent \
                                without its scope attribute";
        let outside = |challenges: &[&str]| {
            let mut res = refused(StatusCode::FORBIDDEN, challenges);
            res.extensions_mut()
                .insert(RequiredScopes::new(["posts write"]));
            res
        };

        let logs = nest_rs_testing::LogCapture::install();
        let hand_built = challenge_for(outside(&[])).expect("a step-up challenge");
        assert!(!hand_built.contains("scope=\""), "{hand_built}");

        for said in [
            &["Bearer error=\"insufficient_scope\""][..],
            &["Bearer error=\"insufficient_scope\", realm=\"café\""],
            &["Basic realm=\"api\"", "Bearer error=\"insufficient_scope\""],
        ] {
            let expected: Vec<String> = said
                .iter()
                .map(|&line| {
                    if line.starts_with(BEARER) {
                        format!("{line}, {POINTER}")
                    } else {
                        line.to_owned()
                    }
                })
                .collect();
            assert_eq!(stamped(outside(said), Vec::new()), expected);
        }

        let event = logs.expect_one(crate::TARGET, LEFT_OUT);
        assert_eq!(event.level, "warn");
    }

    #[test]
    fn an_ordinary_403_gets_no_challenge() {
        assert!(challenge_for(status(StatusCode::FORBIDDEN)).is_none());

        let mut empty = status(StatusCode::FORBIDDEN);
        empty
            .extensions_mut()
            .insert(RequiredScopes::new(Vec::<String>::new()));
        assert!(
            challenge_for(empty).is_none(),
            "an empty requirement would render as `scope=\"\"`",
        );
    }

    #[test]
    fn a_scope_denial_does_not_disturb_the_401_path() {
        let mut res = status(StatusCode::UNAUTHORIZED);
        res.extensions_mut()
            .insert(RequiredScopes::new(["posts:write"]));
        let challenge = challenge_for(res).expect("still a 401 challenge");
        assert!(
            !challenge.contains("insufficient_scope"),
            "a 401 is `no token`, never `too narrow a token`: {challenge}",
        );
    }

    #[test]
    fn an_advertised_scope_and_an_unadvertised_one_both_reach_the_client() {
        let mut res = status(StatusCode::FORBIDDEN);
        res.extensions_mut()
            .insert(RequiredScopes::new(["posts:admin"]));
        let challenge = challenge_advertising(res, vec!["posts:read".into()])
            .expect("the challenge is emitted regardless");
        assert!(challenge.contains("scope=\"posts:admin\""), "{challenge}");
    }

    #[test]
    fn a_foreign_scheme_is_never_replaced() {
        for foreign in ["Basic realm=\"admin\"", "BearerToken realm=\"admin\""] {
            let res = refused(StatusCode::UNAUTHORIZED, &[foreign]);
            assert_eq!(stamped(res, Vec::new()), [foreign]);
        }
    }

    /// RFC 9110 §5.6.1: a list may hold empty elements.
    #[test]
    fn an_empty_element_a_challenge_ends_on_is_left_out() {
        for sent in ["Bearer realm=\"api\" ,", "Bearer realm=\"api\", ,"] {
            let res = refused(StatusCode::UNAUTHORIZED, &[sent]);
            assert_eq!(
                stamped(res, Vec::new()),
                [format!("Bearer realm=\"api\", {POINTER}")],
                "{sent}",
            );
        }
    }

    #[test]
    fn a_richer_bearer_challenge_is_left_intact() {
        const RICHER: &str =
            "Bearer error=\"invalid_token\", resource_metadata=\"https://other.example/x\"";
        let res = refused(StatusCode::UNAUTHORIZED, &[RICHER]);
        assert_eq!(
            stamped(res, vec!["posts:read".into()]),
            [RICHER],
            "this resource's scopes go with its own document",
        );
    }

    #[test]
    fn a_challenge_no_header_carries_is_said_and_never_quoted() {
        let logs = nest_rs_testing::LogCapture::install();
        assert_eq!(header_value(b"Bearer realm=\"client-sent\n\""), None);
        let event = logs.expect_one(
            crate::TARGET,
            "protected resource challenge is not a valid header value",
        );
        assert_eq!(event.level, "error");
        assert!(!event.quotes("client-sent"), "{event:#?}");
    }

    #[test]
    fn the_opt_out_marker_suppresses_the_challenge() {
        let mut res = status(StatusCode::UNAUTHORIZED);
        res.extensions_mut().insert(NoBearerChallenge);
        assert!(challenge_for(res).is_none());
    }
}
