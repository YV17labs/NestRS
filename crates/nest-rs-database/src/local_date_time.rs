//! [`LocalDateTime`] — a date and a time with no zone, as a row holds them and a body says
//! them.

use crate::text::TextError;
use crate::timestamp::{Timestamp, cut_from_an_instant};

/// A date and a time, kept to the microsecond, in the years 0 to 9999.
///
/// It is no instant: it is what a clock on a wall shows, whoever reads it knowing which
/// zone it hangs in. What happened, or will, at one instant is a
/// [`Timestamp`].
///
/// It is written one way everywhere, as RFC 3339 writes an instant without its offset, with
/// the fewest of 0, 3 or 6 digits of a second that hold it.
///
/// ```
/// use nest_rs_database::__private::LocalDateTime;
///
/// let starts: LocalDateTime = "2026-12-24T21:15:00".parse()?;
/// assert_eq!(starts.to_string(), "2026-12-24T21:15:00");
/// assert!("2026-12-24T21:15:00Z".parse::<LocalDateTime>().is_err());
/// # Ok::<(), nest_rs_database::__private::TextError>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDateTime(pub(crate) Timestamp);

const NO_LOCAL_DATE_TIME: TextError = TextError(
    "local date and time: one is written `2026-12-24T21:15:00`, with no offset, in the years 0 \
     to 9999",
);

impl LocalDateTime {
    /// What a clock in UTC shows at `instant`.
    pub fn in_utc(instant: Timestamp) -> Self {
        Self(instant)
    }
}

cut_from_an_instant!(
    LocalDateTime,
    "",
    "Z",
    NO_LOCAL_DATE_TIME,
    "an RFC 3339 date and time with no offset",
    "partial-date-time"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_date_time_is_read_and_written_as_rfc_3339_writes_it() {
        for (text, written) in [
            ("2026-12-24T21:15:00", "2026-12-24T21:15:00"),
            ("0000-01-01T00:00:00.5", "0000-01-01T00:00:00.500"),
            ("9999-12-31T23:59:59.999999", "9999-12-31T23:59:59.999999"),
        ] {
            let local: LocalDateTime = text.parse().expect(text);
            assert_eq!(local.to_string(), written);
            let json = serde_json::to_string(&local).expect("a text");
            assert_eq!(json, format!("{written:?}"));
            let read = serde_json::from_str::<LocalDateTime>(&json);
            assert_eq!(read.ok(), Some(local));
        }
        for text in [
            "",
            "2026-12-24",
            "21:15:00",
            "2026-12-24T21:15",
            "2026-12-24T24:00:00",
            "2026-12-24T21:15:60",
            "2026-02-30T21:15:00",
            "2026-12-24 21:15:00",
            "2026-12-24T21:15:00Z",
            "2026-12-24T21:15:00+01:00",
        ] {
            let refused = text.parse::<LocalDateTime>();
            assert_eq!(refused, Err(NO_LOCAL_DATE_TIME), "{text}");
        }
    }
}
