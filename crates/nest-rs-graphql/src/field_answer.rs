//! A field's answer, resolved under the unit that built it. async-graphql
//! resolves what a field returned once the field's own future returned, so
//! what judged the rows it built — the ability its own guards attached, which its
//! request may not carry — is merged back over that resolution
//! ([`AnswerContext`]), a subscription's around each poll and each item. A
//! refusal a serializer meets there — a row inside a `Json` scalar, which
//! async-graphql (`7.2.1`) writes itself and answers `null` for — is the field's
//! answer, filed naming it.

use std::borrow::Cow;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};

use async_graphql::futures_util::Stream;
use async_graphql::parser::types::Field;
use async_graphql::registry::Registry;
use async_graphql::{
    ContainerType, Context, ContextSelectionSet, ObjectType, OutputType, Positioned, ServerResult,
    Value,
};
use nest_rs_core::__private::{AnswerContext, RefusedAnswer, answering};
use nest_rs_database::__private::AnswersApart;

use crate::root_fields::{file_below_root, root_site};

/// What a field answers, held with what its unit judged it under: its schema is
/// the value's.
pub struct FieldAnswer<T> {
    value: T,
    unit: AnswerContext,
}

impl<T> FieldAnswer<T> {
    /// `value`, answered by a field, captured inside its unit.
    pub fn new(value: T) -> Self {
        Self {
            value,
            unit: AnswerContext::capture(),
        }
    }
}

impl<T: OutputType> OutputType for FieldAnswer<T> {
    fn type_name() -> Cow<'static, str> {
        T::type_name()
    }

    fn qualified_type_name() -> String {
        T::qualified_type_name()
    }

    fn introspection_type_name(&self) -> Cow<'static, str> {
        self.value.introspection_type_name()
    }

    fn create_type_info(registry: &mut Registry) -> String {
        T::create_type_info(registry)
    }

    async fn resolve(
        &self,
        ctx: &ContextSelectionSet<'_>,
        field: &Positioned<Field>,
    ) -> ServerResult<Value> {
        let (resolved, refused) = Claimed {
            inner: self.unit.scope(self.value.resolve(ctx, field)),
            refused: None,
        }
        .await;
        let Some(refused) = refused else {
            return resolved;
        };
        file_below_root(ctx, &refused, root_site(ctx));
        let answered = crate::problem_error(&refused.refusal().problem());
        Err(ctx.set_error_path(answered.into_server_error(field.pos)))
    }
}

/// A flattened field's answer (`#[graphql(flatten)]`): each field it lends its parent resolves
/// under the unit that built it.
impl<T: ContainerType> ContainerType for FieldAnswer<T> {
    async fn resolve_field(&self, ctx: &Context<'_>) -> ServerResult<Option<Value>> {
        self.unit.scope(self.value.resolve_field(ctx)).await
    }
}

impl<T: ObjectType> ObjectType for FieldAnswer<T> {}

/// An item of a list lent as long as the program, published as its own type is: async-graphql
/// (`7.2.1`) forgets behind a reference that an item may be missing, and would promise a client
/// no `null`.
pub struct LentItem<T: 'static>(pub &'static T);

impl<T: OutputType> OutputType for LentItem<T> {
    fn type_name() -> Cow<'static, str> {
        T::type_name()
    }

    fn qualified_type_name() -> String {
        T::qualified_type_name()
    }

    fn introspection_type_name(&self) -> Cow<'static, str> {
        self.0.introspection_type_name()
    }

    fn create_type_info(registry: &mut Registry) -> String {
        T::create_type_info(registry)
    }

    async fn resolve(
        &self,
        ctx: &ContextSelectionSet<'_>,
        field: &Positioned<Field>,
    ) -> ServerResult<Value> {
        self.0.resolve(ctx, field).await
    }
}

pin_project_lite::pin_project! {
    /// What a `#[subscription]` streams: each poll under what its opening's unit judged
    /// its rows by, its reads withheld as that unit's were, and each item a
    /// [`FieldAnswer`] resolved under what judged those rows. An item is an answer of its
    /// own, which knows what was read for it and for no other.
    pub struct FieldAnswers<S> {
        #[pin]
        stream: S,
        opening: AnswerContext,
        items: AnswersApart,
    }
}

impl<S> FieldAnswers<S> {
    /// `stream`, opened by a subscription, captured inside its opening's unit.
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            opening: AnswerContext::capture().withheld_alike(),
            items: AnswersApart::default(),
        }
    }
}

/// The stream a `#[subscription]` answers by a type it names, read for what it
/// yields where the field's posture filters its items: the filtered stream's
/// own type has no name for the field to answer.
#[diagnostic::on_unimplemented(
    message = "a `#[subscription]` answers a stream, and `{Self}` is none",
    label = "no stream",
    note = "answer `impl Stream<Item = T>`, a stream type such as `BoxStream<'static, T>`, or one \
            of those inside `Result<…>`: async-graphql reads a fallible return by its spelling — \
            `Result` or `FieldResult` — and takes any other for the stream itself"
)]
pub trait AnsweredStream {
    /// What the stream yields.
    type Item;
}

#[diagnostic::do_not_recommend]
impl<S: Stream> AnsweredStream for S {
    type Item = S::Item;
}

impl<S: Stream> Stream for FieldAnswers<S> {
    type Item = FieldAnswer<S::Item>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        let this = self.project();
        let next = || {
            let polled = this.stream.poll_next(cx);
            polled.map(|item| item.map(FieldAnswer::new))
        };
        this.opening.enter(|| this.items.poll(next))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.stream.size_hint()
    }
}

pin_project_lite::pin_project! {
    /// `inner`, each poll run as an edge's serializer runs: the first refusal a
    /// serializer meets there is handed back beside its output.
    struct Claimed<F> {
        #[pin]
        inner: F,
        refused: Option<RefusedAnswer>,
    }
}

impl<F: Future> Future for Claimed<F> {
    type Output = (F::Output, Option<RefusedAnswer>);

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let this = self.project();
        let inner = this.inner;
        let (polled, refused) = answering(move || inner.poll(cx));
        if this.refused.is_none() {
            *this.refused = refused;
        }
        polled.map(|output| (output, this.refused.take()))
    }
}

/// A field's answer `R`, asked whether it is a `Result` under another name:
/// async-graphql reads a fallible answer by its spelling and takes any other
/// for the field's own type, which such a `Result` is only where its error is
/// one async-graphql answers itself ([`AliasedError`]). Inherent for a
/// `Result`, [`AliasedAnswerFallback`] for every other type.
pub struct AliasedAnswer<R>(PhantomData<fn() -> R>);

impl<R> AliasedAnswer<R> {
    /// The question, asked of `R`.
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<R> Default for AliasedAnswer<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, E> AliasedAnswer<Result<T, E>> {
    /// A `Result` whose error async-graphql answers. Bound on the method, never
    /// on the impl: an impl's unmet bound hands the call to the fallback.
    pub fn spelled(&self)
    where
        E: AliasedError,
    {
    }
}

/// What [`AliasedAnswer::spelled`] says of an answer that is no `Result`.
pub trait AliasedAnswerFallback {
    /// A value: nothing to spell.
    fn spelled(&self) {}
}

impl<R> AliasedAnswerFallback for AliasedAnswer<R> {}

/// Where an `#[operations]` block asks each answer it reads as a value
/// ([`AliasedAnswer`]), `M` a type of the block's own. An impl's future proves
/// `Send` by its body, which rustc therefore checks with the impl, ahead of the
/// impls the GraphQL derive writes after it: the sentence leads the bounds
/// those then miss.
pub trait AliasedAnswers<M> {
    /// Asks each answer.
    fn asked() -> impl Future<Output = ()> + Send;
}

/// The error of a `Result` a field answers under another name: the whole
/// `Result` is then the field's GraphQL type, so its error is async-graphql's
/// to answer.
#[diagnostic::on_unimplemented(
    message = "a field answering a `Result` under another name answers it as its GraphQL type, \
               which no `Result` failing with `{Self}` is",
    label = "a `Result` under another name",
    note = "write it `Result<…>` or `FieldResult<…>`: async-graphql reads a fallible answer by \
            that spelling, and the field then answers the error by its own type"
)]
pub trait AliasedError {}

#[diagnostic::do_not_recommend]
impl<E: Into<async_graphql::Error> + Send + Sync + Clone> AliasedError for E {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn async_graphql_still_promises_behind_a_reference_an_item_that_may_be_missing() {
        assert_eq!(<&Option<i32>>::qualified_type_name(), "Int!");
        assert_eq!(LentItem::<Option<i32>>::qualified_type_name(), "Int");
    }
}
