//! The `Link` response header (RFC 8288), for a list that has another page.

use http::{HeaderValue, Uri, header::LINK};

use crate::response::Response;
use crate::router::{percent_encoded, query_encoded};

/// Stamp `Link: <path?query&first=N&after=CURSOR>; rel="next"` onto a page
/// another follows, on `caller`, the URI its caller addressed.
///
/// A relative reference (RFC 8288 §3.1), resolved against the request: an
/// absolute URI would name the client-controlled `Host`. The query is the
/// caller's own, a filter included, but for each `first` and `after` in it,
/// however they are spelled, which this page's replace. A header value that
/// will not build is dropped, never raised.
pub(crate) fn set_next_link(resp: &mut Response, caller: &Uri, first: u64, after: &str) {
    let query = caller.query().unwrap_or_default();
    let kept: String = query
        .split('&')
        .filter(|pair| is_filter(pair))
        .flat_map(|pair| [query_encoded(pair), "&".into()])
        .collect();
    // The path stays as sent, UTF-8 included: a literal segment of a template
    // is matched undecoded.
    let link = format!(
        "<{}?{kept}first={first}&after={}>; rel=\"next\"",
        caller.path(),
        percent_encoded(after),
    );
    if let Ok(value) = HeaderValue::from_str(&link) {
        resp.headers_mut().insert(LINK, value);
    }
}

/// Whether `pair`, of a query, is its caller's to keep: neither empty nor one
/// of the page's own two, its name read as [`Query`](crate::Query) decodes it.
fn is_filter(pair: &str) -> bool {
    form_urlencoded::parse(pair.as_bytes())
        .next()
        .is_some_and(|(name, _)| name != "first" && name != "after")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link_of(caller: &'static str, after: &str) -> String {
        let mut resp = Response::builder().finish();
        set_next_link(&mut resp, &Uri::from_static(caller), 20, after);
        resp.headers()
            .get(LINK)
            .and_then(|value| value.to_str().ok())
            .expect("the header lands on the response")
            .to_owned()
    }

    #[test]
    fn the_next_link_is_the_callers_path_with_the_page_query() {
        let cursor = "018f3f9c-0000-7000-8000-000000000001";
        assert_eq!(
            link_of("/posts", cursor),
            format!("</posts?first=20&after={cursor}>; rel=\"next\""),
        );
        assert_eq!(
            link_of("/api/v1/posts", cursor),
            format!("</api/v1/posts?first=20&after={cursor}>; rel=\"next\""),
        );
        assert_eq!(
            link_of("/posts?after=c0&tag=a%20b&first=5&tag=c", cursor),
            format!("</posts?tag=a%20b&tag=c&first=20&after={cursor}>; rel=\"next\""),
        );
    }

    #[test]
    fn a_cursor_cannot_break_out_of_its_query_value() {
        assert_eq!(
            link_of("/posts", "a b&c>; rel=\"prev\""),
            "</posts?first=20&after=a%20b%26c%3E%3B%20rel%3D%22prev%22>; rel=\"next\"",
        );
    }
}
