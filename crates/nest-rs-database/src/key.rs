//! [`Key`] — what a row holds in the columns of a key.

use std::hash::{Hash, Hasher};

use crate::value::Value;

/// What a row holds in the columns of a key, equal to another where the database finds it so.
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

macro_rules! told_apart {
    ($($kind:ident)+) => {
        fn hash<H: Hasher>(value: &Value, state: &mut H) {
            match value {
                $(Value::$kind(held) => held.hash(state),)+
                // Any other is told by comparing alone.
                _ => text(value).hash(state),
            }
        }
    };
}

told_apart!(SmallInt Int BigInt Uuid Numeric Date Time LocalDateTime Timestamp Bytes Inet);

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

/// None is a NaN, which no column is given.
impl Eq for Key<'_> {}

impl Hash for Key<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.iter().for_each(|value| hash(value, state));
    }
}
