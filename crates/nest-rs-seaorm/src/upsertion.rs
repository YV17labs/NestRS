/// What [`Repo::upsert_unscoped`](crate::Repo::upsert_unscoped) wrote: the row it
/// inserted, or the live row holding its key, updated.
///
/// Exhaustive on purpose: an upsert either inserted or updated the row holding
/// its key, so a caller matches both and never needs a `_` arm.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed by definition: an upsert inserts its row, or updates the one holding its key"
)]
pub enum Upsertion<M> {
    /// The row was inserted, and is returned as the database stored it.
    New(M),
    /// A live row already held the key: it was updated, and is returned as it
    /// stands after the statement.
    Updated(M),
}
