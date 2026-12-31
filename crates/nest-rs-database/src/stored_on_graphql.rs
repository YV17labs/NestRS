//! [`StoredOnGraphql`] — a type of the app's on GraphQL: what it is stored as is there.

use async_graphql::OutputType;

use crate::stored_as::StoredAs;
use crate::wire_type::WireType;

/// A `#[column_type]` as GraphQL answers it. Its lifetime lets a bound on it fail where it is used
/// and not where it is written: what is stored may go out nowhere.
pub trait StoredOnGraphql<'a> {
    /// What it is stored as, there.
    type Wire: OutputType;

    /// It, as it goes out.
    fn on_graphql(&self) -> Self::Wire;
}

impl<S: StoredAs<As: WireType<Wire: OutputType>>> StoredOnGraphql<'_> for S {
    type Wire = <S::As as WireType>::Wire;

    fn on_graphql(&self) -> Self::Wire {
        self.clone().store().wire()
    }
}
