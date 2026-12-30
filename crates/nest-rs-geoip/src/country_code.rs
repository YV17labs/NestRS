//! [`CountryCode`] — a country, by its two letters of ISO 3166-1.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// What a vendor writes where it knows no country, one of the codes ISO 3166-1 leaves to
/// whoever uses it.
const NONE: [u8; 2] = *b"ZZ";

/// A country, by its two capital letters of ISO 3166-1, `FR`.
///
/// The letters are not looked up in a list, which would go stale and refuse a code in use
/// that the standard never assigned, Kosovo's `XK`.
///
/// ```
/// use nest_rs_geoip::CountryCode;
///
/// let country: CountryCode = "FR".parse()?;
/// assert_eq!(country.as_str(), "FR");
/// assert!("fr".parse::<CountryCode>().is_err());
/// # Ok::<_, nest_rs_geoip::CountryCodeError>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CountryCode([u8; 2]);

impl CountryCode {
    /// The two letters, `FR`.
    pub fn as_str(&self) -> &str {
        str::from_utf8(&self.0).unwrap_or_default()
    }
}

/// A text that is no country's code. It never says the text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a country's code, two capital letters of ISO 3166-1 such as FR")]
pub struct CountryCodeError(());

impl FromStr for CountryCode {
    type Err = CountryCodeError;

    fn from_str(text: &str) -> Result<Self, CountryCodeError> {
        <[u8; 2]>::try_from(text.as_bytes())
            .ok()
            .filter(|code| code.iter().all(u8::is_ascii_uppercase) && *code != NONE)
            .map(Self)
            .ok_or(CountryCodeError(()))
    }
}

impl From<CountryCode> for String {
    fn from(country: CountryCode) -> Self {
        country.as_str().to_owned()
    }
}

impl fmt::Display for CountryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

impl fmt::Debug for CountryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CountryCode").field(&self.as_str()).finish()
    }
}

impl Serialize for CountryCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// The refusal never says what was written.
impl<'de> Deserialize<'de> for CountryCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Code;

        impl de::Visitor<'_> for Code {
            type Value = CountryCode;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a country's code, two capital letters")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<CountryCode, E> {
                text.parse().map_err(E::custom)
            }
        }

        deserializer.deserialize_str(Code)
    }
}

impl schemars::JsonSchema for CountryCode {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "CountryCode".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": "^[A-Z]{2}$",
            "description": "A country, by its two letters of ISO 3166-1.",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<CountryCode, CountryCodeError> {
        text.parse()
    }

    #[test]
    fn two_capital_letters_are_a_country_whether_the_standard_assigned_them_or_not() {
        for code in ["FR", "XK"] {
            let country = read(code).expect("a country");
            assert_eq!(country.as_str(), code);
            assert_eq!(String::from(country), code);
            assert_eq!(
                format!("{country:>4}|{country:?}"),
                format!("  {code}|CountryCode({code:?})")
            );
        }
    }

    #[test]
    fn anything_else_is_none_and_so_is_the_code_for_an_unknown_one() {
        for text in ["ZZ", "fr", "Fr", "F", "", "FRA", "1A", "É", "-", "F\0"] {
            assert_eq!(read(text), Err(CountryCodeError(())), "{text:?}");
        }
    }

    #[test]
    fn a_country_is_a_json_string_both_ways_and_a_refusal_never_quotes_one() {
        let france = read("FR").expect("a country");
        assert_eq!(serde_json::to_string(&france).expect("written"), r#""FR""#);
        assert_eq!(
            serde_json::from_str::<CountryCode>(r#""FR""#).expect("read"),
            france
        );
        let refused = serde_json::from_str::<CountryCode>(r#""marked""#).expect_err("no country");
        assert_eq!(
            refused.to_string(),
            "not a country's code, two capital letters of ISO 3166-1 such as FR at line 1 column 8"
        );
    }

    #[test]
    fn a_schema_says_the_two_letters_where_the_field_is() {
        #[derive(schemars::JsonSchema)]
        #[expect(dead_code, reason = "read by its schema alone")]
        struct SignedIn {
            country: Option<CountryCode>,
        }

        let schema = schemars::schema_for!(SignedIn);
        assert_eq!(
            schema.as_value()["properties"]["country"],
            serde_json::json!({
                "type": ["string", "null"],
                "pattern": "^[A-Z]{2}$",
                "description": "A country, by its two letters of ISO 3166-1.",
            })
        );
    }
}
