//! [`Minted`] — what the key `id` holds, which an insert is not asked for.

use uuid::Uuid;

use crate::stored_as::StoredAs;
use crate::value::Scalar;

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
    /// A new one, or `None` where the database gives it.
    fn minted() -> Option<Self>;
}

impl Minted for Uuid {
    fn minted() -> Option<Self> {
        Some(Self::now_v7())
    }
}

macro_rules! given_by_the_database {
    ($($rust:ty),+) => {$(
        impl Minted for $rust {
            fn minted() -> Option<Self> {
                None
            }
        }
    )+};
}

given_by_the_database!(i16, i32, i64);

#[diagnostic::do_not_recommend]
impl<S: StoredAs<As: Minted>> Minted for S {
    fn minted() -> Option<Self> {
        S::As::minted().and_then(S::parse)
    }
}
