//! [`FormattedDate`], a day or a time in its reader's words.

use std::fmt;

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use icu_calendar::Gregorian;
use icu_datetime::fieldsets::{T, YMD};
use icu_datetime::input::{Date, DateTime as Moment, Time};
use icu_datetime::options::{Length, TimePrecision};
use icu_datetime::{
    DateTimeFormatterLoadError, FixedCalendarDateTimeFormatter, NoCalendarFormatter,
};
use nest_rs_core::__private::current_locale;

use crate::languages::icu;

mod sealed {
    pub trait Sealed {}
}

/// A value holding a day: a [`NaiveDate`], a [`NaiveDateTime`] or a [`DateTime`], read in
/// its own time zone.
#[diagnostic::on_unimplemented(
    message = "`{Self}` holds no day",
    label = "expected a date",
    note = "a day is written from a chrono `NaiveDate`, `NaiveDateTime` or `DateTime`"
)]
pub trait ToDate: sealed::Sealed {
    /// The day.
    #[doc(hidden)]
    fn to_date(&self) -> NaiveDate;
}

/// A value holding a time of day: a [`NaiveTime`], a [`NaiveDateTime`] or a [`DateTime`],
/// read in its own time zone.
#[diagnostic::on_unimplemented(
    message = "`{Self}` holds no time of day",
    label = "expected a time",
    note = "a time is written from a chrono `NaiveTime`, `NaiveDateTime` or `DateTime`"
)]
pub trait ToTime: sealed::Sealed {
    /// The time.
    #[doc(hidden)]
    fn to_time(&self) -> NaiveTime;
}

impl sealed::Sealed for NaiveDate {}
impl sealed::Sealed for NaiveTime {}
impl sealed::Sealed for NaiveDateTime {}
impl<Tz: TimeZone> sealed::Sealed for DateTime<Tz> {}
impl<S: sealed::Sealed> sealed::Sealed for &S {}

impl ToDate for NaiveDate {
    fn to_date(&self) -> NaiveDate {
        *self
    }
}

impl ToDate for NaiveDateTime {
    fn to_date(&self) -> NaiveDate {
        self.date()
    }
}

impl<Tz: TimeZone> ToDate for DateTime<Tz> {
    fn to_date(&self) -> NaiveDate {
        self.date_naive()
    }
}

impl<D: ToDate> ToDate for &D {
    fn to_date(&self) -> NaiveDate {
        (*self).to_date()
    }
}

impl ToTime for NaiveTime {
    fn to_time(&self) -> NaiveTime {
        *self
    }
}

impl ToTime for NaiveDateTime {
    fn to_time(&self) -> NaiveTime {
        self.time()
    }
}

impl<Tz: TimeZone> ToTime for DateTime<Tz> {
    fn to_time(&self) -> NaiveTime {
        self.time()
    }
}

impl<M: ToTime> ToTime for &M {
    fn to_time(&self) -> NaiveTime {
        (*self).to_time()
    }
}

/// A day, a time or both written the reader's way, which [`date`], [`time`] and
/// [`date_time`] make: `December 28, 2026` in English, `28 décembre 2026` in French.
#[derive(Clone, Debug)]
pub struct FormattedDate {
    at: NaiveDateTime,
    says: Says,
    length: Length,
}

/// What of its moment a [`FormattedDate`] writes.
#[derive(Clone, Copy, Debug)]
enum Says {
    Date,
    Time,
    DateTime,
}

/// The day `value` holds, written in the language spoken where the result is printed: a
/// sentence's own, given to [`t!`](crate::t).
///
/// ```
/// use nest_rs_i18n::date;
///
/// let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 28).expect("a day");
/// assert_eq!(date(day).to_string(), "December 28, 2026");
/// assert_eq!(date(day).short().to_string(), "12/28/26");
/// ```
pub fn date(value: impl ToDate) -> FormattedDate {
    FormattedDate::long(value.to_date().and_time(NaiveTime::MIN), Says::Date)
}

/// The time of day `value` holds, to the minute, as [`date`] writes a day.
pub fn time(value: impl ToTime) -> FormattedDate {
    FormattedDate::long(NaiveDate::default().and_time(value.to_time()), Says::Time)
}

/// The day and the time `value` holds, to the minute, as [`date`] writes a day.
pub fn date_time(value: impl ToDate + ToTime) -> FormattedDate {
    FormattedDate::long(value.to_date().and_time(value.to_time()), Says::DateTime)
}

impl FormattedDate {
    fn long(at: NaiveDateTime, says: Says) -> Self {
        Self {
            at,
            says,
            length: Length::Long,
        }
    }

    /// Write the day in digits, `12/28/26`.
    #[must_use]
    pub fn short(mut self) -> Self {
        self.length = Length::Short;
        self
    }
}

/// In the language spoken where it prints, never where it was made. A year past 9999,
/// which no language's data covers, is written as chrono prints it.
impl fmt::Display for FormattedDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let locale = icu(current_locale().as_str());
        let Some(Moment { date, time }) = gregorian(self.at) else {
            return match self.says {
                Says::Date => write!(f, "{}", self.at.date()),
                Says::Time => write!(f, "{}", self.at.time()),
                Says::DateTime => write!(f, "{}", self.at),
            };
        };
        let day = YMD::for_length(self.length);
        match self.says {
            Says::Date => {
                let formatter = FixedCalendarDateTimeFormatter::try_new((&locale).into(), day);
                write!(f, "{}", loaded(formatter).format(&date))
            }
            Says::Time => {
                let hour = T::for_length(self.length).with_time_precision(TimePrecision::Minute);
                let formatter = NoCalendarFormatter::try_new((&locale).into(), hour);
                write!(f, "{}", loaded(formatter).format(&time))
            }
            Says::DateTime => {
                let both = day.with_time_hm();
                let formatter = FixedCalendarDateTimeFormatter::try_new((&locale).into(), both);
                write!(f, "{}", loaded(formatter).format(&Moment { date, time }))
            }
        }
    }
}

fn gregorian(at: NaiveDateTime) -> Option<Moment<Gregorian>> {
    let field = |field: u32| u8::try_from(field).ok();
    Some(Moment {
        date: Date::try_new_gregorian(at.year(), field(at.month())?, field(at.day())?).ok()?,
        time: Time::try_new(field(at.hour())?, field(at.minute())?, 0, 0).ok()?,
    })
}

fn loaded<F>(formatter: Result<F, DateTimeFormatterLoadError>) -> F {
    #[expect(
        clippy::expect_used,
        reason = "the data compiled in falls back to its root, which writes any language it does not know"
    )]
    formatter.expect("the root of every language writes a date")
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;
    use nest_rs_core::__private::{in_locale, unmatched_locale};

    use super::*;

    fn written(tag: &str, value: &FormattedDate) -> String {
        in_locale(unmatched_locale(tag), || value.to_string())
    }

    /// Five past two in the afternoon of 28 December 2026.
    fn afternoon() -> NaiveDateTime {
        let day = NaiveDate::from_ymd_opt(2026, 12, 28).expect("a day");
        day.and_hms_opt(14, 5, 59).expect("a time")
    }

    #[test]
    fn a_moment_is_written_the_way_of_the_language_printing_it() {
        let at = afternoon();
        let values = [
            date(at),
            date(at).short(),
            time(at),
            date_time(at),
            date_time(at).short(),
        ];
        for (tag, expected) in [
            (
                "en",
                [
                    "December 28, 2026",
                    "12/28/26",
                    "2:05\u{202f}PM",
                    "December 28, 2026 at 2:05\u{202f}PM",
                    "12/28/26, 2:05\u{202f}PM",
                ],
            ),
            (
                "fr",
                [
                    "28 décembre 2026",
                    "28/12/2026",
                    "14:05",
                    "28 décembre 2026 à 14:05",
                    "28/12/2026 14:05",
                ],
            ),
            (
                "de",
                [
                    "28. Dezember 2026",
                    "28.12.26",
                    "14:05",
                    "28. Dezember 2026 um 14:05",
                    "28.12.26, 14:05",
                ],
            ),
        ] {
            let said: Vec<String> = values.iter().map(|value| written(tag, value)).collect();
            assert_eq!(said, expected, "{tag}");
        }
    }

    #[test]
    fn a_moment_is_read_in_its_own_time_zone() {
        let paris = FixedOffset::east_opt(3600).expect("an offset");
        let midnight = afternoon().and_utc().with_timezone(&paris);
        assert_eq!(written("fr", &time(midnight)), "15:05");
        let late = NaiveDate::from_ymd_opt(2026, 12, 31)
            .and_then(|day| day.and_hms_opt(23, 30, 0))
            .expect("a time")
            .and_utc()
            .with_timezone(&paris);
        assert_eq!(written("fr", &date_time(late)), "1 janvier 2027 à 00:30");
    }

    #[test]
    fn a_year_no_language_writes_is_written_as_it_prints() {
        let far = NaiveDate::from_ymd_opt(12_026, 1, 2).expect("a day");
        assert_eq!(written("fr", &date(far)), "+12026-01-02");
    }

    #[test]
    fn a_language_no_data_covers_is_written_all_the_same() {
        assert_eq!(written("zz-unknown", &date(afternoon())), "2026 M12 28");
    }
}
