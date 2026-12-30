//! [`UniqueKey`] — the columns an insert may meet a live row by.

use crate::column::Column;
use crate::column_name::ColumnName;

/// The columns no two live rows of `E` hold alike: one, or a tuple of those a `unique(…)` or
/// the key names.
#[diagnostic::on_unimplemented(
    message = "`{Self}` names no columns of `{E}`",
    note = "a row is met by a unique column, `User::email`, or by the columns one `unique(…)` names, `(Member::org_id, Member::user_id)`",
    note = "no insert gives a column the database computes: name a unique one that `New…` gives"
)]
pub trait UniqueKey<E> {
    /// Their names.
    fn columns(self) -> Vec<ColumnName>;
}

impl<E, T> UniqueKey<E> for Column<E, T> {
    fn columns(self) -> Vec<ColumnName> {
        vec![self.name]
    }
}

macro_rules! unique_keys {
    ($(($($part:ident $place:tt),+)),+) => {$(
        impl<E, $($part),+> UniqueKey<E> for ($(Column<E, $part>,)+) {
            fn columns(self) -> Vec<ColumnName> {
                vec![$(self.$place.name),+]
            }
        }
    )+};
}

unique_keys!(
    (A 0, B 1),
    (A 0, B 1, C 2),
    (A 0, B 1, C 2, D 3),
    (A 0, B 1, C 2, D 3, F 4),
    (A 0, B 1, C 2, D 3, F 4, G 5)
);
