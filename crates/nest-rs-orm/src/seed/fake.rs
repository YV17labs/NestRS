//! [`Fake`] — what a factory makes up of a row.

use std::borrow::Cow;
use std::net::{IpAddr, Ipv4Addr};
use std::ops::RangeInclusive;
use std::time::{Duration, SystemTime};

use ::fake::Fake as _;
use ::fake::faker::address::en::{
    BuildingNumber, CityName, CountryCode, CountryName, StreetName, ZipCode,
};
use ::fake::faker::company::en::CompanyName;
use ::fake::faker::job::en::Title;
use ::fake::faker::lorem::en::{Sentence, Sentences, Word};
use ::fake::faker::name::en::{FirstName, LastName};
use ::fake::rand::rngs::ChaCha8Rng;
use ::fake::rand::{Rng as _, RngExt as _, SeedableRng as _};
use aws_lc_rs::digest::{SHA256, digest};
use nest_rs_database::__private::{Date, Decimal, LocalDateTime, Time, Timestamp};
use uuid::{Builder, Uuid};

use super::row_seed::RowSeed;

/// Values made up for one row, the same ones each time the same test or the same seeder makes it.
///
/// No two rows of one test, nor of one command, have the same `email`, `user_name` or `slug`: each ends
/// by the number of its row, after the name of its seeder in one, `jane.doe.posts.0@example.com`: one of
/// more than 32 letters is cut, and ends by a digest of it whole. A row has one of
/// each, whatever else its definition makes up.
/// Nothing made up reaches anyone: a mail goes to `example.com`, a telephone is of the range kept for
/// fiction, an address of those kept for documentation. A range that goes down is its start alone.
///
/// Each type of column has a word that fills it, but a `#[column_group]` and a document, which are the
/// app's own structs.
pub struct Fake {
    seed: [u8; 32],
    values: ChaCha8Rng,
    serial: u64,
    /// The seeder that makes the row, where one does.
    seeder: Option<&'static str>,
}

/// How many letters of a mail's address stand before its `@` at most (RFC 5321, 4.5.3.1.1).
const LONGEST: usize = 64;

/// How many of them the name of a seeder takes, which leaves room for the row's number.
const LONGEST_SEEDER: usize = 32;

/// The three ranges kept for documentation (RFC 5737).
const NETWORKS: [[u8; 3]; 3] = [[192, 0, 2], [198, 51, 100], [203, 0, 113]];

/// Codes of areas whose numbers 555-0100 to 555-0199 are kept for fiction.
const AREAS: [u16; 6] = [202, 303, 415, 512, 617, 808];

impl Fake {
    pub(super) fn of(row: &RowSeed) -> Self {
        Self {
            seed: row.bytes,
            values: ChaCha8Rng::from_seed(row.bytes),
            serial: row.serial,
            seeder: row.seeder,
        }
    }

    /// `Jane Doe`.
    pub fn name(&mut self) -> String {
        format!("{} {}", self.first_name(), self.last_name())
    }

    /// `Jane`.
    pub fn first_name(&mut self) -> String {
        FirstName().fake_with_rng(&mut self.values)
    }

    /// `Doe`.
    pub fn last_name(&mut self) -> String {
        LastName().fake_with_rng(&mut self.values)
    }

    /// `jane.doe.0@example.com`.
    pub fn email(&mut self) -> String {
        format!("{}@example.com", self.marked(1, '.'))
    }

    /// `jane_doe_0`.
    pub fn user_name(&mut self) -> String {
        self.marked(1, '_')
    }

    /// `quick-brown-fox-0`.
    pub fn slug(&mut self) -> String {
        self.marked(2, '-')
    }

    /// `+12025550123`.
    pub fn phone(&mut self) -> String {
        format!("+1{}55501{:02}", self.pick(AREAS), self.number(0_u8..=99))
    }

    /// `voluptatem`.
    pub fn word(&mut self) -> String {
        Word().fake_with_rng(&mut self.values)
    }

    /// Four to nine words, and a dot.
    pub fn sentence(&mut self) -> String {
        Sentence(4..10).fake_with_rng(&mut self.values)
    }

    /// Three to six sentences.
    pub fn paragraph(&mut self) -> String {
        let sentences: Vec<String> = Sentences(3..7).fake_with_rng(&mut self.values);
        sentences.join(" ")
    }

    /// `Doe Group`.
    pub fn company(&mut self) -> String {
        CompanyName().fake_with_rng(&mut self.values)
    }

    /// `Senior Sales Manager`.
    pub fn job(&mut self) -> String {
        Title().fake_with_rng(&mut self.values)
    }

    /// `123 Jane Street`.
    pub fn street(&mut self) -> String {
        let number: String = BuildingNumber().fake_with_rng(&mut self.values);
        let name: String = StreetName().fake_with_rng(&mut self.values);
        format!("{number} {name}")
    }

    /// `Doeville`.
    pub fn city(&mut self) -> String {
        CityName().fake_with_rng(&mut self.values)
    }

    /// `12345`, or `12345-6789`.
    pub fn postcode(&mut self) -> String {
        ZipCode().fake_with_rng(&mut self.values)
    }

    /// `France`.
    pub fn country(&mut self) -> String {
        CountryName().fake_with_rng(&mut self.values)
    }

    /// `FR`, which is not the one [`country`](Self::country) answers.
    pub fn country_code(&mut self) -> String {
        CountryCode().fake_with_rng(&mut self.values)
    }

    /// `203.0.113.7`.
    pub fn ip(&mut self) -> IpAddr {
        let [a, b, c] = self.pick(NETWORKS);
        Ipv4Addr::new(a, b, c, self.number(1_u8..=254)).into()
    }

    /// `https://example.com/quick-brown-fox-0`.
    pub fn url(&mut self) -> String {
        format!("https://example.com/{}", self.marked(2, '-'))
    }

    /// A whole number `among` these, both ends included: `number(1..=100)`.
    pub fn number<N: Copy + Into<i64> + TryFrom<i64>>(&mut self, among: RangeInclusive<N>) -> N {
        let least = *among.start();
        let drawn = self.drawn(least.into()..=(*among.end()).into());
        N::try_from(drawn).unwrap_or(least)
    }

    /// An amount `among` these, both ends included, of two decimals: `amount(1..=500)` is `312.07`.
    pub fn amount(&mut self, among: RangeInclusive<i32>) -> Decimal {
        let cents = |units: &i32| i64::from(*units) * 100;
        let drawn = self.drawn(cents(among.start())..=cents(among.end()));
        // It always holds eleven digits.
        Decimal::new(drawn.into(), 2).unwrap_or_else(|| i64::from(*among.start()).into())
    }

    /// A number from 0 to under 1.
    pub fn fraction(&mut self) -> f64 {
        self.values.random()
    }

    /// True `percent` times in a hundred.
    pub fn boolean(&mut self, percent: u8) -> bool {
        self.number(0_u8..=99) < percent
    }

    /// One of these: `pick([PostStatus::Draft, PostStatus::Published])`.
    pub fn pick<T: Clone, const N: usize>(&mut self, among: [T; N]) -> T {
        const { assert!(N > 0, "`pick` chooses among one value at least") };
        among[self.values.random_range(0..N)].clone()
    }

    /// An instant of the last `days`, the one value that is counted back from now.
    pub fn past_days(&mut self, days: u32) -> Timestamp {
        let most = i64::from(days) * 86_400;
        Timestamp::now() - Duration::from_secs(self.drawn(0..=most).unsigned_abs())
    }

    /// A day of these `years`: `date(1950..=2005)`.
    pub fn date(&mut self, years: RangeInclusive<i32>) -> Date {
        Date::in_utc(self.instant(years))
    }

    /// A time of the day, to the second.
    pub fn time(&mut self) -> Time {
        Time::in_utc(self.instant(2000..=2000))
    }

    /// A date and a time of these `years`, with no zone: `local_date_time(2020..=2030)`.
    pub fn local_date_time(&mut self, years: RangeInclusive<i32>) -> LocalDateTime {
        LocalDateTime::in_utc(self.instant(years))
    }

    /// `count` bytes.
    pub fn bytes(&mut self, count: usize) -> Vec<u8> {
        let mut bytes = vec![0; count];
        self.values.fill_bytes(&mut bytes);
        bytes
    }

    /// A v4, which is not the row's own key: a factory gives that one itself.
    pub fn uuid(&mut self) -> Uuid {
        let mut bytes = [0; 16];
        self.values.fill_bytes(&mut bytes);
        Builder::from_random_bytes(bytes).into_uuid()
    }

    /// The number of the row: its place in its call, a million for each call its test or its seeder
    /// made on the table before. Two seeders of one table give the same ones: in a unique column, the
    /// second takes the rows of the first for its own.
    pub fn serial(&mut self) -> i64 {
        self.serial.try_into().unwrap_or(i64::MAX)
    }

    /// A number `among` these, both ends included.
    fn drawn(&mut self, among: RangeInclusive<i64>) -> i64 {
        let (least, most) = among.into_inner();
        self.values.random_range(least..=most.max(least))
    }

    /// An instant of these `years`, to the second.
    fn instant(&mut self, years: RangeInclusive<i32>) -> Timestamp {
        let (first, last) = years.into_inner();
        let next = last.max(first).saturating_add(1);
        let (first, next) = (Timestamp::of_year(first), Timestamp::of_year(next));
        let within = SystemTime::from(next).duration_since(first.into());
        let within = within.unwrap_or_default().as_secs().saturating_sub(1);
        let past = i64::try_from(within).unwrap_or(i64::MAX);
        first + Duration::from_secs(self.drawn(0..=past).unsigned_abs())
    }

    /// A name or words, in letters `a` to `z`, then what no other row ends by, `between` them. They come
    /// from a `stream` of their own, that a value more in the definition moves none.
    fn marked(&self, stream: u64, between: char) -> String {
        let mut values = ChaCha8Rng::from_seed(self.seed);
        values.set_stream(stream);
        let mut word = || Word().fake_with_rng(&mut values);
        let words: Vec<String> = match stream {
            1 => vec![
                FirstName().fake_with_rng(&mut values),
                LastName().fake_with_rng(&mut values),
            ],
            _ => vec![word(), word(), word()],
        };
        let mark = match self.seeder {
            Some(seeder) => {
                let seeder = shortened(seeder).replace('_', &between.to_string());
                format!("{between}{seeder}{between}{}", self.serial)
            }
            None => format!("{between}{}", self.serial),
        };
        let mut said = String::new();
        for word in words {
            if !said.is_empty() {
                said.push(between);
            }
            let letters = word.chars().filter(char::is_ascii_alphabetic);
            said.extend(letters.map(|letter| letter.to_ascii_lowercase()));
        }
        said.truncate(LONGEST.saturating_sub(mark.len()));
        said + &mark
    }
}

/// The name of a `seeder`, or the start of one that a mail does not hold and a digest of it whole.
fn shortened(seeder: &str) -> Cow<'_, str> {
    if seeder.is_ascii() && seeder.len() <= LONGEST_SEEDER {
        return seeder.into();
    }
    let whole = digest(&SHA256, seeder.as_bytes());
    let mut said: String = seeder.chars().filter(char::is_ascii).take(19).collect();
    said.truncate(said.trim_end_matches('_').len());
    said.push('_');
    said.extend(whole.as_ref()[..6].iter().map(|byte| format!("{byte:02x}")));
    said.into()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use nest_rs_core::with_ambient;

    use super::*;
    use crate::seed::row_seed::{Call, Seeding};

    fn fakes(calls: &[Call], rows: usize) -> impl Iterator<Item = Fake> {
        let each = calls.iter();
        each.flat_map(move |call| (0..rows).map(|place| Fake::of(&call.row(place))))
    }

    #[test]
    fn no_two_rows_have_one_name_of_their_own() {
        let calls = [Call::on("user"), Call::on("user")];
        let mut held = HashSet::new();
        for mut fake in fakes(&calls, 10_000) {
            for (said, between) in [
                (fake.email(), "."),
                (fake.user_name(), "_"),
                (fake.slug(), "-"),
                (fake.serial().to_string(), ""),
            ] {
                let letters = said.strip_suffix("@example.com").unwrap_or(&said);
                assert!(letters.len() <= LONGEST, "{said}");
                let plain =
                    |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || between.contains(c);
                assert!(letters.chars().all(plain), "{said}");
                assert!(
                    !letters.contains(&between.repeat(2)) || between.is_empty(),
                    "{said}"
                );
                assert!(held.insert(said.clone()), "twice: {said}");
            }
        }
    }

    #[tokio::test]
    async fn a_seeder_marks_its_names_by_its_own() {
        let seeding = Arc::new(Seeding::of("blog_posts"));
        let call = with_ambient(seeding, async { Call::on("user") }).await;
        let mut fake = Fake::of(&call.row(7));
        let email = fake.email();
        assert!(email.ends_with(".blog.posts.7@example.com"), "{email}");
        assert!(fake.user_name().ends_with("_blog_posts_7"));
        assert!(fake.slug().ends_with("-blog-posts-7"));
    }

    #[tokio::test]
    async fn a_long_name_of_a_seeder_is_shortened_and_still_its_own() {
        let long = "posts_of_the_blogs_that_every_one_of_the_editors_of_the_press_reads";
        let longer = "posts_of_the_blogs_that_every_one_of_the_editors_of_the_press_reads_twice";
        let accented = "fêtes";
        let mut held = HashSet::new();
        for seeder in [long, longer, accented, long] {
            let call = with_ambient(Arc::new(Seeding::of(seeder)), async { Call::on("user") });
            let mut fake = Fake::of(&call.await.row(999_999));
            for said in [fake.email(), fake.user_name(), fake.slug()] {
                let letters = said.strip_suffix("@example.com").unwrap_or(&said);
                assert!(letters.len() <= LONGEST && letters.is_ascii(), "{said}");
                assert!(letters.ends_with("999999"), "{said}");
                assert!(!["..", "__", "--"].iter().any(|twice| said.contains(twice)));
                held.insert(said);
            }
        }
        assert_eq!(held.len(), 3 * 3, "the same again for the same: {held:?}");
    }

    #[test]
    fn a_value_more_moves_no_name_of_its_own() {
        let call = Call::on("user");
        let fake = || Fake::of(&call.row(3));
        let own: [fn(&mut Fake) -> String; 4] =
            [Fake::email, Fake::user_name, Fake::slug, Fake::url];
        for (place, name) in own.iter().enumerate() {
            let mut more = fake();
            more.sentence();
            assert_eq!(name(&mut more), name(&mut fake()), "{place}");
        }
    }

    #[test]
    fn what_is_made_up_reaches_no_one() {
        let within = |ip: IpAddr| match ip {
            IpAddr::V4(ip) => ip.is_documentation(),
            IpAddr::V6(_) => false,
        };
        for mut fake in fakes(&[Call::on("user")], 500) {
            let phone = fake.phone();
            assert!(phone.starts_with("+1") && phone.len() == 12, "{phone}");
            assert_eq!(&phone[5..10], "55501", "{phone}");
            assert!(fake.email().ends_with("@example.com"));
            assert!(fake.url().starts_with("https://example.com/"));
            let ip = fake.ip();
            assert!(within(ip), "{ip}");
        }
    }

    #[test]
    fn a_value_stays_in_its_range_and_reaches_its_ends() {
        let mut numbers = HashSet::new();
        let (mut odd, mut picked, mut years) = (0, HashSet::new(), HashSet::new());
        for mut fake in fakes(&[Call::on("user")], 2_000) {
            numbers.insert(fake.number(-1_i16..=2));
            assert_eq!(fake.number(i64::MAX..=i64::MAX), i64::MAX);
            let down = std::ops::RangeInclusive::new(5, 1);
            assert_eq!(fake.number(down), 5, "a range that goes down");
            let _: u32 = fake.number(0..=u32::MAX);
            let amount = fake.amount(-1..=1);
            assert!(
                amount.scale() == 2 && amount.mantissa().abs() <= 100,
                "{amount}"
            );
            assert!((0.0..1.0).contains(&fake.fraction()));
            odd += u32::from(fake.boolean(25));
            assert!(fake.boolean(100) && !fake.boolean(0));
            picked.insert(fake.pick(["a", "b"]));
            let date = fake.date(1999..=2000).to_string();
            years.insert(date[..4].to_owned());
            let local = fake.local_date_time(9999..=i32::MAX).to_string();
            assert!(local.starts_with("9999-"), "{local}");
            let _ = fake.time();
            let now = Timestamp::now();
            let past = fake.past_days(2);
            assert!(past <= Timestamp::now() && past >= now - Duration::from_secs(172_800));
            assert_eq!(fake.bytes(16).len(), 16);
            assert_eq!(fake.uuid().get_version_num(), 4);
        }
        assert_eq!(numbers, HashSet::from([-1, 0, 1, 2]));
        assert!((400..600).contains(&odd), "a quarter of 2000: {odd}");
        assert_eq!(picked.len(), 2);
        assert_eq!(years, ["1999", "2000"].map(str::to_owned).into());
    }

    #[test]
    fn a_text_holds_words() {
        for mut fake in fakes(&[Call::on("user")], 200) {
            for said in [
                fake.name(),
                fake.word(),
                fake.sentence(),
                fake.paragraph(),
                fake.company(),
                fake.job(),
                fake.street(),
                fake.city(),
                fake.postcode(),
                fake.country(),
            ] {
                let left = said.contains(['{', '}', '#', '\n']);
                assert!(!said.trim().is_empty() && !left, "{said:?}");
            }
            assert_eq!(fake.country_code().len(), 2);
        }
    }
}
