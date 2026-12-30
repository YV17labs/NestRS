//! The language of a request: read off `Accept-Language`, said on the answer that
//! depends on it.

mod accept_language;
mod interceptor;

pub(crate) use interceptor::I18nHttpInterceptor;
