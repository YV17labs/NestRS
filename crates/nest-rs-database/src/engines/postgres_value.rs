//! A [`Value`] in Postgres's binary formats, as a statement binds it and a row holds it.

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::types::Oid;
use sqlx::postgres::{PgArgumentBuffer, PgArguments, PgRow, PgTypeInfo};
use sqlx::{
    Arguments as _, Column as _, Encode, Postgres, Row as _, Type, TypeInfo as _, ValueRef as _,
};

use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::timestamp::Timestamp;
use crate::value::{SqlType, Value};

/// The OID of `sql`, then its array's.
const fn oids(sql: SqlType) -> (u32, u32) {
    match sql {
        SqlType::Uuid => (2950, 2951),
        SqlType::Text => (25, 1009),
        SqlType::SmallInt => (21, 1005),
        SqlType::Int => (23, 1007),
        SqlType::BigInt => (20, 1016),
        SqlType::Bool => (16, 1000),
        SqlType::Timestamp => (1184, 1185),
    }
}

/// `varchar`, compared as a `text` is. A `bpchar` is compared without its padding and a
/// `citext` without its case, which a `String` read from one would not say.
const VARCHAR: u32 = 1043;

/// Microseconds from 1970 to 2000, which Postgres counts an instant from.
const FROM_1970: i64 = 946_684_800_000_000;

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
        let (one, list) = oids(self.0.sql());
        let oid = if matches!(self.0, Value::List(..)) {
            list
        } else {
            one
        };
        Some(PgTypeInfo::with_oid(Oid(oid)))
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

fn write(value: &Value, out: &mut Vec<u8>) -> Result<IsNull, BoxDynError> {
    match value {
        Value::Null(_) => return Ok(IsNull::Yes),
        Value::Uuid(held) => put(held.as_bytes(), out)?,
        Value::Text(held) => {
            put(held.as_bytes(), out)?;
            if held.contains('\0') {
                let why = "a text holds a NUL, which no column does: refuse it where it comes in";
                return Err(EngineError::met(ErrorClass::Unwritable, why).into());
            }
        }
        Value::SmallInt(held) => put(&held.to_be_bytes(), out)?,
        Value::Int(held) => put(&held.to_be_bytes(), out)?,
        Value::BigInt(held) => put(&held.to_be_bytes(), out)?,
        Value::Bool(held) => put(&[u8::from(*held)], out)?,
        Value::Timestamp(held) => {
            put(&(held.as_microsecond() - FROM_1970).to_be_bytes(), out)?;
        }
        Value::List(sql, held) => {
            // One dimension, no null said, the type, the count, and the first index.
            put(&1_i32.to_be_bytes(), out)?;
            put(&0_i32.to_be_bytes(), out)?;
            put(&oids(*sql).0.to_be_bytes(), out)?;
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
    for (place, column) in row.columns().iter().enumerate() {
        let unreadable = |why: String| {
            let said = format!("{}: column {:?} {why}", entity.reads(place), column.name());
            EngineError::met(ErrorClass::Unreadable, said)
        };
        let Some(sql) = sql_type(column.type_info()) else {
            let name = column.type_info().name().to_lowercase();
            return Err(unreadable(format!(
                "is a {name}, which no field of an entity reads"
            )));
        };
        let held = row.try_get_raw(place);
        if held.as_ref().is_ok_and(|held| held.is_null()) {
            values.push(Value::Null(sql));
            continue;
        }
        let bytes = held.ok().and_then(|held| held.as_bytes().ok());
        let value = bytes.and_then(|bytes| value(sql, bytes)).ok_or_else(|| {
            unreadable(match sql {
                SqlType::Timestamp => "holds an instant outside the years 0 to 9999 in UTC".into(),
                _ => format!("holds a {} out of range", sql.word()),
            })
        });
        values.push(value?);
    }
    Ok(())
}

fn sql_type(info: &PgTypeInfo) -> Option<SqlType> {
    use SqlType::{BigInt, Bool, Int, SmallInt, Text, Timestamp, Uuid};
    let oid = info.oid()?.0;
    if oid == VARCHAR {
        return Some(Text);
    }
    let mut types = [Uuid, Text, SmallInt, Int, BigInt, Bool, Timestamp].into_iter();
    types.find(|sql| oids(*sql).0 == oid)
}

fn value(sql: SqlType, bytes: &[u8]) -> Option<Value> {
    Some(match sql {
        SqlType::Uuid => Value::Uuid(uuid::Uuid::from_slice(bytes).ok()?),
        SqlType::Text => Value::Text(std::str::from_utf8(bytes).ok()?.to_owned()),
        SqlType::SmallInt => Value::SmallInt(i16::from_be_bytes(bytes.try_into().ok()?)),
        SqlType::Int => Value::Int(i32::from_be_bytes(bytes.try_into().ok()?)),
        SqlType::BigInt => Value::BigInt(i64::from_be_bytes(bytes.try_into().ok()?)),
        SqlType::Bool => Value::Bool(bytes != [0]),
        SqlType::Timestamp => {
            let micros = i64::from_be_bytes(bytes.try_into().ok()?);
            Value::Timestamp(Timestamp::from_microsecond(micros.checked_add(FROM_1970)?)?)
        }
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
