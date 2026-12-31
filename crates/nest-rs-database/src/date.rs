//! [`Date`] — a day of the calendar, as a row holds it and a body says it.

use crate::text::TextError;
use crate::timestamp::{Timestamp, cut_from_an_instant};

/// A day of the calendar, in the years 0 to 9999, with no zone: a birthday, a due date.
///
/// It is written one way everywhere, as RFC 3339 writes a date.
///
/// ```
/// use nest_rs_database::__private::Date;
///
/// let due: Date = "2026-12-24".parse()?;
/// assert_eq!(due.to_string(), "2026-12-24");
/// assert!(due < "2027-01-01".parse()?);
/// assert!("2026-02-30".parse::<Date>().is_err());
/// # Ok::<(), nest_rs_database::__private::TextError>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(pub(crate) Timestamp);

const NO_DATE: TextError = TextError("date: one is written `2026-12-24`, in the years 0 to 9999");

impl Date {
    /// The day it is in UTC at `instant`.
    pub fn in_utc(instant: Timestamp) -> Self {
        Self(instant.parted().0)
    }
}

cut_from_an_instant!(Date, "", "T00:00:00Z", NO_DATE, "an RFC 3339 date", "date");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_read_and_written_as_rfc_3339_writes_it() {
        for text in ["2026-12-24", "2000-02-29", "0000-01-01", "9999-12-31"] {
            let date: Date = text.parse().expect(text);
            assert_eq!(date.to_string(), text);
            let json = serde_json::to_string(&date).expect("a text");
            assert_eq!(json, format!("{text:?}"));
            assert_eq!(serde_json::from_str::<Date>(&json).ok(), Some(date));
        }
        for text in [
            "",
            "2026-2-9",
            "2026-02-30",
            "20261224",
            "10000-01-01",
            "-0001-01-01",
            "2026-12-24Z",
            "2026-12-24+01:00",
            "2026-12-24T00:00:00",
            "2026-12-24T00:00:00Z",
            "21:15:00",
            " 2026-12-24",
        ] {
            assert_eq!(text.parse::<Date>(), Err(NO_DATE), "{text}");
        }
    }
}
