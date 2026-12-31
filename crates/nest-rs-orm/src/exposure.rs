//! [`Expose`] — a row, as its reader may see it.

use std::marker::PhantomData;

use nest_rs_authz::__private::{JudgedRow, RowJudge};
use nest_rs_database::__private::Entity;
use schemars::{JsonSchema, Schema, SchemaGenerator};

/// An entity whose rows go out, which `#[expose]` on a field of an `#[entity]` says: its rustdoc,
/// *What goes out*, has the whole of it.
#[diagnostic::on_unimplemented(
    message = "no `{Self}` goes out",
    label = "it exposes nothing",
    note = "`#[expose]` on a field of an `#[entity]` says that it goes out"
)]
pub trait Exposable: Entity {
    /// The row, and what it embeds beside it.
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

/// That `Self` is the row `Row`, with all `E` embeds.
#[diagnostic::on_unimplemented(
    message = "a row of `{E}` goes out with all it embeds, read as `{Row}`",
    label = "read without what it embeds, or with something beside",
    note = "what it embeds is read with it, in the order of its fields: `.with(Post::author)`; or, one in hand, `Repo::<Post>::load(post, Post::author)`",
    note = "what stands beside is named by a DTO: `let (post, votes) = line;`, then `post.expose()`"
)]
pub trait Complete<E, Row> {
    /// It.
    fn complete(self) -> Row;
}

impl<E, Row> Complete<E, Row> for Row {
    fn complete(self) -> Row {
        self
    }
}

/// A row read without what its entity embeds, which is none's `Row`.
#[derive(Default)]
pub struct Alone<'a>(PhantomData<&'a ()>);

macro_rules! beside_what_it_embeds {
    ($(($($member:ident)+)),+) => {$(
        #[diagnostic::do_not_recommend]
        impl<E: Exposable, $($member),+> Exposes for (E, $($member,)+)
        where
            Self: Complete<E, E::Row>,
        {
            type Exposed = E::Exposed;

            fn exposes(self, judge: &RowJudge) -> E::Exposed {
                E::exposed(self.complete(), judge)
            }
        }
    )+};
}

beside_what_it_embeds!(
    (A), (A B), (A B C), (A B C D), (A B C D F), (A B C D F G), (A B C D F G H), (A B C D F G H I)
);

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
/// The row is judged here, for whoever the unit of work answers, by their rules for `Read`
/// whatever found it: a field those withhold is `null`, and a row they may not read answers no one.
/// A job holding no ability answers every field exposed. It asks nothing of the database.
///
/// Where the row does not tell those rules, a relation being asked, an SQL text or the order of two
/// texts, it is shown only if the database said, for the answer being given, that its caller may read
/// it. `Repo` asks that beside the columns of each row it finds or writes for them, whatever the
/// action, and again of a row it waited for. What a service writes after a row is not known of it:
/// write first what makes the row theirs. It asks nothing of a row `unscoped()` reads, of one a job
/// reads, of one received from a bus or built by hand, and a row changed in its key or in a column
/// those rules read is another one: each is withheld, but where the same row was said readable already
/// in the answer being given, in an earlier version too. So read a row by `Repo::scoped(Read)` where
/// you expose it.
///
/// Each event of an `#[sse]` stream, and each item of a `#[subscription]`, is an answer of its own. One
/// that reads ahead of them exposes a page where it reads it, `page.expose()`: read once and exposed
/// row by row later, the page loses its rows.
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
///
/// What an entity embeds is read with it, and goes out inside, each row of it judged by the rules of
/// its own entity: one its reader may not read is not there.
///
/// ```
/// use nest_rs_database::__private::BelongsTo;
/// use nest_rs_orm::__private::Expose;
/// use nest_rs_orm_macros::entity;
///
/// /// An author.
/// #[entity]
/// struct Author {
///     #[expose]
///     id: i64,
/// }
///
/// /// A post.
/// #[entity]
/// struct Post {
///     #[expose]
///     id: i64,
///     author_id: i64,
///     #[expose(embed)]
///     author: BelongsTo<Author>,
/// }
///
/// // As `.with(Post::author)` answers it.
/// let found = |post: Option<(Post, Option<Author>)>| -> Option<ExposedPost> { post.expose() };
/// assert!(found(None).is_none());
/// ```
///
/// What an app keeps past its unit, or pushes to another caller, is the row and not what it exposes,
/// which answers the one it was judged for and is refused to any other.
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
