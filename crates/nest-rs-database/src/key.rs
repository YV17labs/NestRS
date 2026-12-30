//! [`Key`] — what a row holds in the columns of a key.

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};

use crate::value::Value;

/// What a row holds in the columns of a key, equal to another where the database finds it so. Its order
/// is Rust's own, which no statement asks of the database.
#[derive(Clone, Copy)]
pub struct Key<'v>(pub &'v [Value]);

/// A label is read as a text.
fn text(value: &Value) -> Option<&str> {
    match value {
        Value::Text(held) => Some(held),
        Value::Label(_, held) => Some(held),
        _ => None,
    }
}

fn alike(one: &Value, other: &Value) -> bool {
    match (text(one), text(other)) {
        (Some(one), Some(other)) => one == other,
        _ => one == other,
    }
}

/// None is a NaN, which no column is given.
fn told(order: Option<Ordering>) -> Ordering {
    order.unwrap_or(Ordering::Equal)
}

macro_rules! told_apart {
    ($($kind:ident)+) => {
        fn hash<H: Hasher>(value: &Value, state: &mut H) {
            match value {
                $(Value::$kind(held) => held.hash(state),)+
                // The zero below zero is the other one.
                Value::Real(held) => (held + 0.0).to_bits().hash(state),
                Value::Double(held) => (held + 0.0).to_bits().hash(state),
                Value::Text(_) | Value::Label(..) => text(value).hash(state),
                // No row is found by one.
                Value::Null(_) | Value::List(..) | Value::Refused(..) => {}
            }
        }

        fn order(one: &Value, other: &Value) -> Ordering {
            match (one, other) {
                $((Value::$kind(one), Value::$kind(other)) => one.cmp(other),)+
                (Value::Real(one), Value::Real(other)) => told(one.partial_cmp(other)),
                (Value::Double(one), Value::Double(other)) => told(one.partial_cmp(other)),
                (Value::List(_, one), Value::List(_, other)) => Key(one).cmp(&Key(other)),
                _ => text(one).cmp(&text(other)),
            }
        }
    };
}

told_apart!(Bool SmallInt Int BigInt Uuid Numeric Date Time LocalDateTime Timestamp Bytes Inet Json);

impl PartialEq for Key<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self
                .0
                .iter()
                .zip(other.0)
                .all(|(one, other)| alike(one, other))
    }
}

impl Eq for Key<'_> {}

impl Hash for Key<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.iter().for_each(|value| hash(value, state));
    }
}

impl PartialOrd for Key<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let told = self.against(other.0);
        told.then_with(|| self.0.len().cmp(&other.0.len()))
    }
}

impl Key<'_> {
    /// Its order against one whose values are `held`, as many.
    pub fn against<'v>(&self, held: impl IntoIterator<Item = &'v Value>) -> Ordering {
        let each = self.0.iter().zip(held);
        let mut each = each.map(|(one, other)| order(one, other));
        let told = each.find(|order| order.is_ne());
        told.unwrap_or(Ordering::Equal)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::hash_map::DefaultHasher;
    use std::slice;

    use crate::decimal::Decimal;
    use crate::value::SqlType;

    use super::*;

    #[test]
    fn the_order_of_two_keys_calls_equal_those_that_are() {
        let label = |held| Value::Label(SqlType::Enum("status", &["draft", "live"]), held);
        let text = |held: &str| Value::Text(held.into());
        let price = |digits, scale| Value::Numeric(Decimal::new(digits, scale).expect("a number"));
        let list = |held: &[i32]| {
            let held = held.iter().copied().map(Value::Int);
            [Value::List(&SqlType::Int, held.collect())]
        };
        let alike = [
            ([price(2, 0)], [price(200, 2)]),
            ([label("draft")], [text("draft")]),
            ([Value::Double(-0.0)], [Value::Double(0.0)]),
            (list(&[1, 2]), list(&[1, 2])),
        ];
        for (one, other) in &alike {
            assert_eq!(Key(one).cmp(&Key(other)), Ordering::Equal);
            assert!(Key(one) == Key(other));
        }
        let apart = [
            ([price(-15, 1)], [price(2, 0)]),
            ([label("draft")], [text("live")]),
            ([Value::Double(-1.0)], [Value::Double(0.0)]),
            (list(&[1, 2]), list(&[1, 10])),
            (list(&[1]), list(&[1, 2])),
        ];
        for (one, other) in &apart {
            assert!(Key(one) < Key(other) && Key(other) > Key(one));
        }
        let (two, ten) = (
            [text("draft"), Value::Int(2)],
            [label("draft"), Value::Int(10)],
        );
        assert!(Key(&two) < Key(&ten));
    }

    fn hashed(value: Value) -> u64 {
        let mut state = DefaultHasher::new();
        Key(slice::from_ref(&value)).hash(&mut state);
        state.finish()
    }

    /// Of one hash, the keys of a load would each be compared with every other.
    #[test]
    fn two_keys_of_any_type_are_told_apart_by_their_hashes() {
        let time = |text: &str| Value::Time(text.parse().expect("a time"));
        let local = |text: &str| Value::LocalDateTime(text.parse().expect("a time"));
        for (one, other) in [
            (time("21:15:00"), time("21:15:01")),
            (local("2026-12-30T21:15:00"), local("2026-12-30T21:15:01")),
            (Value::Bool(true), Value::Bool(false)),
            (Value::Real(1.5), Value::Real(2.5)),
            (Value::Double(1.5), Value::Double(-1.5)),
            (Value::Text("a".into()), Value::Text("b".into())),
        ] {
            assert_ne!(hashed(one.clone()), hashed(other), "{:?}", one.sql());
        }
        assert_eq!(hashed(Value::Double(0.0)), hashed(Value::Double(-0.0)));
        assert_eq!(hashed(Value::Real(0.0)), hashed(Value::Real(-0.0)));
        let label = Value::Label(SqlType::Text, "calm");
        assert_eq!(hashed(label), hashed(Value::Text("calm".into())));
    }
}
