//! [`Expose`] — a row, as its reader may see it.

use nest_rs_authz::__private::{JudgedRow, RowJudge};
use nest_rs_database::__private::Entity;
use schemars::{JsonSchema, Schema, SchemaGenerator};

/// An entity whose rows go out, which `#[expose]` on a field of an `#[entity]` says.
pub trait Exposable: Entity {
    /// The row read, with all it embeds.
    type Row: Send + 'static;
    /// The row as it goes out.
    type Exposed: JudgedRow + Send + Sync + 'static;

    /// `row` as whom `judge` answers may see it.
    fn exposed(row: Self::Row, judge: &RowJudge) -> Self::Exposed;
}

/// What goes out by `.expose()`: a row, a list of them, an `Option` of one.
#[diagnostic::on_unimplemented(
    message = "no `{Self}` goes out",
    label = "it exposes nothing",
    note = "`#[expose]` on a field of an `#[entity]` says that it goes out",
    note = "a row lent goes out by a copy: `post.clone().expose()`"
)]
pub trait Exposes: Sized {
    /// What it goes out as.
    type Exposed;

    /// It, as whom `judge` answers may see it.
    fn exposes(self, judge: &RowJudge) -> Self::Exposed;
}

impl<T: Exposes> Exposes for Vec<T> {
    type Exposed = Vec<T::Exposed>;

    fn exposes(self, judge: &RowJudge) -> Self::Exposed {
        self.into_iter().map(|row| row.exposes(judge)).collect()
    }
}

impl<T: Exposes> Exposes for Option<T> {
    type Exposed = Option<T::Exposed>;

    fn exposes(self, judge: &RowJudge) -> Self::Exposed {
        self.map(|row| row.exposes(judge))
    }
}

/// `.expose()`, of whatever is a row.
///
/// The row is judged here, for whoever the unit of work answers: a field their grants withhold
/// is `null`, and a row they may not read answers no one. It asks nothing of the database.
///
/// ```
/// use nest_rs_orm::__private::Expose;
/// use nest_rs_orm_macros::entity;
///
/// /// A post.
/// #[entity]
/// struct Post {
///     #[expose]
///     id: i64,
///     #[expose]
///     title: String,
///     #[expose(nullable)] // a grant may withhold it
///     body: String,
///     notes: String, // goes out nowhere
/// }
///
/// let feed = |posts: Vec<Post>| -> Vec<ExposedPost> { posts.expose() };
/// assert!(feed(Vec::new()).is_empty());
/// ```
pub trait Expose: Sized {
    /// It, as its reader may see it.
    fn expose(self) -> <Self as Exposes>::Exposed
    where
        Self: Exposes,
    {
        self.exposes(&RowJudge::installed())
    }
}

// Of every type, so that what exposes nothing is refused by the sentence of `Exposes`.
impl<T> Expose for T {}

/// The schema of a field `#[expose(nullable)]` marks: its value's, or `null`. Its key stays
/// required, since a reply always writes it.
pub fn nullable_schema<T: JsonSchema>(generator: &mut SchemaGenerator) -> Schema {
    generator.subschema_for::<Option<T>>()
}
