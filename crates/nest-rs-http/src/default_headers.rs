//! [`DefaultHeaders`] is the headers a transport writes on every answer that
//! sets none of that name, filled by the edge on what passes it and by a layer
//! outside the edge on what that layer answers itself.

use std::sync::Arc;

use http::StatusCode;
use http::header::{CACHE_CONTROL, HeaderName, HeaderValue};

use crate::response::Response;

/// The headers a transport writes on every answer that sets none of that name.
#[derive(Clone, Default)]
pub(crate) struct DefaultHeaders(Arc<[(HeaderName, HeaderValue)]>);

impl DefaultHeaders {
    pub(crate) fn new(headers: Vec<(HeaderName, HeaderValue)>) -> Self {
        Self(headers.into())
    }

    /// Writes each default `resp` holds none of: a value a handler, a
    /// decorator or a surface set is its own.
    pub(crate) fn fill(&self, resp: &mut Response) {
        // A `304`'s fields replace the stored response's (RFC 9111 §3.2): a
        // default `Cache-Control` there would overwrite the one its `200` stated.
        let not_modified = resp.status() == StatusCode::NOT_MODIFIED;
        let headers = resp.headers_mut();
        for (name, value) in self.0.iter() {
            if not_modified && *name == CACHE_CONTROL {
                continue;
            }
            headers.entry(name).or_insert_with(|| value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use http::header::{ETAG, X_CONTENT_TYPE_OPTIONS};

    use super::*;

    fn filled(mut resp: Response) -> Response {
        DefaultHeaders::new(vec![
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ])
        .fill(&mut resp);
        resp
    }

    #[test]
    fn a_304_takes_every_default_but_cache_control() {
        let not_modified = filled(
            Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(ETAG, HeaderValue::from_static("\"v1\""))
                .finish(),
        );
        assert!(!not_modified.headers().contains_key(CACHE_CONTROL));
        assert_eq!(not_modified.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");

        let ok = filled(
            Response::builder()
                .header(ETAG, HeaderValue::from_static("\"v1\""))
                .finish(),
        );
        assert_eq!(ok.headers()[CACHE_CONTROL], "no-store");
    }

    #[test]
    fn a_304_stating_its_cache_control_keeps_it() {
        let resp = filled(
            Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"))
                .finish(),
        );
        assert_eq!(resp.headers().get_all(CACHE_CONTROL).iter().count(), 1);
        assert_eq!(resp.headers()[CACHE_CONTROL], "private, no-cache");
    }
}
