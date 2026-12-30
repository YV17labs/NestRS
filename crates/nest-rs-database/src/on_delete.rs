//! [`OnDelete`] — what deleting a row does to those that point to it.

use std::fmt;

use crate::relation_kind::RelationKind;
use crate::soft_deletable::Erased;
use crate::value::Scalar;

/// What deleting a row does to the rows that point to it, whether it is erased or a soft delete
/// stamps it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDelete {
    /// They are deleted as it is, and given back with it.
    Cascade,
    /// Their key is emptied, for good.
    SetNull,
    /// It is refused while a live one points to it, but one the same soft delete takes. Erased, it
    /// is refused while any does, but one its server's cascades had reached as it asked: they may
    /// have been about to reach another.
    Restrict,
}

impl OnDelete {
    /// As a relation says it.
    pub(crate) fn said(self) -> &'static str {
        match self {
            Self::Cascade => "cascade",
            Self::SetNull => "set_null",
            Self::Restrict => "restrict",
        }
    }
}

/// The database's words for it.
impl fmt::Display for OnDelete {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SetNull => "set null",
            Self::Cascade | Self::Restrict => self.said(),
        })
    }
}

/// [`OnDelete::Cascade`], from an entity whose deleted rows are gone, once those of the one it
/// points to are known to be.
pub const fn cascade<R: RelationKind<To: Erased>>() -> OnDelete {
    OnDelete::Cascade
}

/// [`OnDelete::SetNull`], once a key of type `K` is known to be one that may be null.
pub const fn set_null<K: Emptied>() -> OnDelete {
    OnDelete::SetNull
}

/// A key that may be null.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is never null, and `on_delete = set_null` empties it",
    label = "a key that is never null",
    note = "make the key an `Option`, or say `cascade` or `restrict`"
)]
pub trait Emptied {}

impl<T: Scalar> Emptied for Option<T> {}
