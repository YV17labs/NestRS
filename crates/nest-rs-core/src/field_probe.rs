//! [`FieldProbe`]: whether the container provides the type of a field no
//! `#[inject]` stands on, asked of the compiler since no decorator reads it off
//! a spelling.

use std::marker::PhantomData;
use std::ops::Deref;
use std::sync::Arc;

use crate::ProviderResidency;

/// What the container provides, bare or in what a `Default` would hide it in.
pub trait Provided {}

impl<T: ProviderResidency> Provided for T {}

impl<T: Provided> Provided for Option<T> {}

impl<T: Provided> Provided for Arc<T> {}

/// The type of a field its host leaves to a `Default`. `__nestrs_field` answers
/// [`ProvidedField`] where it is [`Provided`], and by autoderef [`OwnField`]
/// where it is not.
pub struct FieldProbe<T>(FieldProbeFallback<T>);

impl<T> FieldProbe<T> {
    /// The probe for the type `T`.
    pub const fn new() -> Self {
        Self(FieldProbeFallback(PhantomData))
    }
}

impl<T> Default for FieldProbe<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Provided> FieldProbe<T> {
    /// A type the container provides.
    pub fn __nestrs_field(&self) -> ProvidedField {
        ProvidedField
    }
}

impl<T> Deref for FieldProbe<T> {
    type Target = FieldProbeFallback<T>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// What [`FieldProbe`] answers where its own method does not hold.
pub struct FieldProbeFallback<T>(PhantomData<fn() -> T>);

impl<T> FieldProbeFallback<T> {
    /// A type of the host's own.
    pub fn __nestrs_field(&self) -> OwnField {
        OwnField
    }
}

/// What a [`FieldProbe`] answers.
pub trait FieldAnswer {
    /// Whether the container provides the field's type.
    const PROVIDED: bool;
}

/// A field whose type the container provides, refused beside every use of this.
pub struct ProvidedField;

impl FieldAnswer for ProvidedField {
    const PROVIDED: bool = true;
}

impl ProvidedField {
    /// A value of any type for a constructor no build holds: it asks for no
    /// `Default`, so rustc adds nothing to the refusal.
    pub fn __nestrs_filled<S>(self, _seat: ()) -> S {
        unreachable!("the field is refused at compile time")
    }
}

/// A field of the host's own state.
pub struct OwnField;

impl FieldAnswer for OwnField {
    const PROVIDED: bool = false;
}

impl OwnField {
    /// The `Default` the expansion wrote.
    #[inline]
    pub fn __nestrs_filled<S>(self, seat: S) -> S {
        seat
    }
}

/// Whether the container provides `T`, read off what `_ask` answers and never by
/// calling it.
///
/// A field naming a parameter of its host is refused where the host is built with
/// a type for each:
///
/// ```compile_fail,E0080
/// use nest_rs_core::{Instanced, Module, injectable, instance, module};
///
/// #[instance]
/// struct Cache;
///
/// #[injectable]
/// struct Reader<I: Send + Sync + 'static> {
///     config: Option<Instanced<I, u8>>,
/// }
///
/// impl<I: Send + Sync + 'static> Default for Reader<I> {
///     fn default() -> Self {
///         Self { config: None }
///     }
/// }
///
/// #[module(providers = [Reader<Cache>])]
/// struct AppModule;
///
/// let _ = nest_rs_core::App::builder().module::<AppModule>();
/// ```
pub const fn is_provided<T, A: FieldAnswer>(_ask: fn(FieldProbe<T>) -> A) -> bool {
    A::PROVIDED
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::is_provided;
    use crate::ProviderResidency;

    struct AllowList;

    impl ProviderResidency for AllowList {
        const SINGLETON: bool = true;
    }

    struct PerRequest;

    impl ProviderResidency for PerRequest {
        const SINGLETON: bool = false;
    }

    type Shared = Option<Arc<AllowList>>;

    #[test]
    fn a_type_the_container_provides_is_known_in_every_shape_a_default_hides_it_in() {
        assert!(is_provided::<AllowList, _>(|probe| probe.__nestrs_field()));
        assert!(is_provided::<PerRequest, _>(|probe| probe.__nestrs_field()));
        assert!(is_provided::<Option<AllowList>, _>(
            |probe| probe.__nestrs_field()
        ));
        assert!(is_provided::<Shared, _>(|probe| probe.__nestrs_field()));
    }

    #[test]
    fn any_other_type_is_its_hosts_own() {
        assert!(!is_provided::<u64, _>(|probe| probe.__nestrs_field()));
        assert!(!is_provided::<Arc<Mutex<u64>>, _>(
            |probe| probe.__nestrs_field()
        ));
        assert!(!is_provided::<Vec<AllowList>, _>(
            |probe| probe.__nestrs_field()
        ));
    }
}
