//! [`DefaultHeaders`] is the headers a transport writes on every answer that
//! sets none of that name, filled by the edge on what passes it and by a layer
//! outside the edge on what that layer answers itself.

use std::sync::Arc;

use http::header::{HeaderMap, HeaderName, HeaderValue};

/// The headers a transport writes on every answer that sets none of that name.
#[derive(Clone, Default)]
pub(crate) struct DefaultHeaders(Arc<[(HeaderName, HeaderValue)]>);

impl DefaultHeaders {
    pub(crate) fn new(headers: Vec<(HeaderName, HeaderValue)>) -> Self {
        Self(headers.into())
    }

    /// Writes each default `headers` holds none of: a value a handler, a
    /// decorator or a surface set is its own.
    pub(crate) fn fill(&self, headers: &mut HeaderMap) {
        for (name, value) in self.0.iter() {
            headers.entry(name).or_insert_with(|| value.clone());
        }
    }
}
