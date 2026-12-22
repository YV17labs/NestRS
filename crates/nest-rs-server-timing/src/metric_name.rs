use std::fmt;

use nest_rs_core::__private::is_http_token;

/// A Server-Timing metric's name, declared once as a constant: a `token` of
/// RFC 9110 §5.6.2, so an entry always reaches the header. What varies from one
/// request to the next goes in the entry's description.
///
/// ```
/// use std::time::Duration;
///
/// use nest_rs_server_timing::{MetricName, Timings};
///
/// const DB: MetricName = MetricName::new("db");
///
/// let timings = Timings::default();
/// timings.record_with_desc(DB, "users-fetch", Duration::from_millis(5));
/// assert_eq!(DB.as_str(), "db");
/// ```
///
/// A name outside the grammar is refused, at compile time in a `const`:
///
/// ```compile_fail
/// use nest_rs_server_timing::MetricName;
///
/// const SPACED: MetricName = MetricName::new("bad name");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MetricName(&'static str);

impl MetricName {
    /// The metric named `name`; panics when it is no `token`, which in a
    /// `const` is a compile error.
    pub const fn new(name: &'static str) -> Self {
        assert!(
            is_http_token(name),
            "a Server-Timing metric's name is a token of RFC 9110 §5.6.2: one or more ASCII \
             letters, digits or any of !#$%&'*+-.^_`|~",
        );
        Self(name)
    }

    /// The name, as the header carries it.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for MetricName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_metric_name_is_the_token_the_header_carries() {
        const DB: MetricName = MetricName::new("db");
        assert_eq!(DB.as_str(), "db");
        assert_eq!(DB.to_string(), "db");
    }

    #[test]
    #[should_panic(expected = "a Server-Timing metric's name is a token")]
    fn a_name_outside_the_grammar_is_refused() {
        let spaced = String::from("bad name").leak();
        let _ = MetricName::new(spaced);
    }
}
