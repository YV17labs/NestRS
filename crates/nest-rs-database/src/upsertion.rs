//! [`Upsertion`] — what an insert that may update a row did.

/// What `.or_update` answers: the row inserted, or the live one already holding its key, as
/// the update left it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed by definition: an upsert inserts its row, or updates the one holding its key"
)]
pub enum Upsertion<E> {
    /// It was inserted.
    New(E),
    /// A live row held the key, and was updated.
    Updated(E),
}
