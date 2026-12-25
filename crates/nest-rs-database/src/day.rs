//! [`Day`] — a day of the calendar as one zone lives it.

use std::ops::RangeInclusive;
use std::time::Duration;

use jiff1::civil;
use jiff1::tz::{AmbiguousOffset, TimeZone};

use crate::date::Date;
use crate::text::TextError;
use crate::timestamp::Timestamp;

/// A day of the calendar as one zone lives it, asked of its [`Date`]: 23 or 25 hours where
/// the clocks change, and none at all where the zone skipped it.
///
/// A column of instants is compared with the range of its instants, which an index serves:
///
/// ```
/// use nest_rs_database::__private::{Date, Timestamp};
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Order {
///     id: i64,
///     placed_at: Timestamp,
/// }
///
/// let of_today = Order::placed_at.within(Date::today("Europe/Paris")?.instants());
/// let orders = Repo::<Order>::unscoped().filter(of_today);
///
/// let changed = "2026-03-29".parse::<Date>()?.in_zone("Europe/Paris")?;
/// let instants = changed.instants();
/// assert_eq!(instants.start().to_string(), "2026-03-28T23:00:00Z");
/// assert_eq!(instants.end().to_string(), "2026-03-29T21:59:59.999999Z");
/// # Ok::<(), nest_rs_database::__private::TextError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    date: Date,
    zone: TimeZone,
}

const NO_ZONE: TextError = TextError(
    "zone: one is named by its area and its place in the IANA database, `Europe/Paris`, or is `UTC`",
);

/// What parts an instant from the next, as a row holds them.
const MICROSECOND: Duration = Duration::from_micros(1);

/// The zone `name` in the database the binary holds, never the host's. A name of no area
/// is refused but `UTC`: Postgres reads `CET` as an abbreviation, which has no summer.
pub(crate) fn zone(name: &str) -> Result<TimeZone, TextError> {
    let named = name.contains('/') || name.eq_ignore_ascii_case("UTC");
    let held = jiff_tzdb::get(name).filter(|_| named);
    let zone = held.and_then(|(name, data)| TimeZone::tzif(name, data).ok());
    zone.ok_or(NO_ZONE)
}

impl Date {
    /// The day it is in `zone`, one named by its area and its place in the IANA database, or
    /// `UTC`.
    pub fn today(zone: &str) -> Result<Day, TextError> {
        let zone = self::zone(zone)?;
        let now = zone.to_datetime(jiff1::Timestamp::now());
        let midnight = now.date().to_datetime(civil::Time::midnight());
        Ok(Day {
            date: Self(Timestamp::from_civil(midnight)),
            zone,
        })
    }

    /// This day as `zone` lives it, named as [`today`](Self::today) takes one.
    pub fn in_zone(self, zone: &str) -> Result<Day, TextError> {
        let zone = self::zone(zone)?;
        Ok(Day { date: self, zone })
    }
}

impl Day {
    /// The date it bears.
    pub fn date(&self) -> Date {
        self.date
    }

    /// From its first instant to its last, both in: the microsecond before the next day
    /// starts, or the last instant there is.
    pub fn instants(&self) -> RangeInclusive<Timestamp> {
        let day = self.date.0.civil().date();
        let start = first(&self.zone, day);
        // Its end is in: the last day there is has no instant after it to leave out.
        let last = match day.tomorrow() {
            Ok(next) => first(&self.zone, next) - MICROSECOND,
            // The last date there is, on which no clock changes. The microsecond comes off
            // first, since the sum stops at the last instant there is.
            Err(_) => start + (Duration::from_secs(86_400) - MICROSECOND),
        };
        start..=last
    }
}

/// The first instant of `day` in `zone`, the one after the gap where a clock skips its
/// midnight.
fn first(zone: &TimeZone, day: civil::Date) -> Timestamp {
    let there = day.to_datetime(civil::Time::midnight());
    let midnight = zone.to_ambiguous_timestamp(there);
    let micros = match midnight.offset() {
        // A clock skipping from 23:30 to 00:30 starts the day where it lands.
        AmbiguousOffset::Gap { .. } => {
            let before = midnight.earlier().ok();
            let change = before.and_then(|before| zone.following(before).next());
            change.map(|change| change.timestamp().as_microsecond())
        }
        // By its offset: jiff's own instants end at 9999-12-30T22:00:00Z.
        AmbiguousOffset::Unambiguous { offset } | AmbiguousOffset::Fold { before: offset, .. } => {
            let shown = Timestamp::from_civil(there).as_microsecond();
            Some(shown - i64::from(offset.seconds()) * 1_000_000)
        }
    };
    micros.map_or(Timestamp::LAST, Timestamp::clamped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_runs_from_its_first_instant_to_its_last() {
        let at = |text: &str| -> Timestamp { text.parse().expect(text) };
        for (zone, date, start, end) in [
            // 23 hours, then 25.
            (
                "Europe/Paris",
                "2026-03-29",
                "2026-03-28T23:00:00Z",
                "2026-03-29T21:59:59.999999Z",
            ),
            (
                "Europe/Paris",
                "2026-10-25",
                "2026-10-24T22:00:00Z",
                "2026-10-25T22:59:59.999999Z",
            ),
            // Its midnight does not exist.
            (
                "America/Sao_Paulo",
                "2018-11-04",
                "2018-11-04T03:00:00Z",
                "2018-11-05T01:59:59.999999Z",
            ),
            // Its clock went from 23:30 the day before to 00:30.
            (
                "America/Toronto",
                "1919-03-31",
                "1919-03-31T04:30:00Z",
                "1919-04-01T03:59:59.999999Z",
            ),
            // The zone skipped it: it ends before it starts, and holds nothing.
            (
                "Pacific/Apia",
                "2011-12-30",
                "2011-12-30T10:00:00Z",
                "2011-12-30T09:59:59.999999Z",
            ),
            // The last days there are, and the first.
            (
                "UTC",
                "9999-12-30",
                "9999-12-30T00:00:00Z",
                "9999-12-30T23:59:59.999999Z",
            ),
            (
                "UTC",
                "9999-12-31",
                "9999-12-31T00:00:00Z",
                "9999-12-31T23:59:59.999999Z",
            ),
            (
                "America/Los_Angeles",
                "9999-12-30",
                "9999-12-30T08:00:00Z",
                "9999-12-31T07:59:59.999999Z",
            ),
            (
                "America/Los_Angeles",
                "9999-12-31",
                "9999-12-31T08:00:00Z",
                "9999-12-31T23:59:59.999999Z",
            ),
            (
                "Asia/Tokyo",
                "9999-12-31",
                "9999-12-30T15:00:00Z",
                "9999-12-31T14:59:59.999999Z",
            ),
            (
                "Europe/Paris",
                "0000-01-01",
                "0000-01-01T00:00:00Z",
                "0000-01-01T23:50:38.999999Z",
            ),
        ] {
            let date: Date = date.parse().expect(date);
            let day = date.in_zone(zone).expect(zone);
            assert_eq!(day.date(), date);
            assert_eq!(day.instants(), at(start)..=at(end), "{zone} {date}");
        }

        // The usual "no end" of a row is on a day.
        let last: Date = "9999-12-31".parse().expect("a date");
        let last = last.in_zone("UTC").expect("a zone").instants();
        assert!(last.contains(&(Timestamp::now() + Duration::MAX)));

        // Read before and after it, since midnight may fall between.
        let before = Timestamp::now();
        let today = Date::today("Pacific/Kiritimati").expect("a zone");
        let after = Timestamp::now();
        let instants = today.instants();
        assert!(instants.contains(&before) || instants.contains(&after));

        let unknown = Date::today("Mars/Phobos").expect_err("no zone");
        assert_eq!(unknown, NO_ZONE);
        assert!(!unknown.to_string().contains("Mars"));
    }
}
