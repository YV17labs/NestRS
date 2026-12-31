//! [`Timestamp`] — an instant, as a row holds it and a body says it.

use std::fmt;
use std::ops::{Add, Sub};
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff1::SignedDuration;
use jiff1::civil::DateTime;
use jiff1::fmt::temporal::Pieces;

use crate::text::{TextError, in_text};

/// The microseconds of a day.
const DAY: i64 = 86_400_000_000;

/// What an instant is counted from.
const EPOCH: DateTime = DateTime::constant(1970, 1, 1, 0, 0, 0, 0);

/// An instant, kept to the microsecond a row holds, so one read back equals the one
/// written, in the years 0 to 9999 of UTC, which are those RFC 3339 writes.
///
/// It is written one way everywhere: RFC 3339 in UTC, with the fewest of 0, 3 or 6
/// digits of a second that hold it. A text read is held to RFC 3339 too, whatever its
/// offset, but for a leap second, which no column holds.
/// Another date library is reached through [`SystemTime`].
///
/// ```
/// use std::time::Duration;
///
/// use nest_rs_database::__private::Timestamp;
///
/// let instant: Timestamp = "2026-12-22T22:15:00.25+01:00".parse()?;
/// assert_eq!(instant.to_string(), "2026-12-22T21:15:00.250Z");
/// let later = instant + Duration::from_secs(60);
/// assert_eq!(later.to_string(), "2026-12-22T21:16:00.250Z");
/// # Ok::<(), nest_rs_database::__private::TextError>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

const NO_INSTANT: TextError = TextError(
    "instant: one is written in RFC 3339, such as `2026-12-22T21:15:00Z`, with no leap second, \
     and falls in the years 0 to 9999 in UTC",
);

impl Timestamp {
    /// `0000-01-01T00:00:00Z`, in microseconds from 1970.
    pub(crate) const FIRST: Self = Self(-62_167_219_200_000_000);
    /// `9999-12-31T23:59:59.999999Z`.
    pub(crate) const LAST: Self = Self(253_402_300_799_999_999);

    /// The instant it is.
    pub fn now() -> Self {
        Self::clamped(jiff1::Timestamp::now().as_microsecond())
    }

    /// The first instant of `year` in UTC, or the nearest there is.
    pub fn of_year(year: i32) -> Self {
        let first = |year| DateTime::new(year, 1, 1, 0, 0, 0, 0).ok();
        match i16::try_from(year).ok().and_then(first) {
            Some(first) => Self::from_civil(first),
            None if year < 0 => Self::FIRST,
            None => Self::LAST,
        }
    }

    /// The instant `micros` after 1970, or the nearest there is.
    pub(crate) fn clamped(micros: i64) -> Self {
        Self(micros).clamp(Self::FIRST, Self::LAST)
    }

    /// The instant a clock in UTC shows `there` at, or the nearest there is.
    pub(crate) fn from_civil(there: DateTime) -> Self {
        let since = there.duration_since(EPOCH);
        Self::clamped(since.as_secs() * 1_000_000 + i64::from(since.subsec_micros()))
    }

    /// What a clock in UTC shows at it, to the second: jiff adds a fraction in 128 bits.
    pub(crate) fn civil(self) -> DateTime {
        let seconds = SignedDuration::from_secs(self.0.div_euclid(1_000_000));
        EPOCH.saturating_add(seconds)
    }

    /// The instant `micros` after 1970, where there is one.
    pub(crate) fn from_microsecond(micros: i64) -> Option<Self> {
        let instant = Self(micros);
        (Self::FIRST..=Self::LAST)
            .contains(&instant)
            .then_some(instant)
    }

    pub(crate) fn as_microsecond(self) -> i64 {
        self.0
    }

    /// The midnight its day begins by in UTC, and how far past it the instant is, from 1970.
    pub(crate) fn parted(self) -> (Self, Self) {
        let past = self.0.rem_euclid(DAY);
        (Self(self.0 - past), Self(past))
    }

    /// The instant `since` 1970, cut to the microsecond before it, where there is one.
    fn after(since: SignedDuration) -> Option<Self> {
        let micros = since.as_nanos().div_euclid(1_000);
        Self::from_microsecond(i64::try_from(micros).ok()?)
    }
}

/// `text` with its fraction cut to the microsecond, where RFC 3339 writes one like it: jiff
/// reads other shapes too, and no fraction past nine digits.
fn in_rfc_3339(text: &str) -> Option<String> {
    let like = |held: &str, shape: &str| {
        let mut pairs = held.bytes().zip(shape.bytes());
        held.len() == shape.len()
            && pairs.all(|(byte, shape)| match shape {
                b'0' => byte.is_ascii_digit(),
                letter => byte.eq_ignore_ascii_case(&letter),
            })
    };
    let (seconds, rest) = text.split_at_checked("0000-00-00T00:00:00".len())?;
    let (fraction, offset) = rest.split_at(rest.find(['Z', 'z', '+', '-'])?);
    let whole = fraction.is_empty().then_some("0");
    let digits = fraction.strip_prefix('.').or(whole)?;
    let held = like(seconds, "0000-00-00T00:00:00")
        // jiff reads it as the second before, as Temporal does.
        && !seconds.ends_with(":60")
        && !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (like(offset, "Z") || like(&offset[1..], "00:00") && offset[1..3] < *"24");
    held.then(|| format!("{seconds}.{digits:.6}{offset}"))
}

impl FromStr for Timestamp {
    type Err = TextError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // By its parts: jiff's own instants end at 9999-12-30T22:00:00Z.
        let read = || {
            let text = in_rfc_3339(text)?;
            let said = Pieces::parse(&text).ok()?;
            let there = said.date().to_datetime(said.time()?).duration_since(EPOCH);
            let offset = said.to_numeric_offset()?.seconds();
            Self::after(there.checked_sub(SignedDuration::from_secs(offset.into()))?)
        };
        read().ok_or(NO_INSTANT)
    }
}

impl TryFrom<SystemTime> for Timestamp {
    type Error = TextError;

    fn try_from(time: SystemTime) -> Result<Self, Self::Error> {
        let since = SignedDuration::system_until(UNIX_EPOCH, time).ok();
        since.and_then(Self::after).ok_or(NO_INSTANT)
    }
}

impl From<Timestamp> for SystemTime {
    fn from(instant: Timestamp) -> Self {
        let micros = instant.as_microsecond();
        let away = Duration::from_micros(micros.unsigned_abs());
        if micros < 0 {
            UNIX_EPOCH - away
        } else {
            UNIX_EPOCH + away
        }
    }
}

/// The last instant there is, where the sum falls past it.
impl Add<Duration> for Timestamp {
    type Output = Self;

    fn add(self, by: Duration) -> Self {
        let by = i64::try_from(by.as_micros()).unwrap_or(i64::MAX);
        Self(self.0.saturating_add(by)).min(Self::LAST)
    }
}

/// The first instant there is, where the difference falls before it.
impl Sub<Duration> for Timestamp {
    type Output = Self;

    fn sub(self, by: Duration) -> Self {
        let by = i64::try_from(by.as_micros()).unwrap_or(i64::MAX);
        Self(self.0.saturating_sub(by)).max(Self::FIRST)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let there = self.civil();
        match self.0.rem_euclid(1_000_000) {
            0 => write!(f, "{there}Z"),
            micros if micros % 1_000 == 0 => write!(f, "{there}.{:03}Z", micros / 1_000),
            micros => write!(f, "{there}.{micros:06}Z"),
        }
    }
}

in_text!(Timestamp, "an RFC 3339 instant", "format": "date-time");

/// `$type`, kept as the instant whose text is its own between `$before` and `$after`: the
/// grammar, the microsecond and the years are [`Timestamp`]'s. A text that is none is
/// `$none`, a body holding no text is told that `$expected` was, and its schema's format is
/// `$format`.
macro_rules! cut_from_an_instant {
    ($type:ident, $before:literal, $after:literal, $none:ident, $expected:literal, $format:literal) => {
        impl ::std::str::FromStr for $type {
            type Err = $crate::text::TextError;

            fn from_str(text: &str) -> ::std::result::Result<Self, Self::Err> {
                let instant = format!(concat!($before, "{}", $after), text);
                instant.parse().map(Self).map_err(|_| $none)
            }
        }

        impl ::std::fmt::Display for $type {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                let instant = self.0.to_string();
                f.write_str(&instant[$before.len()..instant.len() - $after.len()])
            }
        }

        $crate::text::in_text!($type, $expected, "format": $format);
    };
}

pub(crate) use cut_from_an_instant;

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::date::Date;
    use crate::local_date_time::LocalDateTime;
    use crate::time::Time;

    fn read(text: &str) -> Timestamp {
        text.parse().expect(text)
    }

    #[test]
    fn an_instant_is_written_one_way_whatever_its_offset() {
        for (text, written) in [
            ("2026-12-22T22:15:00+01:00", "2026-12-22T21:15:00Z"),
            ("2026-12-22T21:15:00.25Z", "2026-12-22T21:15:00.250Z"),
            ("2026-12-22T21:15:00.250001Z", "2026-12-22T21:15:00.250001Z"),
            ("1969-12-31T23:59:59.5Z", "1969-12-31T23:59:59.500Z"),
            ("2026-12-22T21:15:00.000Z", "2026-12-22T21:15:00Z"),
            ("2026-12-22t21:15:00z", "2026-12-22T21:15:00Z"),
            ("2026-12-22T21:15:00-00:00", "2026-12-22T21:15:00Z"),
            ("2026-12-22T21:15:00+23:59", "2026-12-21T21:16:00Z"),
            ("0000-01-01T00:00:00Z", "0000-01-01T00:00:00Z"),
            ("9999-12-31T23:59:59.999999Z", "9999-12-31T23:59:59.999999Z"),
        ] {
            let instant = read(text);
            assert_eq!(instant.to_string(), written);
            assert_eq!(format!("{instant:?}"), written);
            let json = serde_json::to_string(&instant).expect("a text");
            assert_eq!(json, format!("{written:?}"));
        }
        for text in ["9999-12-31T23:59:59-00:01", "0000-01-01T00:00:00+00:01"] {
            assert!(text.parse::<Timestamp>().is_err(), "{text}");
        }
        // One second past the last year, and one microsecond before the first.
        for outside in [
            UNIX_EPOCH + Duration::from_secs(253_402_300_800),
            UNIX_EPOCH - Duration::from_micros(62_167_219_200_000_001),
        ] {
            assert_eq!(Timestamp::try_from(outside), Err(NO_INSTANT));
        }
    }

    #[test]
    fn an_instant_is_parted_as_a_clock_in_utc_shows_it() {
        for (text, date, time) in [
            ("2026-12-22T21:15:00.25Z", "2026-12-22", "21:15:00.250"),
            ("1969-12-31T23:59:59Z", "1969-12-31", "23:59:59"),
            ("0000-01-01T00:00:00Z", "0000-01-01", "00:00:00"),
        ] {
            let instant = read(text);
            assert_eq!(Date::in_utc(instant).to_string(), date);
            assert_eq!(Time::in_utc(instant).to_string(), time);
            let local = LocalDateTime::in_utc(instant).to_string();
            assert_eq!(local, format!("{date}T{time}"));
        }
        for (year, first) in [
            (2000, "2000-01-01T00:00:00Z"),
            (-5, "0000-01-01T00:00:00Z"),
            (10_000, "9999-12-31T23:59:59.999999Z"),
            (i32::MAX, "9999-12-31T23:59:59.999999Z"),
        ] {
            assert_eq!(Timestamp::of_year(year), read(first), "{year}");
        }
    }

    #[test]
    fn a_text_rfc_3339_does_not_write_is_refused() {
        for text in [
            "",
            "2026-12-22T21:15:00",
            "-000043-03-15T00:00:00Z",
            "2026-12-22T21Z",
            "2026-12-22T21:15Z",
            "20261222T211500Z",
            "2026-12-22 21:15:00Z",
            "2026-12-22T21:15:00,5Z",
            "2026-12-22T21:15:00.Z",
            "2026-12-22T21:15:00.5é+01:00",
            "2026-12-22T21:15:00+01",
            "2026-12-22T21:15:00+0100",
            "2026-12-22T21:15:00+01:00:30",
            "2026-12-22T21:15:00+25:00",
            "2026-12-22T21:15:00+24:00",
            "2026-12-22T21:15:00+01:60",
            "2026-12-22T21:15:00-08:00[Europe/Paris]",
            "2026-12-22T21:15:00Z[UTC]",
            "2026-12-22T24:00:00Z",
            "2026-02-30T21:15:00Z",
            "2026-12-22T21:15:00Z ",
        ] {
            assert!(text.parse::<Timestamp>().is_err(), "{text}");
        }
    }

    #[test]
    fn a_sixtieth_second_is_refused_and_a_leap_second_too() {
        for text in [
            "2026-12-22T21:15:60Z",
            "2016-12-31T23:59:60Z",
            "2016-12-31T23:59:60.5Z",
        ] {
            assert_eq!(text.parse::<Timestamp>(), Err(NO_INSTANT), "{text}");
        }
    }

    #[test]
    fn every_way_in_keeps_no_more_than_the_microsecond() {
        const FINE: &str = "2026-12-22T21:15:00.123456789Z";
        let nanos = Duration::from_nanos(1_234_567);
        let since = SystemTime::UNIX_EPOCH + nanos;
        for (by, instant, written) in [
            ("from_str", read(FINE), "2026-12-22T21:15:00.123456Z"),
            (
                "json",
                serde_json::from_str(&format!("{FINE:?}")).expect("json"),
                "2026-12-22T21:15:00.123456Z",
            ),
            (
                "a longer fraction",
                read("2026-12-22T21:15:00.1234569999999999999999Z"),
                "2026-12-22T21:15:00.123456Z",
            ),
            (
                "system_time",
                Timestamp::try_from(since).expect("an instant"),
                "1970-01-01T00:00:00.001234Z",
            ),
            ("add", read(FINE) + nanos, "2026-12-22T21:15:00.124690Z"),
            ("sub", read(FINE) - nanos, "2026-12-22T21:15:00.122222Z"),
            (
                "before 1970",
                read("1969-12-31T23:59:59.9999995Z"),
                "1969-12-31T23:59:59.999999Z",
            ),
        ] {
            assert_eq!(instant.to_string(), written, "{by}");
            let there = SystemTime::from(instant);
            assert_eq!(Timestamp::try_from(there), Ok(instant), "{by}");
        }
        let now = Timestamp::now();
        assert_eq!(Timestamp::try_from(SystemTime::from(now)), Ok(now));
    }

    #[test]
    fn a_text_that_is_no_instant_is_refused_and_never_quoted() {
        const MARKED: &str = "marked-2026";
        let refused = MARKED.parse::<Timestamp>().expect_err("no instant");
        let in_json = serde_json::from_str::<Timestamp>(&format!("{MARKED:?}"));
        let in_json = in_json.expect_err("no instant");
        for printed in [
            refused.to_string(),
            format!("{refused:?}"),
            in_json.to_string(),
        ] {
            assert!(!printed.contains("marked"), "{printed}");
        }
        assert!(in_json.to_string().starts_with(&refused.to_string()));
    }

    #[test]
    fn past_the_last_instant_or_the_first_it_stops_there() {
        let last = Timestamp::now() + Duration::MAX;
        assert_eq!(last.to_string(), "9999-12-31T23:59:59.999999Z");
        let first = Timestamp::now() - Duration::MAX;
        assert_eq!(first.to_string(), "0000-01-01T00:00:00Z");
    }
}
