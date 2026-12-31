//! Covers `Node::decide`: what a condition is of a row in memory is what the server finds it.

use nest_rs_core::Secret;
use nest_rs_database::__private::{
    Changeset, Column, ColumnType, Condition, Date, Decimal, Entity, ErasedCondition, Json, Listed,
    LocalDateTime, Ranked, Time, Timestamp, Truth, Whole,
};
use nest_rs_database::TransactionPolicy;
use nest_rs_orm::__private::{Repo, RepoError};
use nest_rs_orm_macros::{column_enum, column_group, column_type, condition, entity};
use std::collections::BTreeSet;
use std::net::IpAddr;
use uuid::Uuid;

use crate::blog::{For, unit_under};
use crate::lab::Lab;

#[column_enum]
enum Mood {
    Glad,
    Sad,
}

#[column_type(i64)]
#[derive(PartialEq)]
struct Votes(i64);

impl TryFrom<i64> for Votes {
    type Error = &'static str;

    fn try_from(votes: i64) -> Result<Self, Self::Error> {
        if votes < 0 {
            Err("a negative")
        } else {
            Ok(Self(votes))
        }
    }
}

#[column_group]
struct Address {
    city: String,
    floor: Option<i32>,
}

/// One column of each type, twice, and once more where it may be null.
#[entity]
struct Sample {
    id: i64,
    uuid: Uuid,
    uuid_too: Uuid,
    uuid_maybe: Option<Uuid>,
    text: String,
    text_too: String,
    text_maybe: Option<String>,
    tiny: i8,
    tiny_too: i8,
    tiny_maybe: Option<i8>,
    small: i16,
    small_too: i16,
    small_maybe: Option<i16>,
    int: i32,
    int_too: i32,
    int_maybe: Option<i32>,
    big: i64,
    big_too: i64,
    big_maybe: Option<i64>,
    flag: bool,
    flag_too: bool,
    flag_maybe: Option<bool>,
    real: f32,
    real_too: f32,
    real_maybe: Option<f32>,
    double: f64,
    double_too: f64,
    double_maybe: Option<f64>,
    decimal: Decimal,
    decimal_too: Decimal,
    decimal_maybe: Option<Decimal>,
    instant: Timestamp,
    instant_too: Timestamp,
    instant_maybe: Option<Timestamp>,
    day: Date,
    day_too: Date,
    day_maybe: Option<Date>,
    hour: Time,
    hour_too: Time,
    hour_maybe: Option<Time>,
    local: LocalDateTime,
    local_too: LocalDateTime,
    local_maybe: Option<LocalDateTime>,
    ip: IpAddr,
    ip_too: IpAddr,
    ip_maybe: Option<IpAddr>,
    bytes: Vec<u8>,
    bytes_too: Vec<u8>,
    bytes_maybe: Option<Vec<u8>>,
    list: Vec<i64>,
    list_too: Vec<i64>,
    list_maybe: Option<Vec<i64>>,
    secret: Secret<String>,
    secret_too: Secret<String>,
    secret_maybe: Option<Secret<String>>,
    mood: Mood,
    mood_too: Mood,
    mood_maybe: Option<Mood>,
    votes: Votes,
    votes_too: Votes,
    votes_maybe: Option<Votes>,
    home: Address,
    away: Option<Address>,
    document: Option<Json<Vec<i64>>>,
    texts: Vec<String>,
    texts_maybe: Option<Vec<String>>,
    doubles: Vec<f64>,
    doubles_maybe: Option<Vec<f64>>,
    #[column(generated)]
    double_int: i64,
}

/// SplitMix64: what is drawn is the same at every run.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut drawn = self.0;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        drawn ^ (drawn >> 31)
    }

    /// One of the `count` first numbers.
    fn below(&mut self, count: u64) -> u64 {
        self.next() % count
    }

    fn one<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize].clone()
    }

    fn maybe<T>(&mut self, drawn: impl FnOnce(&mut Self) -> T) -> Option<T> {
        (self.below(3) > 0).then(|| drawn(self))
    }

    fn several<T>(&mut self, drawn: impl Fn(&mut Self) -> T) -> Vec<T> {
        (0..self.below(4)).map(|_| drawn(self)).collect()
    }
}

/// A few values of a column's type, near one another and at its ends, so that two are often equal.
trait Drawn: Sized {
    fn drawn(draw: &mut Draw) -> Self;
}

macro_rules! drawn {
    ($($of:ty: $values:expr),+ $(,)?) => {$(
        impl Drawn for $of {
            fn drawn(draw: &mut Draw) -> Self {
                draw.one(&$values)
            }
        }
    )+};
}

macro_rules! parsed {
    ($($of:ty: $values:expr),+ $(,)?) => {$(
        impl Drawn for $of {
            fn drawn(draw: &mut Draw) -> Self {
                draw.one(&$values).parse().expect("one of its texts")
            }
        }
    )+};
}

drawn! {
    Uuid: [Uuid::nil(), Uuid::max(), Uuid::from_u128(1), Uuid::from_u128(1 << 64), Uuid::from_u128(1 << 127)],
    String: ["", "a", "A", "b", "a ", "é", "e\u{301}", "%", "\u{fb01}", "fi"].map(str::to_owned),
    i8: [i8::MIN, -1, 0, 1, i8::MAX],
    i16: [i16::MIN, -1, 0, 1, i16::MAX],
    i32: [i32::MIN, -1, 0, 1, i32::MAX],
    i64: [i64::MIN, -1, 0, 1, i64::MAX],
    bool: [true, false],
    f32: [f32::NEG_INFINITY, -0.0, 0.0, 0.1, f32::from_bits(1), 16_777_216.0, 16_777_217.0, f32::MAX, f32::INFINITY],
    f64: [f64::NEG_INFINITY, -0.0, 0.0, 0.1, 0.1 + 0.2, 0.3, f64::from_bits(1), f64::MAX, f64::INFINITY],
    Vec<u8>: [vec![], vec![0], vec![0, 0], vec![255]],
    Vec<i64>: [vec![], vec![1], vec![1, 2], vec![2, 1], vec![1, 1]],
    Mood: [Mood::Glad, Mood::Sad],
    Votes: [Votes(0), Votes(1), Votes(2)],
}

parsed! {
    Decimal: ["1", "1.0", "1.00", "-1", "0", "-0.0", "0.1", "0.10", "9999999999999999999999999999", "0.0000000000000000000000000001"],
    Timestamp: [
        "1969-12-31T23:59:59.999999Z", "1970-01-01T00:00:00Z", "0000-01-01T00:00:00Z", "9999-12-31T23:59:59.999999Z",
        "2017-01-01T00:00:00Z", "2017-01-01T01:00:00+01:00", "2017-01-01T00:00:00.000001Z",
    ],
    Date: ["0000-01-01", "0001-01-01", "2024-02-29", "2024-03-01", "9999-12-31"],
    Time: ["00:00:00", "12:00:00", "12:00:00.000001", "23:59:59.999999"],
    LocalDateTime: ["0000-01-01T00:00:00", "2024-02-29T00:00:00", "2024-02-29T00:00:00.5", "2024-03-01T00:00:00"],
    IpAddr: ["127.0.0.1", "::1", "::ffff:127.0.0.1", "10.0.0.1"],
}

impl Drawn for Secret<String> {
    fn drawn(draw: &mut Draw) -> Self {
        Self::from(String::drawn(draw))
    }
}

impl Drawn for Address {
    fn drawn(draw: &mut Draw) -> Self {
        Self {
            city: Drawn::drawn(draw),
            floor: draw.maybe(Drawn::drawn),
        }
    }
}

impl Drawn for NewSample {
    fn drawn(draw: &mut Draw) -> Self {
        Self {
            uuid: Drawn::drawn(draw),
            uuid_too: Drawn::drawn(draw),
            uuid_maybe: draw.maybe(Drawn::drawn),
            text: Drawn::drawn(draw),
            text_too: Drawn::drawn(draw),
            text_maybe: draw.maybe(Drawn::drawn),
            tiny: Drawn::drawn(draw),
            tiny_too: Drawn::drawn(draw),
            tiny_maybe: draw.maybe(Drawn::drawn),
            small: Drawn::drawn(draw),
            small_too: Drawn::drawn(draw),
            small_maybe: draw.maybe(Drawn::drawn),
            int: Drawn::drawn(draw),
            int_too: Drawn::drawn(draw),
            int_maybe: draw.maybe(Drawn::drawn),
            big: Drawn::drawn(draw),
            big_too: Drawn::drawn(draw),
            big_maybe: draw.maybe(Drawn::drawn),
            flag: Drawn::drawn(draw),
            flag_too: Drawn::drawn(draw),
            flag_maybe: draw.maybe(Drawn::drawn),
            real: Drawn::drawn(draw),
            real_too: Drawn::drawn(draw),
            real_maybe: draw.maybe(Drawn::drawn),
            double: Drawn::drawn(draw),
            double_too: Drawn::drawn(draw),
            double_maybe: draw.maybe(Drawn::drawn),
            decimal: Drawn::drawn(draw),
            decimal_too: Drawn::drawn(draw),
            decimal_maybe: draw.maybe(Drawn::drawn),
            instant: Drawn::drawn(draw),
            instant_too: Drawn::drawn(draw),
            instant_maybe: draw.maybe(Drawn::drawn),
            day: Drawn::drawn(draw),
            day_too: Drawn::drawn(draw),
            day_maybe: draw.maybe(Drawn::drawn),
            hour: Drawn::drawn(draw),
            hour_too: Drawn::drawn(draw),
            hour_maybe: draw.maybe(Drawn::drawn),
            local: Drawn::drawn(draw),
            local_too: Drawn::drawn(draw),
            local_maybe: draw.maybe(Drawn::drawn),
            ip: Drawn::drawn(draw),
            ip_too: Drawn::drawn(draw),
            ip_maybe: draw.maybe(Drawn::drawn),
            bytes: Drawn::drawn(draw),
            bytes_too: Drawn::drawn(draw),
            bytes_maybe: draw.maybe(Drawn::drawn),
            list: Drawn::drawn(draw),
            list_too: Drawn::drawn(draw),
            list_maybe: draw.maybe(Drawn::drawn),
            secret: Drawn::drawn(draw),
            secret_too: Drawn::drawn(draw),
            secret_maybe: draw.maybe(Drawn::drawn),
            mood: Drawn::drawn(draw),
            mood_too: Drawn::drawn(draw),
            mood_maybe: draw.maybe(Drawn::drawn),
            votes: Drawn::drawn(draw),
            votes_too: Drawn::drawn(draw),
            votes_maybe: draw.maybe(Drawn::drawn),
            home: Drawn::drawn(draw),
            away: draw.maybe(Drawn::drawn),
            document: draw.maybe(|draw| Json(Drawn::drawn(draw))),
            texts: draw.several(Drawn::drawn),
            texts_maybe: draw.maybe(|draw| draw.several(Drawn::drawn)),
            doubles: draw.several(Drawn::drawn),
            doubles_maybe: draw.maybe(|draw| draw.several(Drawn::drawn)),
        }
    }
}

type Asked = Condition<Sample>;

/// What a column of any type is asked: its equalities, and the lists it is in.
fn told<C>(draw: &mut Draw, column: Column<Sample, C>, other: Column<Sample, C>) -> Asked
where
    C: ColumnType<Scalar: Drawn + Listed + Whole>,
{
    let value = |draw: &mut Draw| <C::Scalar as Drawn>::drawn(draw);
    match draw.below(8) {
        0 => column.eq(value(draw)),
        1 => column.ne(value(draw)),
        2 => column.eq(other),
        3 => column.ne(other),
        4 => column.is_in(draw.several(value)),
        5 => column.not_in(draw.several(value)),
        6 => column.is_distinct_from(value(draw)),
        _ => column.is_distinct_from(other),
    }
}

/// The same, and what one that has an order is asked beside.
fn ranked<C>(draw: &mut Draw, column: Column<Sample, C>, other: Column<Sample, C>) -> Asked
where
    C: ColumnType<Scalar: Drawn + Ranked + Whole>,
{
    let value = <C::Scalar as Drawn>::drawn(draw);
    let past = <C::Scalar as Drawn>::drawn(draw);
    match draw.below(10) {
        0 => column.lt(value),
        1 => column.lte(other),
        2 => column.gt(other),
        3 => column.gte(value),
        4 => column.within(value..past),
        5 => column.within(value..=past),
        _ => told(draw, column, other),
    }
}

macro_rules! of_each_type {
    ($draw:ident: $($place:literal $asked:ident $one:ident $too:ident $maybe:ident),+; $($rest:tt)+) => {
        match $draw.below(50) {
            $(
                $place => $asked($draw, Sample::$one, Sample::$too),
                place if place == $place + 20 => match $draw.below(8) {
                    0 => Sample::$maybe.is_null(),
                    1 => Sample::$maybe.is_not_null(),
                    _ => $asked($draw, Sample::$maybe, Sample::$maybe),
                },
            )+
            $($rest)+
        }
    };
}

/// One comparison.
fn comparison(draw: &mut Draw) -> Asked {
    of_each_type! {draw:
        0 ranked uuid uuid_too uuid_maybe,
        1 ranked text text_too text_maybe,
        2 ranked tiny tiny_too tiny_maybe,
        3 ranked small small_too small_maybe,
        4 ranked int int_too int_maybe,
        5 ranked big big_too big_maybe,
        6 ranked flag flag_too flag_maybe,
        7 ranked real real_too real_maybe,
        8 ranked double double_too double_maybe,
        9 ranked decimal decimal_too decimal_maybe,
        10 ranked instant instant_too instant_maybe,
        11 ranked day day_too day_maybe,
        12 ranked hour hour_too hour_maybe,
        13 ranked local local_too local_maybe,
        14 told ip ip_too ip_maybe,
        15 told bytes bytes_too bytes_maybe,
        16 told secret secret_too secret_maybe,
        17 told mood mood_too mood_maybe,
        18 ranked votes votes_too votes_maybe;
        40 => match draw.below(3) {
            0 => Sample::list.eq(Vec::<i64>::drawn(draw)),
            1 => Sample::list_maybe.ne(Sample::list_too),
            _ => Sample::list_maybe.is_null(),
        },
        41 => told(draw, Sample::home.city, Sample::home.city),
        42 => ranked(draw, Sample::away.floor, Sample::away.floor),
        43 => told(draw, Sample::away.city, Sample::away.city),
        44 => Sample::away.is_null(),
        45 => Sample::document.is_null(),
        46 => match draw.below(5) {
            0 => Sample::text.contains("a"),
            1 => Sample::text.ignore_case().eq("a"),
            2 => Sample::list.contains(1),
            3 => Sample::int.is_in(Repo::<Sample>::unscoped().select(Sample::int_too)),
            _ => condition!("{Sample::int} > 0"),
        },
        47 => Sample::double_int.gt(i64::drawn(draw)),
        48 => match draw.below(6) {
            0 => Sample::texts.eq(draw.several(String::drawn)),
            1 => Sample::texts_maybe.ne(Sample::texts),
            2 => Sample::texts_maybe.is_distinct_from(Sample::texts),
            3 => Sample::doubles.eq(draw.several(f64::drawn)),
            4 => Sample::doubles_maybe.ne(Sample::doubles),
            _ => Sample::doubles_maybe.is_null(),
        },
        _ => match draw.below(3) {
            0 => Sample::home.eq(Address::drawn(draw)),
            1 => Sample::away.eq(Address::drawn(draw)),
            _ => !Sample::away.eq(Address::drawn(draw)),
        },
    }
}

/// A condition of `depth` levels at most.
fn drawn(draw: &mut Draw, depth: u32) -> Asked {
    match draw.below(if depth == 0 { 1 } else { 5 }) {
        0 | 1 => comparison(draw),
        2 => drawn(draw, depth - 1) & drawn(draw, depth - 1),
        3 => drawn(draw, depth - 1) | drawn(draw, depth - 1),
        _ => !drawn(draw, depth - 1),
    }
}

/// The statement making the table of a [`Sample`].
fn table() -> String {
    let columns = Sample::info().columns.iter().map(|column| {
        let by = match column.generated {
            true => " GENERATED ALWAYS AS (\"int\"::bigint * 2) STORED",
            false => "",
        };
        let null = if column.nullable { "" } else { " NOT NULL" };
        let collated = match column.name.to_string().as_str() {
            "text" | "text_too" => " COLLATE \"C\"",
            "text_maybe" => " COLLATE \"fr-x-icu\"",
            _ => "",
        };
        format!("\"{}\" {}{collated}{by}{null}", column.name, column.sql)
    });
    let columns: Vec<String> = columns.collect();
    format!(
        "CREATE TYPE mood AS ENUM ('glad', 'sad'); \
         CREATE TABLE sample ({}, PRIMARY KEY (id)); \
         ALTER TABLE sample ALTER id ADD GENERATED ALWAYS AS IDENTITY",
        columns.join(", ")
    )
}

/// As many conditions, over as many rows, that each comparison meets each value of its type.
const CONDITIONS: usize = 3000;
const ROWS: usize = 300;
/// The units asking them side by side.
const UNITS: usize = 8;

#[tokio::test]
async fn a_condition_is_in_memory_what_the_database_finds() {
    let mut lab = Lab::new().await;
    lab.execute(&table()).await;
    let mut draw = Draw(1);
    let rows: Vec<NewSample> = (0..ROWS).map(|_| NewSample::drawn(&mut draw)).collect();
    let written = unit_under(TransactionPolicy::PerUnit, lab.pool(), For::Job, async {
        Repo::<Sample>::unscoped().insert_many(rows).await
    });
    let rows = written.await.expect("the rows");
    let asked: Vec<Asked> = (0..CONDITIONS).map(|_| drawn(&mut draw, 3)).collect();
    let (rows, pool) = (&rows, lab.pool());
    let judged = asked.chunks(CONDITIONS / UNITS).map(|asked| {
        unit_under(
            TransactionPolicy::PerUnit,
            pool.clone(),
            For::Job,
            async move {
                let mut undecidable = 0;
                for condition in asked {
                    undecidable += judge(rows, condition).await?;
                }
                Ok(undecidable)
            },
        )
    });
    let judged = futures_util::future::join_all(judged).await;
    let undecidable: usize = judged.into_iter().map(|it| it.expect("its verdicts")).sum();
    let verdicts = CONDITIONS * ROWS;
    assert!(
        undecidable * 5 <= verdicts,
        "{undecidable} of {verdicts} are left to the database"
    );
}

/// How many of `rows` say nothing alone of `condition`, which its shape then does not tell; what each
/// other says is the server's.
async fn judge(rows: &[Sample], condition: &Asked) -> Result<usize, RepoError> {
    let met = async |condition: Asked| -> Result<BTreeSet<i64>, RepoError> {
        let met = Repo::<Sample>::unscoped().filter(condition);
        Ok(met.select(Sample::id).all().await?.into_iter().collect())
    };
    let yes = met(condition.clone()).await?;
    let no = met(!condition.clone()).await?;
    let held = ErasedCondition::from(condition.clone());
    let mut undecidable = 0;
    for row in rows {
        let truth = held.decide(&|name| {
            let mut held = Changeset::default();
            row.hold(name.field(), &mut held);
            held.held(name).cloned()
        });
        let found = match (yes.contains(&row.id), no.contains(&row.id)) {
            (true, false) => Truth::True,
            (false, true) => Truth::False,
            (false, false) => Truth::Unknown,
            (true, true) => panic!("a condition and its opposite are met by one row"),
        };
        if truth == Truth::Undecidable {
            assert!(!held.is_told(), "of the row {row:?}: {}", text(condition));
            undecidable += 1;
            continue;
        }
        assert_eq!(truth, found, "of the row {row:?}: {}", text(condition));
    }
    Ok(undecidable)
}

fn text(condition: &Asked) -> String {
    let asked = Repo::<Sample>::unscoped().filter(condition.clone());
    let sent = asked.statement().expect("a statement");
    let (_, text) = sent.text().rsplit_once(" WHERE ").expect("a condition");
    text.to_owned()
}
