//! A response header the edge composes itself: written, or said.

use http::{HeaderMap, HeaderName, HeaderValue};

/// Set `name` to `value` on an answer's `headers`. A value no header carries
/// leaves them as they were and files one `error` naming the header, never the
/// value, which may hold what a client sent.
pub(crate) fn set_response_header(headers: &mut HeaderMap, name: HeaderName, value: &str) {
    // Bytes: a path is written as its caller spelled it, and `from_str` takes
    // ASCII alone since `http` 1.6.
    match HeaderValue::from_bytes(value.as_bytes()) {
        Ok(value) => {
            headers.insert(name, value);
        }
        Err(error) => tracing::error!(
            target: crate::target::HTTP,
            header = name.as_str(),
            error = %nest_rs_core::error_message(&error),
            "a response header is not a valid header value; the answer goes without it",
        ),
    }
}

#[cfg(test)]
mod tests {
    use http::header::LOCATION;
    use nest_rs_testing::LogCapture;

    use super::*;

    #[test]
    fn a_value_no_header_carries_sets_nothing_and_is_said_without_it() {
        let logs = LogCapture::install();
        let mut headers = HeaderMap::new();
        set_response_header(&mut headers, LOCATION, "/boards/client-sent\nforged");

        assert!(headers.is_empty(), "{headers:?}");
        let filed = logs.expect_one(
            crate::target::HTTP,
            "a response header is not a valid header value; the answer goes without it",
        );
        assert_eq!(filed.level, "error");
        assert_eq!(filed.field("header").as_deref(), Some("location"));
        for quoted in ["client-sent", "forged"] {
            assert!(!filed.quotes(quoted), "{filed:#?}");
        }
    }
}
