//! [`FieldProbe`]: whether the container provides the type of a field no
//! `#[inject]` stands on, asked of the compiler since no decorator reads it off
//! a spelling.

use std::marker::PhantomData;
use std::sync::Arc;

use crate::ProviderResidency;

/// What the container provides, bare or in what a `Default` would hide it in.
pub trait Provided {}

impl<T: ProviderResidency + ?Sized> Provided for T {}

impl<T: Provided> Provided for Option<T> {}

impl<T: Provided + ?Sized> Provided for Arc<T> {}

/// The type of a field its host leaves to a `Default`. Its own items answer where
/// the type is [`Provided`], and [`OwnField`]'s where they do not hold: an
/// inherent item wins over a trait's.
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
pub struct FieldProbe<T: ?Sized>(pub PhantomData<fn() -> T>);

impl<T: Provided + ?Sized> FieldProbe<T> {
    /// The container provides the type, so the field is refused.
    pub const __NESTRS_PROVIDED: bool = true;

    /// A value of any type for a constructor no build holds: it asks for no
    /// `Default`, so rustc adds nothing to the refusal.
    pub fn __nestrs_filled<S>(self, _seat: ()) -> S {
        unreachable!("the field is refused at compile time")
    }
}

/// What a [`FieldProbe`] answers of a type that is its host's own.
pub trait OwnField: Sized {
    /// The container provides no such type.
    const __NESTRS_PROVIDED: bool = false;

    /// The `Default` the expansion wrote.
    #[inline]
    fn __nestrs_filled<S>(self, seat: S) -> S {
        seat
    }
}

impl<T: ?Sized> OwnField for FieldProbe<T> {}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{FieldProbe, OwnField as _};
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
        let asked = [
            <FieldProbe<AllowList>>::__NESTRS_PROVIDED,
            <FieldProbe<PerRequest>>::__NESTRS_PROVIDED,
            <FieldProbe<Option<AllowList>>>::__NESTRS_PROVIDED,
            <FieldProbe<Shared>>::__NESTRS_PROVIDED,
        ];
        assert_eq!(asked, [true; 4]);
    }

    #[test]
    fn any_other_type_is_its_hosts_own() {
        let asked = [
            <FieldProbe<u64>>::__NESTRS_PROVIDED,
            <FieldProbe<dyn std::fmt::Debug>>::__NESTRS_PROVIDED,
            <FieldProbe<Arc<Mutex<u64>>>>::__NESTRS_PROVIDED,
            <FieldProbe<Vec<AllowList>>>::__NESTRS_PROVIDED,
        ];
        assert_eq!(asked, [false; 4]);
    }
}
