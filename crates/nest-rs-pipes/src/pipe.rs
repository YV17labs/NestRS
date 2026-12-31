use crate::PipeError;

/// A pipe `transform`s an extracted value into a new value or a [`PipeError`].
///
/// Pipes are stateless zero-sized markers named at a call site
/// (`Piped<ParseInt>`), so `transform` is an associated function. One that keeps the value's type
/// and refuses nothing is written as a [`FieldPipe`], and is this too.
pub trait Pipe {
    /// The value the pipe receives: what its edge decoded, or what its HTTP
    /// extractor carries.
    type In;
    /// The value the pipe hands the handler.
    type Out;
    /// Convert `input`, or reject it with a [`PipeError`].
    fn transform(input: Self::In) -> Result<Self::Out, PipeError>;
}

/// A pipe a field of an `#[input]` names, `#[pipe(Trim, Lowercase)]`, and an argument binds as any
/// [`Pipe`].
///
/// On a field it runs as the field is decoded, in the order written, so the field's rules, the
/// argument's pipe and the handler all read the value it leaves. That is every edge, an HTTP body,
/// form or query, a GraphQL input, a WebSocket message, an MCP tool's parameters and a queued
/// payload, and wherever else serde decodes the struct, a JSON column read back among them. It
/// reaches what an `Option`, a `Vec`, a `Secret` and async-graphql's `MaybeUndefined` hold, one
/// inside another; a nested `#[input]` names its own pipes.
///
/// Nothing else is altered: neither a field naming no pipe, a password first, nor the default of
/// an absent one, nor a value a service builds, which calls [`normalize`](FieldPipe::normalize). An
/// absent field is `None` where its type is written `Option<…>`; one an alias hides is refused as
/// missing.
///
/// It refuses nothing, which is a rule's, and gives the same value run twice: a client sends back
/// what it read.
///
/// ```
/// use nest_rs_core::input;
/// use nest_rs_pipes::{FieldPipe, Trim, validator::Validate};
///
/// struct Slug;
///
/// impl FieldPipe for Slug {
///     type Value = String;
///     fn normalize(value: &mut String) {
///         *value = value.to_lowercase().replace(' ', "-");
///     }
/// }
///
/// #[input]
/// struct PostDto {
///     #[pipe(Trim, Slug)]
///     #[validate(length(max = 11))]
///     slug: String,
///     #[pipe(Trim)]
///     summary: Option<String>,
/// }
///
/// let post: PostDto = serde_json::from_str(r#"{ "slug": "  Hello World  " }"#)?;
/// assert_eq!(post.slug, "hello-world");
/// assert!(post.validate().is_ok());
/// assert!(post.summary.is_none());
/// # Ok::<(), serde_json::Error>(())
/// ```
pub use nest_rs_core::__private::FieldPipe;

impl<P: FieldPipe> Pipe for P {
    type In = P::Value;
    type Out = P::Value;
    fn transform(mut input: P::Value) -> Result<P::Value, PipeError> {
        P::normalize(&mut input);
        Ok(input)
    }
}
