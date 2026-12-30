//! What `#[entity]` bounds the wire impls it writes on a row on, so that a stored row crosses
//! none and no other impl fits beside them (`.claude/decisions/the-orm-exposes-its-rows.md`).

use std::marker::PhantomData;

/// The columns of a stored row, hidden ones among them.
pub struct StoredRow<'a>(PhantomData<&'a ()>);

/// What [`StoredRow`] is asked to be, and is not: `Reply` is `fn(Post) -> ExposedPost`, which
/// names what goes out in rustc's sentence, and stays foreign where that type alone would be the
/// app's.
#[diagnostic::on_unimplemented(
    message = "a stored row crosses no wire: `{Reply}` is how it goes out, by `.expose()`",
    label = "this carries every column, hidden ones included"
)]
pub trait AStoredRowCrossesNoWire<Reply> {
    /// Stands for the body of a wire impl, which no bound lets anything call.
    fn refused() -> !;
}

/// The same, asked of an exposed row whose entity says no `#[expose(graphql)]`.
#[cfg(feature = "graphql")]
#[diagnostic::on_unimplemented(
    message = "`{Exposed}` is no GraphQL object: write `#[expose(graphql)]` on its entity",
    label = "a schema has no type for it"
)]
pub trait AnExposedRowIsNoObject<Exposed> {
    /// Stands for the body of the impl.
    fn refused() -> !;
}

/// What a row whose entity marks no field `#[expose]` goes out as.
pub struct NothingExposed;
