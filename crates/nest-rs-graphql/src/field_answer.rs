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

/// An item of the `&'static [T]` a field answers, published and resolved as the slice does it:
/// async-graphql's own `&T` publishes an `Option` as never null.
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
    /// [`FieldAnswer`] resolved under what judged those rows.
    pub struct FieldAnswers<S> {
        #[pin]
        stream: S,
        opening: AnswerContext,
        unit: AnswerContext,
    }
}

impl<S> FieldAnswers<S> {
    /// `stream`, opened by a subscription, captured inside its opening's unit.
    pub fn new(stream: S) -> Self {
        let unit = AnswerContext::capture();
        Self {
            stream,
            opening: unit.clone().withheld_alike(),
            unit,
        }
    }
}

/// The stream a `#[subscription]` answers by a type it names, read for what it yields. A type
/// that is none is refused by `IsStreamReturn`, which says why.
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
        let unit = &*this.unit;
        let polled = this.opening.enter(|| this.stream.poll_next(cx));
        polled.map(|item| {
            item.map(|value| FieldAnswer {
                value,
                unit: unit.clone(),
            })
        })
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
