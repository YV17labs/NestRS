use std::fmt::Write;
use std::time::Duration;

use nest_rs_core::__private::is_http_token;
use nest_rs_http::HeaderValue;
use nest_rs_http::header::InvalidHeaderValue;

use crate::entry::Entry;

pub(crate) fn format_header(
    entries: &[Entry],
    total: Duration,
) -> Result<HeaderValue, InvalidHeaderValue> {
    let mut buf = String::with_capacity(64);
    for e in entries {
        if !buf.is_empty() {
            buf.push_str(", ");
        }
        write_entry(&mut buf, e);
    }
    if !buf.is_empty() {
        buf.push_str(", ");
    }
    #[expect(
        clippy::let_underscore_must_use,
        reason = "fmt::Write for String never fails"
    )]
    let _ = write!(buf, "total;dur={:.2}", as_millis_f64(total));
    // Bytes: a description's UTF-8 is a quoted-string's `obs-text`, which
    // `from_str` refuses since `http` 1.6.
    HeaderValue::from_bytes(buf.as_bytes())
}

fn write_entry(buf: &mut String, e: &Entry) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "fmt::Write for String never fails"
    )]
    let _ = write!(buf, "{};dur={:.2}", e.name, as_millis_f64(e.dur));
    if let Some(desc) = &e.desc {
        // `server-timing-param-value` is `token / quoted-string` (RFC 9110
        // §5.6.2, §5.6.4); non-token chars require quoting + `\`/`"` escaping.
        if is_http_token(desc) {
            buf.push_str(";desc=");
            buf.push_str(desc);
        } else {
            buf.push_str(";desc=\"");
            for ch in desc.chars() {
                match ch {
                    '"' | '\\' => {
                        buf.push('\\');
                        buf.push(ch);
                    }
                    // A control character is illegal in a quoted-string and would
                    // fail the whole header.
                    _ if ch.is_control() => buf.push(' '),
                    _ => buf.push(ch),
                }
            }
            buf.push('"');
        }
    }
}

fn as_millis_f64(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metric_name::MetricName;

    fn entry(name: &'static str, ms: u64) -> Entry {
        Entry {
            name: MetricName::new(name),
            desc: None,
            dur: Duration::from_millis(ms),
        }
    }

    fn entry_with_desc(name: &'static str, desc: &str, ms: u64) -> Entry {
        Entry {
            name: MetricName::new(name),
            desc: Some(desc.into()),
            dur: Duration::from_millis(ms),
        }
    }

    #[test]
    fn header_includes_total() {
        let h = format_header(&[], Duration::from_millis(12)).unwrap();
        assert!(h.to_str().unwrap().contains("total;dur="));
    }

    #[test]
    fn header_includes_named_entries() {
        let h = format_header(&[entry("db", 5)], Duration::from_millis(20)).unwrap();
        let s = h.to_str().unwrap();
        assert!(s.contains("db;dur=5"));
        assert!(s.contains("total;dur=20"));
    }

    #[test]
    fn token_desc_emits_unquoted() {
        let h = format_header(
            &[entry_with_desc("db", "users-fetch", 5)],
            Duration::from_millis(20),
        )
        .unwrap();
        let s = h.to_str().unwrap();
        assert!(s.contains("db;dur=5.00;desc=users-fetch"));
    }

    #[test]
    fn non_token_desc_is_quoted_and_escaped() {
        let h = format_header(
            &[entry_with_desc("db", r#"users "primary""#, 5)],
            Duration::from_millis(20),
        )
        .unwrap();
        let s = h.to_str().unwrap();
        assert!(s.contains(r#"db;dur=5.00;desc="users \"primary\"""#));
    }

    #[test]
    fn a_control_character_in_a_desc_does_not_cost_the_header() {
        let h = format_header(
            &[entry_with_desc("db", "users\nfetch", 5)],
            Duration::from_millis(20),
        )
        .expect("the header survives a desc it cannot carry verbatim");
        let s = h.to_str().unwrap();
        assert!(s.contains(r#"db;dur=5.00;desc="users fetch""#), "{s}");
        assert!(s.contains("total;dur=20"));
    }

    #[test]
    fn a_description_outside_ascii_leaves_whole() {
        let h = format_header(
            &[entry_with_desc("db", "requête", 5)],
            Duration::from_millis(20),
        )
        .expect("a quoted-string holds UTF-8");
        assert_eq!(
            h.as_bytes(),
            "db;dur=5.00;desc=\"requête\", total;dur=20.00".as_bytes()
        );
    }

    #[test]
    fn multiple_entries_separated_by_comma() {
        let h = format_header(
            &[entry("db", 5), entry("graphql", 3)],
            Duration::from_millis(20),
        )
        .unwrap();
        let s = h.to_str().unwrap();
        assert_eq!(s, "db;dur=5.00, graphql;dur=3.00, total;dur=20.00");
    }
}
