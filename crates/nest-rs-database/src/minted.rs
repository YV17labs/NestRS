//! [`Minted`] — what the key `id` holds, which an insert is not asked for.

use uuid::Uuid;

use crate::field::MemberInfo;
use crate::stored_as::StoredAs;
use crate::value::{Scalar, SqlType, Value};

/// A key nobody writes by hand: a [`Uuid`] is minted as its row is inserted, and an integer is
/// the database's to give.
///
/// Two keys one process mints are in the order they were, whatever its clock does; those of two
/// processes are in the order of their clocks, to the millisecond.
#[diagnostic::on_unimplemented(
    message = "nothing gives a `{Self}` to the key `id`",
    label = "an insert would lack it",
    note = "a `Uuid` is minted, and an `i16`, an `i32` or an `i64` is the database's to give: a key of any other type is marked `#[column(key)]`, and the insert holds it"
)]
pub trait Minted: Scalar {
    /// A new one as its column holds it, or `None` where the database gives it.
    fn minted() -> Option<Value>;
}

impl Minted for Uuid {
    fn minted() -> Option<Value> {
        Some(Value::Uuid(Self::now_v7()))
    }
}

macro_rules! given_by_the_database {
    ($($rust:ty),+) => {$(
        impl Minted for $rust {
            fn minted() -> Option<Value> {
                None
            }
        }
    )+};
}

given_by_the_database!(i16, i32, i64);

/// Whether the key `id` of these `members` is the database's to give.
pub const fn counted(members: &[MemberInfo]) -> bool {
    use SqlType::{BigInt, Int, SmallInt};
    matches!(members[0].sql, SmallInt | Int | BigInt)
}

const REFUSED: &str = "a UUID v7 is minted for the key `id`, and its own type refuses it: mark it \
                       `#[column(key)]`, and the insert gives it";

#[diagnostic::do_not_recommend]
impl<S: StoredAs<As: Minted>> Minted for S {
    fn minted() -> Option<Value> {
        let minted = S::As::minted()?;
        Some(match S::from_value(minted.clone()) {
            Ok(_) => minted,
            Err(_) => Value::Refused(S::SQL, REFUSED),
        })
    }
}
