//! [`WireType`] — what a column is on every wire.

use std::net::IpAddr;

use nest_rs_core::Secret;
use uuid::Uuid;

use crate::date::Date;
use crate::decimal::Decimal;
use crate::json::Json;
use crate::local_date_time::LocalDateTime;
use crate::stored_as::StoredAs;
use crate::time::Time;
use crate::timestamp::Timestamp;
use crate::value::Listed;
use crate::wire_id::{WireId, WireIp};

/// What a value of a column is on every wire, read off its type.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` goes out nowhere",
    label = "no wire takes it",
    note = "a secret stays where it is kept: take `#[expose]` off",
    note = "bytes are a body of their own, never a field"
)]
pub trait WireType {
    /// What it is there.
    type Wire;

    /// It, as it goes out.
    fn wire(self) -> Self::Wire;
}

macro_rules! goes_out_as {
    ($($rust:ty => $wire:ty),+ $(,)?) => {$(
        impl WireType for $rust {
            type Wire = $wire;

            fn wire(self) -> $wire {
                self.into()
            }
        }
    )+};
}

goes_out_as! {
    Uuid => WireId,
    IpAddr => WireIp,
    String => String,
    bool => bool,
    i8 => i8,
    i16 => i16,
    i32 => i32,
    i64 => i64,
    f32 => f32,
    f64 => f64,
    Decimal => Decimal,
    Timestamp => Timestamp,
    Date => Date,
    Time => Time,
    LocalDateTime => LocalDateTime,
}

/// A document goes out as what it holds.
impl<T> WireType for Json<T> {
    type Wire = T;

    fn wire(self) -> T {
        self.0
    }
}

/// A type of the app's goes out as itself, where what it is stored as does.
#[diagnostic::do_not_recommend]
impl<S: StoredAs<As: WireType>> WireType for S {
    type Wire = S;

    fn wire(self) -> S {
        self
    }
}

/// What nothing is.
pub trait NoSecret {}

// Met by no `T`: were `StoredAs` a secret's one way to a wire, rustc would name it in place of the
// sentence above.
#[diagnostic::do_not_recommend]
impl<T: NoSecret> WireType for Secret<T> {
    type Wire = T;

    fn wire(self) -> T {
        unreachable!("no type is a `NoSecret`")
    }
}

impl<T: WireType> WireType for Option<T> {
    type Wire = Option<T::Wire>;

    fn wire(self) -> Self::Wire {
        self.map(T::wire)
    }
}

// `Listed`, which a `u8` is not: bytes are no list.
#[diagnostic::do_not_recommend]
impl<T: Listed + WireType> WireType for Vec<T> {
    type Wire = Vec<T::Wire>;

    fn wire(self) -> Self::Wire {
        self.into_iter().map(T::wire).collect()
    }
}
