//! [`DefaultHeaders`] is the headers a transport writes on an answer that sets
//! none of that name, whatever its status, filled by the edge on what passes it
//! and by a layer outside the edge on what that layer answers itself.

use std::sync::Arc;

use http::header::{HeaderMap, HeaderName, HeaderValue};

/// The headers a transport writes on an answer that sets none of that name.
///
/// Every status takes them alike, a `304` included, for the reason
/// [`HttpSecurityHeaders`](crate::HttpSecurityHeaders) states.
#[derive(Clone, Default)]
pub(crate) struct DefaultHeaders(Arc<[(HeaderName, HeaderValue)]>);

impl DefaultHeaders {
    pub(crate) fn new(headers: Vec<(HeaderName, HeaderValue)>) -> Self {
        Self(headers.into())
    }

    /// Writes each default `headers` holds none of: a value a handler, a
    /// decorator or a surface set is its own. It is given no status, so a `304`
    /// is filled as its `200` is, which is how a stored copy meets a policy
    /// changed since (`.claude/decisions/default-headers-read-no-status.md`).
    pub(crate) fn fill(&self, headers: &mut HeaderMap) {
        for (name, value) in self.0.iter() {
            headers.entry(name).or_insert_with(|| value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use http::header::{CACHE_CONTROL, X_CONTENT_TYPE_OPTIONS};

    use super::*;

    #[test]
    fn a_default_fills_only_a_name_the_map_holds_none_of() {
        let defaults = DefaultHeaders::new(vec![
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ]);
        let mut headers = HeaderMap::new();
        headers.append(CACHE_CONTROL, HeaderValue::from_static("private"));
        headers.append(CACHE_CONTROL, HeaderValue::from_static("no-cache"));

        defaults.fill(&mut headers);

        let sent = |name: HeaderName| headers.get_all(name).iter().cloned().collect::<Vec<_>>();
        assert_eq!(sent(CACHE_CONTROL), ["private", "no-cache"]);
        assert_eq!(sent(X_CONTENT_TYPE_OPTIONS), ["nosniff"]);
        assert_eq!(headers.len(), 3);
    }
}
