//! [`DefaultHeaders`] is the headers a transport writes on an answer that sets
//! none of that name, filled by the edge on what passes it and by a layer
//! outside the edge on what that layer answers itself.

use std::sync::Arc;

use http::StatusCode;
use http::header::{HeaderName, HeaderValue, SERVER, STRICT_TRANSPORT_SECURITY};

use crate::response::Response;

/// The headers a transport writes on an answer that sets none of that name.
#[derive(Clone, Default)]
pub(crate) struct DefaultHeaders {
    every: Arc<[(HeaderName, HeaderValue)]>,
    /// Those of `every` a `304` takes.
    origin_wide: Arc<[(HeaderName, HeaderValue)]>,
}

impl DefaultHeaders {
    pub(crate) fn new(headers: Vec<(HeaderName, HeaderValue)>) -> Self {
        let origin_wide = headers
            .iter()
            .filter(|(name, _)| is_origin_wide(name))
            .cloned()
            .collect();
        Self {
            every: headers.into(),
            origin_wide,
        }
    }

    /// Writes each default `resp` holds none of: a value a handler, a
    /// decorator or a surface set is its own. A `304` takes the origin-wide
    /// ones alone, every other default being its `200`'s to state.
    pub(crate) fn fill(&self, resp: &mut Response) {
        // A `304`'s fields replace the stored response's (RFC 9111 §3.2): a
        // default written there would overwrite the value its `200` stated.
        let defaults = if resp.status() == StatusCode::NOT_MODIFIED {
            &self.origin_wide
        } else {
            &self.every
        };
        let headers = resp.headers_mut();
        for (name, value) in defaults.iter() {
            headers.entry(name).or_insert_with(|| value.clone());
        }
    }
}

/// Whether a default speaks for the origin whatever response carries it: the
/// host's transport policy (RFC 6797 §7.1) and the server's name (RFC 9110
/// §10.2.4). Any other governs the response it is stored with, so a default the
/// family gains stays off a `304` until it is named here.
fn is_origin_wide(name: &HeaderName) -> bool {
    *name == STRICT_TRANSPORT_SECURITY || *name == SERVER
}

#[cfg(test)]
mod tests {
    use http::header::{CACHE_CONTROL, ETAG};

    use super::*;
    use crate::HttpSecurityHeaders;

    /// Every default a transport can resolve, so a field the family gains
    /// joins these tests by itself.
    fn every_default() -> Vec<(HeaderName, HeaderValue)> {
        let mut defaults: Vec<_> = HttpSecurityHeaders {
            cross_origin_embedder_policy: Some("require-corp".to_owned()),
            permissions_policy: Some("geolocation=()".to_owned()),
            content_security_policy: Some("default-src 'self'".to_owned()),
            ..HttpSecurityHeaders::default()
        }
        .headers(true)
        .into_iter()
        .map(|(name, value)| {
            let value = HeaderValue::from_str(&value).expect("a default is a header value");
            (name, value)
        })
        .collect();
        defaults.push((SERVER, HeaderValue::from_static("nestrs")));
        defaults
    }

    fn filled(mut resp: Response) -> Response {
        DefaultHeaders::new(every_default()).fill(&mut resp);
        resp
    }

    fn names(resp: &Response) -> Vec<&str> {
        let mut names: Vec<_> = resp.headers().keys().map(HeaderName::as_str).collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn a_304_takes_only_the_origin_wide_defaults() {
        let not_modified = filled(
            Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(ETAG, HeaderValue::from_static("\"v1\""))
                .finish(),
        );
        assert_eq!(
            names(&not_modified),
            ["etag", "server", "strict-transport-security"]
        );

        let ok = filled(
            Response::builder()
                .header(ETAG, HeaderValue::from_static("\"v1\""))
                .finish(),
        );
        let defaults = every_default();
        for (name, _) in &defaults {
            assert!(ok.headers().contains_key(name), "a 200 lacks `{name}`");
        }
        assert_eq!(names(&ok).len(), defaults.len() + 1);
    }

    #[test]
    fn every_status_but_304_takes_every_default() {
        let defaults = every_default();
        for status in [
            StatusCode::OK,
            StatusCode::NO_CONTENT,
            StatusCode::PARTIAL_CONTENT,
            StatusCode::MOVED_PERMANENTLY,
            StatusCode::FOUND,
            StatusCode::SEE_OTHER,
            StatusCode::TEMPORARY_REDIRECT,
            StatusCode::PERMANENT_REDIRECT,
            StatusCode::BAD_REQUEST,
            StatusCode::NOT_FOUND,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let resp = filled(Response::builder().status(status).finish());
            for (name, value) in &defaults {
                let sent: Vec<_> = resp.headers().get_all(name).iter().collect();
                assert_eq!(sent, [value], "a {status} carries `{name}` once");
            }
        }
    }

    #[test]
    fn a_304_keeps_each_value_it_states() {
        let corp = HeaderName::from_static("cross-origin-resource-policy");
        let resp = filled(
            Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"))
                .header(corp.clone(), HeaderValue::from_static("cross-origin"))
                .header(
                    STRICT_TRANSPORT_SECURITY,
                    HeaderValue::from_static("max-age=0"),
                )
                .finish(),
        );
        assert_eq!(
            names(&resp),
            [
                "cache-control",
                "cross-origin-resource-policy",
                "server",
                "strict-transport-security"
            ]
        );
        assert_eq!(resp.headers()[CACHE_CONTROL], "private, no-cache");
        assert_eq!(resp.headers()[corp], "cross-origin");
        assert_eq!(resp.headers()[STRICT_TRANSPORT_SECURITY], "max-age=0");
        assert_eq!(resp.headers().get_all(CACHE_CONTROL).iter().count(), 1);
        assert_eq!(
            resp.headers()
                .get_all(STRICT_TRANSPORT_SECURITY)
                .iter()
                .count(),
            1
        );
    }
}
