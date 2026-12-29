//! [`FormattedNumber`], a number in its reader's digits and separators.

use std::fmt;

use fixed_decimal::{Decimal, UnsignedRoundingMode};
use icu_decimal::DecimalFormatter;
use nest_rs_core::__private::current_locale;

use crate::languages::icu;

/// A number written the reader's way, which [`number`] makes: `1,234.5` in English,
/// `1.234,5` in German.
#[derive(Clone, Debug)]
pub struct FormattedNumber {
    printed: String,
    decimals: Option<u8>,
}

/// `value` in the digits it prints, written with the separators of the language spoken
/// where the result is printed: a sentence's own, given to [`t!`](crate::t).
///
/// Any type printing a number is taken, a decimal of any crate included. What prints none,
/// `NaN` say, or prints an exponent, is written as it prints.
///
/// ```
/// use nest_rs_i18n::number;
///
/// assert_eq!(number(1234.5).to_string(), "1,234.5");
/// assert_eq!(number(1234.5).decimals(2).to_string(), "1,234.50");
/// ```
pub fn number(value: impl fmt::Display) -> FormattedNumber {
    FormattedNumber {
        printed: value.to_string(),
        decimals: None,
    }
}

impl FormattedNumber {
    /// Write exactly `decimals` digits after the separator, the last one rounded, a half
    /// away from zero.
    #[must_use]
    pub fn decimals(mut self, decimals: u8) -> Self {
        self.decimals = Some(decimals);
        self
    }
}

/// In the language spoken where it prints, never where it was made.
impl fmt::Display for FormattedNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // An exponent writes in seven characters a number of thousands of digits.
        let has_exponent = self.printed.contains(['e', 'E']);
        let parsed = (!has_exponent).then(|| Decimal::try_from_str(&self.printed).ok());
        let Some(mut number) = parsed.flatten() else {
            return f.write_str(&self.printed);
        };
        if let Some(decimals) = self.decimals {
            let last = -i16::from(decimals);
            number
                .absolute
                .round_with_mode(last, UnsignedRoundingMode::HalfExpand);
            number.absolute.pad_end(last);
        }
        let locale = icu(current_locale().as_str());
        #[expect(
            clippy::expect_used,
            reason = "the data compiled in falls back to its root, which writes any language it does not know"
        )]
        let formatter = DecimalFormatter::try_new((&locale).into(), <_>::default())
            .expect("the root of every language writes a number");
        write!(f, "{}", formatter.format(&number))
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::__private::{in_locale, unmatched_locale};

    use super::*;

    fn written(tag: &str, value: &FormattedNumber) -> String {
        in_locale(unmatched_locale(tag), || value.to_string())
    }

    #[test]
    fn a_number_is_written_the_way_of_the_language_printing_it() {
        let price = number(1_234_567.5).decimals(2);
        for (tag, expected) in [
            ("en", "1,234,567.50"),
            ("fr", "1\u{202f}234\u{202f}567,50"),
            ("fr-CH", "1'234'567,50"),
            ("de", "1.234.567,50"),
            ("hi", "12,34,567.50"),
            ("zz-unknown", "1,234,567.50"),
        ] {
            assert_eq!(written(tag, &price), expected, "{tag}");
        }
    }

    #[test]
    fn its_digits_are_those_it_prints_until_a_call_says_how_many() {
        for (value, decimals, expected) in [
            ("1234.50", None, "1,234.50"),
            ("0.1", None, "0.1"),
            ("0.125", Some(2), "0.13"),
            ("-0.125", Some(2), "-0.13"),
            ("0.1249", Some(2), "0.12"),
            ("7", Some(2), "7.00"),
            ("999.995", Some(2), "1,000.00"),
            ("0.5", Some(0), "1"),
            ("-1234", None, "-1,234"),
        ] {
            let mut value = number(value);
            value.decimals = decimals;
            assert_eq!(written("en", &value), expected, "{value:?}");
        }
    }

    #[test]
    fn what_prints_no_number_is_written_as_it_prints() {
        for value in ["n/a", "", "1 234", "1.2.3", "1e3", "-2.5E10", "1e32767"] {
            assert_eq!(written("fr", &number(value).decimals(2)), value);
        }
        assert_eq!(written("fr", &number(f64::NAN)), "NaN");
        assert_eq!(written("fr", &number(f64::INFINITY)), "inf");
    }
}
