//! [`DocumentProbe`] — whether a column is a document of any shape, asked of the compiler: it goes
//! out whole, whatever a later write put there, and an alias hides none.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use crate::json::Json;
use crate::stored_as::StoredAs;

/// The type of a column that goes out, for the compiler to be asked whether it says its shape.
///
/// [`goes_out`](Self::goes_out) has an inherent arm, which method resolution prefers and which is
/// there for an `AnyDocument` alone, and [`DocumentProbeFallback`]'s for any other type.
pub struct DocumentProbe<T>(pub PhantomData<fn() -> T>);

impl<T: AnyDocument> DocumentProbe<T> {
    /// Refused, by a bound no type meets.
    pub fn goes_out(&self)
    where
        T: OfItsShape,
    {
    }
}

/// What a type that says its shape answers.
pub trait DocumentProbeFallback {
    /// Nothing to refuse.
    fn goes_out(&self) {}
}

impl<T> DocumentProbeFallback for DocumentProbe<T> {}

/// What an `AnyDocument` that goes out must be, and none is.
#[diagnostic::on_unimplemented(
    message = "a document goes out by its type, and `{Self}` says none",
    label = "this goes out whole, whatever a later write puts there",
    note = "declare it `Json<Preferences>`, an `#[output]` of yours"
)]
pub trait OfItsShape {}

/// A column that keeps an [`AnyShape`].
pub trait AnyDocument {}

impl<T: AnyShape> AnyDocument for Json<T> {}
impl<T: AnyDocument> AnyDocument for Option<T> {}
impl<T: AnyDocument> AnyDocument for Vec<T> {}
impl<S: StoredAs<As: AnyDocument>> AnyDocument for S {}

/// Any JSON, whatever list, map or pointer holds it. A struct of the app's is none, nor a tuple, nor a
/// set: one it holds is a line of its own there.
pub trait AnyShape {}

impl AnyShape for serde_json::Value {}
impl AnyShape for serde_json::value::RawValue {}
impl AnyShape for serde_json::Map<String, serde_json::Value> {}
impl<T: AnyShape> AnyShape for Option<T> {}
impl<T: AnyShape> AnyShape for [T] {}
impl<T: AnyShape, const N: usize> AnyShape for [T; N] {}
impl<T: AnyShape> AnyShape for Vec<T> {}
impl<T: AnyShape> AnyShape for VecDeque<T> {}
impl<T: AnyShape + ?Sized> AnyShape for Box<T> {}
impl<T: AnyShape + ?Sized> AnyShape for Rc<T> {}
impl<T: AnyShape + ?Sized> AnyShape for Arc<T> {}
impl<T: AnyShape + ToOwned + ?Sized> AnyShape for Cow<'_, T> {}
impl<K, T: AnyShape> AnyShape for BTreeMap<K, T> {}
impl<K, T: AnyShape, S> AnyShape for HashMap<K, T, S> {}

#[cfg(test)]
mod tests {
    use serde_json::value::RawValue;

    use super::*;

    /// It takes schemars' own `raw_value1` to go out, which an app may turn on.
    #[test]
    fn a_json_left_unread_is_a_document_of_any_shape() {
        fn any<T: AnyDocument>() {}
        any::<Json<Box<RawValue>>>();
        any::<Option<Json<Vec<Arc<RawValue>>>>>();
        any::<Json<Rc<Cow<'static, [Box<RawValue>]>>>>();
    }
}
