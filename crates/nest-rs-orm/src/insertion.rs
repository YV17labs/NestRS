//! [`Insertion`] — what an insert that may meet a row did.

/// What `.or_existing` answers: the row inserted, or the live one already holding its key.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed by definition: an insert lands, or meets the row holding its key"
)]
pub enum Insertion<E> {
    /// It was inserted.
    New(E),
    /// A live row held the key, and stands as it did.
    Existing(E),
}
