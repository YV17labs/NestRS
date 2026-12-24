//! A [`Value`] in Postgres's binary formats, as a statement binds it and a row holds it.

use std::net::IpAddr;

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::types::Oid;
use sqlx::postgres::{PgArgumentBuffer, PgArguments, PgRow, PgTypeInfo};
use sqlx::{
    Arguments as _, Column as _, Encode, Postgres, Row as _, Type, TypeInfo as _, ValueRef as _,
};

use crate::date::Date;
use crate::decimal::Decimal;
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::local_date_time::LocalDateTime;
use crate::time::Time;
use crate::timestamp::Timestamp;
use crate::value::{SqlType, Value};

/// The OID of `sql`, then its array's.
const fn oids(sql: SqlType) -> (u32, u32) {
    match sql {
        SqlType::Uuid => (2950, 2951),
        SqlType::Text | SqlType::Enum(_) => (25, 1009),
        SqlType::SmallInt => (21, 1005),
        SqlType::Int => (23, 1007),
        SqlType::BigInt => (20, 1016),
        SqlType::Bool => (16, 1000),
        SqlType::Timestamp => (1184, 1185),
        SqlType::Real => (700, 1021),
        SqlType::Double => (701, 1022),
        SqlType::Inet => (869, 1041),
        SqlType::Numeric => (1700, 1231),
        SqlType::Date => (1082, 1182),
        SqlType::Time => (1083, 1183),
        SqlType::LocalDateTime => (1114, 1115),
        SqlType::Bytes => (17, 1001),
        SqlType::Json => (3802, 3807),
        // No array holds another.
        SqlType::Array(item) => (oids(*item).1, 0),
    }
}

/// `varchar`, compared as a `text` is. A `bpchar` is compared without its padding and a
/// `citext` without its case, which a `String` read from one would not say.
const VARCHAR: u32 = 1043;

/// Microseconds from 1970 to 2000, which Postgres counts an instant from.
const FROM_1970: i64 = 946_684_800_000_000;

/// A day in microseconds, a `date` being counted in days.
const DAY: i64 = 86_400_000_000;

/// How many values one statement carries, which the protocol counts in two bytes.
const MOST_VALUES: usize = 65_535;

/// How many MiB the values of one statement take together. Postgres closes the connection
/// on a message of 1 GiB, and the one left holds the lengths of the last nulls and the rest
/// of the message.
const MOST_MIB: usize = 1_023;

/// `values` as a statement carries them, or why it cannot: never a value.
pub(super) fn arguments(values: &[Value]) -> Result<PgArguments, EngineError> {
    if values.len() > MOST_VALUES {
        let said = format!(
            "the statement binds {} values, and one carries {MOST_VALUES} at most: give a list as \
             one, with `is_in`, or ask in parts",
            values.len()
        );
        return Err(EngineError::met(ErrorClass::TooLarge, said));
    }
    let mut arguments = PgArguments::default();
    let too_long = |_| {
        let said = format!(
            "the statement's values are longer, together, than the {MOST_MIB} MiB one carries: ask \
             in parts"
        );
        EngineError::met(ErrorClass::TooLarge, said)
    };
    for value in values {
        let added = arguments.add(Bound(value));
        added.map_err(|met| met.downcast().map_or_else(too_long, |met| *met))?;
    }
    Ok(arguments)
}

struct Bound<'v>(&'v Value);

impl Type<Postgres> for Bound<'_> {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_name("unknown")
    }
}

impl Encode<'_, Postgres> for Bound<'_> {
    fn encode_by_ref(&self, buffer: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        write(self.0, buffer)
    }

    /// Said for a null and a list too, which Postgres would otherwise have to guess.
    fn produces(&self) -> Option<PgTypeInfo> {
        Some(PgTypeInfo::with_oid(Oid(oids(self.0.sql()).0)))
    }
}

/// Write `bytes` after what `out` holds, which is every value bound so far.
fn put(bytes: &[u8], out: &mut Vec<u8>) -> Result<(), BoxDynError> {
    if out.len() + bytes.len() > MOST_MIB << 20 {
        return Err("longer than one message".into());
    }
    out.extend_from_slice(bytes);
    Ok(())
}

/// That no column holds a value, `why` saying what it is: never the value.
fn unwritable(why: &'static str) -> BoxDynError {
    EngineError::met(ErrorClass::Unwritable, why).into()
}

const NAN: &str = "a number is a NaN, which Postgres finds equal to itself and Rust does not: \
                   refuse it where it comes in";

/// The sign of a `numeric` below zero; zero is the other, and what is no number has one of
/// its own.
const NEGATIVE: u16 = 0x4000;

/// Write a `numeric`: how many groups of four digits it has, how many past the first stand
/// before the point, its sign, how many digits stand after the point, then the groups.
fn put_numeric(held: Decimal, out: &mut Vec<u8>) -> Result<(), BoxDynError> {
    let (mantissa, scale) = (held.mantissa(), held.scale());
    let pad = (4 - scale % 4) % 4;
    let mut left = mantissa.unsigned_abs() * 10_u128.pow(pad);
    let mut groups = Vec::new();
    while left > 0 {
        groups.push(u16::try_from(left % 10_000)?);
        left /= 10_000;
    }
    let count = i16::try_from(groups.len())?;
    let weight = count - i16::try_from((scale + pad) / 4)? - 1;
    let sign = if mantissa < 0 { NEGATIVE } else { 0 };
    put(&count.to_be_bytes(), out)?;
    put(&weight.to_be_bytes(), out)?;
    put(&sign.to_be_bytes(), out)?;
    put(&u16::try_from(scale)?.to_be_bytes(), out)?;
    for group in groups.iter().rev() {
        put(&group.to_be_bytes(), out)?;
    }
    Ok(())
}

/// The `numeric` [`put_numeric`] writes, where it is one of 28 digits at most.
fn numeric(bytes: &[u8]) -> Option<Decimal> {
    let (parts, []) = bytes.as_chunks::<2>() else {
        return None;
    };
    let [count, weight, sign, scale, groups @ ..] = parts else {
        return None;
    };
    if usize::from(u16::from_be_bytes(*count)) != groups.len() {
        return None;
    }
    let mut mantissa = 0_i128;
    for group in groups {
        let group = u16::from_be_bytes(*group);
        mantissa = mantissa.checked_mul(10_000)?.checked_add(group.into())?;
    }
    let scale = u16::from_be_bytes(*scale);
    let past = i32::from(i16::from_be_bytes(*weight)) + 1 - i32::try_from(groups.len()).ok()?;
    let shift = 4 * past + i32::from(scale);
    let by = 10_i128.checked_pow(shift.unsigned_abs())?;
    let mantissa = match shift {
        0.. => mantissa.checked_mul(by)?,
        _ if mantissa % by == 0 => mantissa / by,
        _ => return None,
    };
    match u16::from_be_bytes(*sign) {
        0 => Decimal::new(mantissa, scale.into()),
        NEGATIVE => Decimal::new(-mantissa, scale.into()),
        _ => None,
    }
}

/// Whether a text of the document `json` holds a NUL, which it writes as an escape.
fn holds_a_nul(json: &str) -> bool {
    let mut left = json;
    while let Some((_, escaped)) = left.split_once('\\') {
        if escaped.starts_with("u0000") {
            return true;
        }
        let mut letters = escaped.chars();
        letters.next();
        left = letters.as_str();
    }
    false
}

/// How a `jsonb` crosses: the one version of its form, then its text.
const JSONB: u8 = 1;

fn write(value: &Value, out: &mut Vec<u8>) -> Result<IsNull, BoxDynError> {
    match value {
        Value::Null(_) => return Ok(IsNull::Yes),
        Value::Uuid(held) => put(held.as_bytes(), out)?,
        Value::Text(held) => {
            put(held.as_bytes(), out)?;
            if held.contains('\0') {
                return Err(unwritable(
                    "a text holds a NUL, which no column does: refuse it where it comes in",
                ));
            }
        }
        Value::Label(_, held) => put(held.as_bytes(), out)?,
        Value::SmallInt(held) => put(&held.to_be_bytes(), out)?,
        Value::Int(held) => put(&held.to_be_bytes(), out)?,
        Value::BigInt(held) => put(&held.to_be_bytes(), out)?,
        Value::Bool(held) => put(&[u8::from(*held)], out)?,
        Value::Timestamp(held) | Value::LocalDateTime(LocalDateTime(held)) => {
            put(&(held.as_microsecond() - FROM_1970).to_be_bytes(), out)?;
        }
        Value::Real(held) if held.is_nan() => return Err(unwritable(NAN)),
        Value::Double(held) if held.is_nan() => return Err(unwritable(NAN)),
        Value::Real(held) => put(&held.to_be_bytes(), out)?,
        Value::Double(held) => put(&held.to_be_bytes(), out)?,
        // The family, how many bits are said, no network, and the count of its octets.
        Value::Inet(IpAddr::V4(held)) => {
            put(&[2, 32, 0, 4], out)?;
            put(&held.octets(), out)?;
        }
        Value::Inet(IpAddr::V6(held)) => {
            put(&[3, 128, 0, 16], out)?;
            put(&held.octets(), out)?;
        }
        Value::Numeric(held) => put_numeric(*held, out)?,
        Value::Date(held) => {
            let days = (held.0.as_microsecond() - FROM_1970).div_euclid(DAY);
            put(&i32::try_from(days)?.to_be_bytes(), out)?;
        }
        Value::Time(held) => put(&held.0.as_microsecond().to_be_bytes(), out)?,
        Value::Bytes(held) => put(held, out)?,
        Value::Json(None) => {
            return Err(unwritable(
                "a value has no JSON form: a NaN, an infinity, or a document its type refuses to \
                 write",
            ));
        }
        Value::Json(Some(held)) if holds_a_nul(held) => {
            return Err(unwritable(
                "a document holds a NUL, which no column does: refuse it where it comes in",
            ));
        }
        Value::Json(Some(held)) => {
            put(&[JSONB], out)?;
            put(held.as_bytes(), out)?;
        }
        Value::List(item, held) => {
            // One dimension, no null said, the type, the count, and the first index.
            put(&1_i32.to_be_bytes(), out)?;
            put(&0_i32.to_be_bytes(), out)?;
            put(&oids(**item).0.to_be_bytes(), out)?;
            put(&i32::try_from(held.len())?.to_be_bytes(), out)?;
            put(&1_i32.to_be_bytes(), out)?;
            for value in held {
                let start = out.len() + 4;
                put(&[0; 4], out)?;
                let length = match write(value, out)? {
                    IsNull::Yes => -1,
                    IsNull::No => i32::try_from(out.len() - start)?,
                };
                out[start - 4..start].copy_from_slice(&length.to_be_bytes());
            }
        }
    }
    Ok(IsNull::No)
}

/// The values of `row`, one of `entity`'s, after `values`, or why one is read by no field:
/// never the value.
pub(super) fn read(
    row: &PgRow,
    entity: &EntityInfo,
    values: &mut Vec<Value>,
) -> Result<(), EngineError> {
    let columns = row.columns().iter().zip(entity.columns).enumerate();
    for (place, (holds, column)) in columns {
        let info = holds.type_info();
        if !is(info, column.sql) {
            return Err(entity.unreadable(place, info.name().to_lowercase()));
        }
        let held = row.try_get_raw(place);
        if held.as_ref().is_ok_and(|held| held.is_null()) {
            values.push(Value::Null(column.sql));
            continue;
        }
        let bytes = held.ok().and_then(|held| held.as_bytes().ok());
        let bytes = bytes.ok_or(UNWRITTEN);
        let read = bytes.and_then(|bytes| value(column.sql, bytes));
        values.push(read.map_err(|holds| entity.unreadable(place, holds))?);
    }
    Ok(())
}

/// Whether a column of type `info` is one a field reading `sql` reads.
fn is(info: &PgTypeInfo, sql: SqlType) -> bool {
    let oid = info.oid().map(|oid| oid.0);
    oid == Some(oids(sql).0) || sql == SqlType::Text && oid == Some(VARCHAR)
}

/// What a column holds whose bytes are none its type writes.
const UNWRITTEN: &str = "what its type does not write";

/// The value `bytes` write, or what they hold that no field reads.
fn value(sql: SqlType, bytes: &[u8]) -> Result<Value, &'static str> {
    if let SqlType::Array(item) = sql {
        return list(item, bytes);
    }
    one(sql, bytes).ok_or(match sql {
        SqlType::Timestamp => "an instant outside the years 0 to 9999 in UTC",
        SqlType::Real | SqlType::Double => "a NaN",
        SqlType::Inet => "a network, not one address",
        SqlType::Numeric => "a number past 28 digits, or none at all",
        SqlType::Date => "a date outside the years 0 to 9999",
        SqlType::Time => "a time past the end of a day",
        SqlType::LocalDateTime => "a date and time outside the years 0 to 9999",
        _ => UNWRITTEN,
    })
}

const NO_LIST: &str = "an array that is no list: it holds a null, or has other dimensions";

/// The values of an array of one dimension counted from 1, as [`write()`] writes it: counted
/// otherwise, the database would find it other than the same values here.
fn list(item: &'static SqlType, bytes: &[u8]) -> Result<Value, &'static str> {
    fn next(left: &mut &[u8]) -> Option<i32> {
        let (held, rest) = left.split_first_chunk()?;
        *left = rest;
        Some(i32::from_be_bytes(*held))
    }

    let left = &mut &bytes[..];
    let (dimensions, _nulls, _type) = (next(left), next(left), next(left));
    let mut held = Vec::new();
    if dimensions == Some(0) {
        return Ok(Value::List(item, held));
    }
    let (count, first) = (next(left).ok_or(NO_LIST)?, next(left));
    if (dimensions, first) != (Some(1), Some(1)) {
        return Err(NO_LIST);
    }
    for _ in 0..count {
        let length = next(left).and_then(|length| usize::try_from(length).ok());
        let split = length.and_then(|length| left.split_at_checked(length));
        let (one, rest) = split.ok_or(NO_LIST)?;
        *left = rest;
        held.push(value(*item, one)?);
    }
    Ok(Value::List(item, held))
}

fn micros(bytes: &[u8]) -> Option<i64> {
    Some(i64::from_be_bytes(bytes.try_into().ok()?))
}

/// The instant `micros` after 2000, where there is one: an infinity is none.
fn from_2000(micros: i64) -> Option<Timestamp> {
    Timestamp::from_microsecond(micros.checked_add(FROM_1970)?)
}

fn one(sql: SqlType, bytes: &[u8]) -> Option<Value> {
    Some(match sql {
        SqlType::Uuid => Value::Uuid(uuid::Uuid::from_slice(bytes).ok()?),
        SqlType::Text | SqlType::Enum(_) => {
            Value::Text(std::str::from_utf8(bytes).ok()?.to_owned())
        }
        SqlType::SmallInt => Value::SmallInt(i16::from_be_bytes(bytes.try_into().ok()?)),
        SqlType::Int => Value::Int(i32::from_be_bytes(bytes.try_into().ok()?)),
        SqlType::BigInt => Value::BigInt(i64::from_be_bytes(bytes.try_into().ok()?)),
        SqlType::Bool => Value::Bool(bytes != [0]),
        SqlType::Timestamp => Value::Timestamp(from_2000(micros(bytes)?)?),
        SqlType::Real => {
            let held = f32::from_be_bytes(bytes.try_into().ok()?);
            Value::Real(Some(held).filter(|held| !held.is_nan())?)
        }
        SqlType::Double => {
            let held = f64::from_be_bytes(bytes.try_into().ok()?);
            Value::Double(Some(held).filter(|held| !held.is_nan())?)
        }
        SqlType::Inet => Value::Inet(match bytes {
            [2, 32, _, 4, octets @ ..] => <[u8; 4]>::try_from(octets).ok()?.into(),
            [3, 128, _, 16, octets @ ..] => <[u8; 16]>::try_from(octets).ok()?.into(),
            _ => return None,
        }),
        SqlType::Numeric => Value::Numeric(numeric(bytes)?),
        SqlType::Bytes => Value::Bytes(bytes.to_vec()),
        SqlType::Json => {
            let text = bytes.strip_prefix(&[JSONB])?;
            Value::Json(Some(std::str::from_utf8(text).ok()?.to_owned()))
        }
        SqlType::Array(_) => return None,
        SqlType::Date => {
            let days = i32::from_be_bytes(bytes.try_into().ok()?);
            Value::Date(Date(from_2000(i64::from(days).checked_mul(DAY)?)?))
        }
        SqlType::Time => {
            let since = micros(bytes).filter(|since| (0..DAY).contains(since))?;
            Value::Time(Time(Timestamp::from_microsecond(since)?))
        }
        SqlType::LocalDateTime => Value::LocalDateTime(LocalDateTime(from_2000(micros(bytes)?)?)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_carries_65535_values_and_no_more() {
        let values = vec![Value::Bool(true); MOST_VALUES + 1];
        assert!(arguments(&values[..MOST_VALUES]).is_ok());
        let refused = arguments(&values).map(drop).expect_err("one too many");
        assert_eq!(refused.class(), ErrorClass::TooLarge);
        let said = refused.to_string();
        assert!(said.contains("65536") && said.contains("65535"), "{said}");
    }

    #[test]
    fn a_numeric_is_written_and_read_digit_for_digit() {
        let bytes = |parts: &[i16]| -> Vec<u8> {
            parts.iter().flat_map(|part| part.to_be_bytes()).collect()
        };
        let written = |text: &str| -> Vec<u8> {
            let mut out = Vec::new();
            put_numeric(text.parse().expect(text), &mut out).expect(text);
            out
        };
        for (text, held) in [
            ("12345.678", bytes(&[3, 1, 0, 3, 1, 2345, 6780])),
            ("-0.0001", bytes(&[1, -1, 0x4000, 4, 1])),
        ] {
            assert_eq!(written(text), held, "{text}");
        }
        for text in [
            "12345.678",
            "0",
            "0.00",
            "0.0001",
            "10000",
            "-100000000.10",
            "0.0000000000000000000000000001",
            "9999999999999999999999999999",
            "-999.9999999999999999999999999",
        ] {
            let read = value(SqlType::Numeric, &written(text)).expect(text);
            assert!(
                matches!(read, Value::Numeric(held) if held.to_string() == text),
                "{text}"
            );
        }
        for (what, held) in [
            ("a digit past its scale", bytes(&[1, -1, 0, 3, 6789])),
            ("29 digits", bytes(&[8, 7, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0])),
            ("a NaN", vec![0, 0, 0, 0, 0xC0, 0, 0, 0]),
            ("an infinity", vec![0, 0, 0, 0, 0xD0, 0, 0, 0]),
            ("a group short", bytes(&[2, 0, 0, 0, 1])),
        ] {
            assert!(value(SqlType::Numeric, &held).is_err(), "{what}");
        }
    }

    #[test]
    fn a_nan_is_never_sent() {
        for value in [
            Value::Real(f32::NAN),
            Value::Double(f64::NAN),
            Value::List(&SqlType::Double, vec![Value::Double(f64::NAN)]),
        ] {
            let refused = arguments(&[value]).map(drop).expect_err("a NaN");
            assert_eq!(refused.class(), ErrorClass::Unwritable);
        }
    }

    #[test]
    fn what_a_document_cannot_hold_is_never_sent() {
        let document = |text: &str| Value::Json(Some(text.into()));
        for value in [
            Value::Json(None),
            document(r#"{"a":"\u0000"}"#),
            document(r#"["\\\u0000"]"#),
        ] {
            let refused = arguments(&[value]).map(drop).expect_err("no document");
            assert_eq!(refused.class(), ErrorClass::Unwritable);
        }
        assert!(arguments(&[document(r#"["\\u0000"]"#)]).is_ok());
    }

    #[test]
    fn the_values_of_a_statement_are_held_to_one_message_together() {
        // Zeroed and only read, so its pages are never the process's; alone it would fit.
        let long = vec![0; (MOST_MIB << 20) - 4];
        let long = String::from_utf8(long).expect("zeros are a text");
        let values = [Value::Bool(true), Value::Text(long)];
        let refused = arguments(&values).map(drop).expect_err("too long together");
        assert_eq!(refused.class(), ErrorClass::TooLarge);
        assert!(refused.to_string().contains("1023 MiB"), "{refused}");
    }
}
