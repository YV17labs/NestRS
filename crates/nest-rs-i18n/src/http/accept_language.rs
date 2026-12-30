//! `Accept-Language` ([RFC 9110 §12.5.4](https://www.rfc-editor.org/rfc/rfc9110#section-12.5.4)):
//! the app's language a client prefers.

use nest_rs_core::__private::{Locale, default_locale};
use nest_rs_http::HeaderMap;
use nest_rs_http::header::ACCEPT_LANGUAGE;

/// How many ranges are read: more than a person lists, whatever a client sends.
const READ: usize = 16;

/// The app's language the client prefers: the heaviest range naming one, the first
/// written among equals. `None` where it names none the app speaks.
pub(crate) fn preferred(headers: &HeaderMap) -> Option<Locale> {
    let lines = headers.get_all(ACCEPT_LANGUAGE).iter();
    let ranges = lines
        .filter_map(|line| line.to_str().ok())
        .flat_map(|line| line.split(','))
        .take(READ);
    let mut preferred: Option<(u16, Locale)> = None;
    for range in ranges {
        let (tag, weight) = range.split_once(';').unwrap_or((range, "q=1"));
        let Some(weight) = weight_of(weight) else {
            continue;
        };
        if preferred.is_some_and(|(before, _)| weight <= before) {
            continue;
        }
        let spoken = match tag.trim() {
            "*" => Some(default_locale()),
            tag => Locale::matching(tag),
        };
        preferred = spoken.map(|locale| (weight, locale)).or(preferred);
    }
    preferred.map(|(_, locale)| locale)
}

/// A `q=0.8` in thousandths; `None` where it refuses its range, `q=0`, or is no weight.
fn weight_of(written: &str) -> Option<u16> {
    let (name, value) = written.trim().split_once('=')?;
    if !name.eq_ignore_ascii_case("q") {
        return None;
    }
    let (whole, decimals) = value.split_once('.').unwrap_or((value, ""));
    if decimals.len() > 3 || !decimals.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let digits = decimals.bytes().chain([b'0'; 3]).take(3);
    let thousandths = digits.fold(0, |read, digit| read * 10 + u16::from(digit - b'0'));
    match (whole, thousandths) {
        ("0", 1..) => Some(thousandths),
        ("1", 0) => Some(1000),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::__private::{Wordings, speak};

    use super::*;

    fn asked(lines: &[&str]) -> Option<&'static str> {
        speak(
            vec!["de", "en", "fr", "fr-CA"],
            vec![],
            "de",
            Wordings::new(),
        );
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append(ACCEPT_LANGUAGE, line.parse().unwrap());
        }
        preferred(&headers).map(Locale::as_str)
    }

    #[test]
    fn the_heaviest_range_naming_one_of_the_apps_languages_is_preferred() {
        for (line, spoken) in [
            ("fr", Some("fr")),
            ("fr-CA, fr;q=0.9, en;q=0.8", Some("fr-CA")),
            ("en;q=0.2, fr-BE;q=0.75", Some("fr")),
            ("en ; q=0.9 , fr ; Q=0.9", Some("en")),
            ("pl, es;q=0.9, fr;q=0.001", Some("fr")),
            ("pl, *;q=0.5", Some("de")),
            ("fr;q=0, en;q=0.1", Some("en")),
            ("fr;q=0", None),
            ("pl", None),
            ("", None),
            (
                "fr;level=1, fr;q=2, fr;q=0.1234, fr;q=1.1, fr;q=-1, fr;q=",
                None,
            ),
        ] {
            assert_eq!(asked(&[line]), spoken, "{line}");
        }
        assert_eq!(
            asked(&["pl", "en;q=0.5, fr"]),
            Some("fr"),
            "over every line"
        );
        assert_eq!(asked(&[]), None);
    }

    #[test]
    fn a_client_listing_more_than_a_person_reads_is_read_as_far() {
        let within = format!("{}fr", "pl,".repeat(READ - 1));
        let past = format!("{}fr", "pl,".repeat(READ));
        assert_eq!(asked(&[&within]), Some("fr"));
        assert_eq!(asked(&[&past]), None);
    }
}
