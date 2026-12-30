//! [`StoredAs`] — a type of the app's, in a column of another type.

use nest_rs_core::__private::short_type_name;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::aggregate::Extreme;
use crate::comparison::Containing;
use crate::condition::Condition;
use crate::expression::Expr;
use crate::value::{
    Array, Equal, Listed, Numeric, Ordered, Ranked, Scalar, SqlType, Textual, Value, Whole, is_no,
};

/// A type of the app's, kept in a column of another type, which `#[column_type]` declares.
///
/// It is compared, ordered and listed wherever what it is stored as is, and parsed each
/// time it is read, from a row or from a body, by the one `TryFrom` that says what is
/// valid.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::{column_type, entity};
///
/// #[column_type(String)]
/// struct Email(String);
///
/// impl TryFrom<String> for Email {
///     type Error = &'static str;
///
///     fn try_from(text: String) -> Result<Self, Self::Error> {
///         if text.contains('@') { Ok(Self(text)) } else { Err("an email has an @") }
///     }
/// }
///
/// #[entity]
/// struct User {
///     id: i64,
///     email: Email,
/// }
///
/// let email = Email::try_from(String::from("zoe@example.com"))?;
/// let users = Repo::<User>::unscoped().filter(User::email.eq(email));
/// let asked = r#" WHERE t1."email" OPERATOR(pg_catalog.=) $1::pg_catalog.text"#;
/// assert!(users.statement().unwrap().text().ends_with(asked));
///
/// let refused = serde_json::from_str::<Email>(r#""zoe""#).unwrap_err();
/// assert!(refused.to_string().starts_with("this is no `Email`"));
/// # Ok::<(), &'static str>(())
/// ```
pub trait StoredAs: Sized + Clone + Send + Sync + 'static {
    /// What its column holds.
    type As: Scalar;

    /// What is stored.
    fn store(self) -> Self::As;

    /// It, where `stored` is one.
    fn parse(stored: Self::As) -> Option<Self>;
}

/// What a value of `T` is parsed into, by the app's own `TryFrom`.
#[diagnostic::on_unimplemented(
    message = "nothing says which `{T}` is a `{Self}`",
    note = "write `impl TryFrom<{T}> for {Self}`, the one place that says it, or `impl From<{T}>` where every one is"
)]
pub trait ParsedFrom<T>: Sized {
    /// It, where `from` is one.
    fn parsed(from: T) -> Option<Self>;
}

#[diagnostic::do_not_recommend]
impl<T, S: TryFrom<T>> ParsedFrom<T> for S {
    fn parsed(from: T) -> Option<Self> {
        Self::try_from(from).ok()
    }
}

/// What converts into a `T` whatever its value.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` does not convert into a `{T}` whatever its value",
    label = "one may have no `{T}`",
    note = "the field of a `#[column_type]` is what its column holds, `#[column_type(i64)] struct Votes(i64);`, whose `TryFrom<i64>` refuses a negative, or a type that converts into it by `From`, and from it too for a `Uuid`"
)]
pub trait ConvertedInto<T> {
    /// It, as a `T`.
    fn converted(self) -> T;
}

#[diagnostic::do_not_recommend]
impl<T, S: Into<T>> ConvertedInto<T> for S {
    fn converted(self) -> T {
        self.into()
    }
}

#[diagnostic::do_not_recommend]
impl<S: StoredAs> Scalar for S {
    const SQL: SqlType = <S::As as Scalar>::SQL;

    fn into_value(self) -> Value {
        Scalar::into_value(self.store())
    }

    fn from_value(value: Value) -> Result<Self, String> {
        Self::parse(Scalar::from_value(value)?).ok_or_else(is_no::<Self>)
    }
}

#[diagnostic::do_not_recommend]
impl<S: StoredAs> Whole for S {}

macro_rules! as_what_it_is_stored_as {
    ($($marker:ident),+) => {$(
        #[diagnostic::do_not_recommend]
        impl<S: StoredAs<As: $marker>> $marker for S {}
    )+};
}

as_what_it_is_stored_as!(Equal, Listed, Ordered, Ranked, Textual, Numeric, Extreme);

#[diagnostic::do_not_recommend]
impl<S: StoredAs<As: Array>> Array for S {
    type Item = <S::As as Array>::Item;
}

#[diagnostic::do_not_recommend]
impl<P, S: StoredAs<As: Containing<P>>> Containing<P> for S {
    fn contains<E>(held: Expr, part: P) -> Condition<E> {
        <S::As as Containing<P>>::contains(held, part)
    }
}

/// `held` as a body says what it is stored as.
pub fn serialize_stored<S, Z>(held: &S, serializer: Z) -> Result<Z::Ok, Z::Error>
where
    S: StoredAs<As: Serialize>,
    Z: Serializer,
{
    held.clone().store().serialize(serializer)
}

/// The `S` a body says: the app's own refusal, which may quote the value, is dropped.
pub fn deserialize_stored<'de, S, D>(deserializer: D) -> Result<S, D::Error>
where
    S: StoredAs<As: Deserialize<'de>>,
    D: Deserializer<'de>,
{
    let stored = Deserialize::deserialize(deserializer)?;
    let refused = || D::Error::custom(format!("this is no `{}`", short_type_name::<S>()));
    S::parse(stored).ok_or_else(refused)
}
