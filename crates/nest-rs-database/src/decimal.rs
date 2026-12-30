//! [`Decimal`] — an exact number, as a row holds it and a body says it.

use std::fmt;
use std::str::FromStr;

use rust_decimal::RoundingStrategy;

use crate::text::{TextError, in_text};

/// An exact number of 28 digits at most, such as a price: one of more is refused, never
/// rounded.
///
/// It keeps the zeros it is written with, which count for nothing where it is compared. A
/// body says it in a text, so that nobody reads money through a float.
///
/// ```
/// use nest_rs_database::__private::Decimal;
///
/// let price: Decimal = "12.50".parse()?;
/// assert_eq!(price.to_string(), "12.50");
/// assert_eq!(price, "12.5".parse()?);
/// assert_eq!(Some(price), Decimal::new(1250, 2));
/// assert_eq!(serde_json::to_string(&price)?, r#""12.50""#);
/// assert!("0.12345678901234567890123456789".parse::<Decimal>().is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Decimal(rust_decimal::Decimal);

const NO_DECIMAL: TextError =
    TextError("decimal: one is written as digits, such as `-12.50`, 28 of them at most");

impl Decimal {
    /// `mantissa`, its last `scale` digits standing after the point, where both take 28
    /// digits at most.
    pub fn new(mantissa: i128, scale: u32) -> Option<Self> {
        let held = mantissa.unsigned_abs() < 10_u128.pow(28);
        let number = rust_decimal::Decimal::try_from_i128_with_scale(mantissa, scale);
        number.ok().filter(|_| held).map(Self)
    }

    /// It with `places` digits at most after the point, as the database rounds one: a half goes away
    /// from zero, `1.005` being `1.01` at two.
    pub fn round(self, places: u32) -> Self {
        let strategy = RoundingStrategy::MidpointAwayFromZero;
        Self(self.0.round_dp_with_strategy(places, strategy))
    }

    /// Its digits, without their point.
    pub fn mantissa(self) -> i128 {
        self.0.mantissa()
    }

    /// How many of its digits stand after the point.
    pub fn scale(self) -> u32 {
        self.0.scale()
    }
}

impl From<i64> for Decimal {
    fn from(whole: i64) -> Self {
        Self(whole.into())
    }
}

impl FromStr for Decimal {
    type Err = TextError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let read = || {
            let digits = text.strip_prefix('-').unwrap_or(text);
            let (whole, part) = match digits.split_once('.') {
                Some((whole, part)) => (whole, Some(part)),
                None => (digits, None),
            };
            let written = |digits: &str| {
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            };
            if !written(whole) || !part.is_none_or(written) {
                return None;
            }
            let mantissa = text.replace('.', "").parse().ok()?;
            Self::new(mantissa, u32::try_from(part.map_or(0, str::len)).ok()?)
        };
        read().ok_or(NO_DECIMAL)
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

in_text!(
    Decimal,
    "a decimal in a text, such as \"12.50\"",
    "pattern": r"^-?\d+(\.\d+)?$"
);

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn a_decimal_rounded_says_no_more_places_than_it_is_asked() {
        for (held, places, rounded) in [
            ("1.005", 2, "1.01"),
            ("-1.005", 2, "-1.01"),
            ("1.0049", 2, "1.00"),
            ("2.5", 0, "3"),
            ("-0.004", 2, "0.00"),
            ("12.5", 2, "12.5"),
            (
                "0.9999999999999999999999999999",
                27,
                "1.000000000000000000000000000",
            ),
        ] {
            let held: Decimal = held.parse().expect(held);
            assert_eq!(held.round(places).to_string(), rounded);
        }
    }

    #[test]
    fn a_decimal_keeps_every_digit_or_is_refused() {
        let read = |text: &str| text.parse::<Decimal>().expect(text);
        for text in [
            "-12345.6780",
            "0",
            "0.00",
            "12.50",
            "9999999999999999999999999999",
            "-0.0000000000000000000000000001",
        ] {
            assert_eq!(read(text).to_string(), text);
            assert_eq!(format!("{:?}", read(text)), text);
        }
        assert_eq!(HashSet::from([read("12.5"), read("12.50")]).len(), 1);
        assert!(read("9.99") < read("10"));
        for text in [
            // 29 digits, which the crate alone takes.
            "10000000000000000000000000000",
            "1.0000000000000000000000000000",
            "0.00000000000000000000000000001",
            "+1",
            "-+1",
            "1e3",
            ".5",
            "5.",
            "-",
            "1,5",
            "1.5.0",
            " 1",
            "NaN",
            "",
        ] {
            let refused = text.parse::<Decimal>().expect_err(text);
            assert_eq!(refused, NO_DECIMAL);
        }
        assert!(NO_DECIMAL.to_string().starts_with("this is no decimal: "));
        assert_eq!(Decimal::new(10_i128.pow(28), 0), None);
        assert_eq!(Decimal::from(i64::MIN).to_string(), i64::MIN.to_string());

        let price = read("12.50");
        let json = serde_json::to_string(&price).expect("a text");
        assert_eq!(json, r#""12.50""#);
        assert_eq!(serde_json::from_str::<Decimal>(&json).ok(), Some(price));
        serde_json::from_str::<Decimal>("12.5").expect_err("a number, read as a float");
    }
}
