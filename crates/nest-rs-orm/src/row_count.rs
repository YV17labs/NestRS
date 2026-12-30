//! [`RowCount`] — how many rows a statement takes or skips.

/// A count of rows, or none.
#[diagnostic::on_unimplemented(
    message = "a count of rows is a `u64` or an `Option<u64>`, and this is a `{Self}`",
    label = "no count of rows",
    note = "a `usize` becomes one by `u64::try_from(count)?`; `None` counts nothing off"
)]
pub trait RowCount {
    /// The count, where there is one.
    fn rows(self) -> Option<u64>;
}

#[diagnostic::do_not_recommend]
impl RowCount for u64 {
    fn rows(self) -> Option<u64> {
        Some(self)
    }
}

#[diagnostic::do_not_recommend]
impl RowCount for Option<u64> {
    fn rows(self) -> Self {
        self
    }
}
