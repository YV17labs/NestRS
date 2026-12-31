//! [`Time`] — a time of the day, as a row holds it and a body says it.

use crate::text::TextError;
use crate::timestamp::{Timestamp, cut_from_an_instant};

/// A time of the day, kept to the microsecond, with no day and no zone: when a shop opens.
///
/// It is written one way everywhere, as RFC 3339 writes a time without its offset, with the
/// fewest of 0, 3 or 6 digits of a second that hold it.
///
/// ```
/// use nest_rs_database::__private::Time;
///
/// let opens: Time = "21:15:00.25".parse()?;
/// assert_eq!(opens.to_string(), "21:15:00.250");
/// assert!(opens < "22:00:00".parse()?);
/// assert!("24:00:00".parse::<Time>().is_err());
/// # Ok::<(), nest_rs_database::__private::TextError>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(pub(crate) Timestamp);

const NO_TIME: TextError = TextError("time: one is written `21:15:00`, with no offset");

impl Time {
    /// The time it is in UTC at `instant`.
    pub fn in_utc(instant: Timestamp) -> Self {
        Self(instant.parted().1)
    }
}

cut_from_an_instant!(
    Time,
    "1970-01-01T",
    "Z",
    NO_TIME,
    "an RFC 3339 time with no offset",
    "partial-time"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_read_and_written_as_rfc_3339_writes_it() {
        for (text, written) in [
            ("21:15:00", "21:15:00"),
            ("00:00:00", "00:00:00"),
            ("21:15:00.25", "21:15:00.250"),
            ("23:59:59.9999999", "23:59:59.999999"),
        ] {
            let time: Time = text.parse().expect(text);
            assert_eq!(time.to_string(), written);
            let json = serde_json::to_string(&time).expect("a text");
            assert_eq!(json, format!("{written:?}"));
            assert_eq!(serde_json::from_str::<Time>(&json).ok(), Some(time));
        }
        for text in [
            "",
            "10:00",
            "24:00:00",
            "24:00",
            "9:15:00",
            "21:15:60",
            "21:15:00Z",
            "21:15:00+01:00",
            "21:15:00.",
            "2026-12-24",
            "2026-12-24T21:15:00",
        ] {
            assert_eq!(text.parse::<Time>(), Err(NO_TIME), "{text}");
        }
    }
}
