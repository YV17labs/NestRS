//! Internationalization for nestrs.
//!
//! A crate's sentences live in its `locales/`, one file a language, `locales/fr.toml`,
//! read as [rust-i18n](https://docs.rs/rust-i18n) reads them. [`t!`] says one in the
//! language of its reader, and a sentence a language lacks, a value it leaves out or a
//! plural form it takes and is not given refuses the build.
//!
//! The app speaks the languages of its files, once it imports a module of the crate
//! holding them: [`I18nModule`] comes with it, and [`I18nConfig`] names the language of
//! whom asks for none.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod config;
mod error;
mod formatted;
#[cfg(feature = "http")]
mod http;
mod languages;
mod module;
mod sentence;
mod wording;

/// This crate's span target — what the app's languages leave in English, at boot.
pub const TARGET: &str = "nest_rs::i18n";

pub use config::I18nConfig;
pub use error::I18nError;
pub use formatted::{
    FormattedDate, FormattedNumber, ToDate, ToTime, date, date_time, number, time,
};
pub use module::{I18nModule, I18nSetup};
pub use nest_rs_core::__private::{Locale, SavedLocale, UriLocale, current_locale};
/// Say a sentence of the crate's `locales/`, by its section and its key, in the language
/// of its reader.
///
/// `locales/en.toml`, beside the crate's `Cargo.toml`:
///
/// ```toml
#[doc = include_str!("../locales/en.toml")]
/// ```
///
/// ```
/// use nest_rs_i18n::t;
///
/// # let (order, cart) = (1042, ["a book", "a pen", "a lamp"]);
/// assert_eq!(t!("orders.confirmed", id = order), "Your order 1042 is confirmed.");
/// assert_eq!(t!("orders.items", count = cart.len()), "3 items in your cart.");
/// ```
///
/// - A value is given by name, `id = order`, or `id` alone for a variable of that name,
///   and is said as it prints. A sentence taking none is a `&'static str`, any other a
///   `String`.
/// - A sentence said by its number holds a text by plural form and takes `count`, a whole
///   number: `0` or `1` where written, then the form CLDR gives the number in the
///   language, and `other` below zero. A form one number takes, as English's `one`, may
///   leave the number out; `0` and `1` may leave any value out.
/// - The number a sentence is said by is written in the language's digits. Any other prints
///   as it is, `count` in a sentence said one way included, unless given through
///   [`number`], a day or a time through [`date`], [`time`] and [`date_time`].
/// - `locale = reader` says it in that [`Locale`], or in the running unit's for a `None`.
///
/// Every language holds every sentence called, with the same values; a variant,
/// `fr-CA.toml`, only what it says otherwise than `fr.toml`.
pub use nest_rs_i18n_macros::t;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions. Not API: may change in any release.

    pub use nest_rs_i18n_macros::{locales, pages};

    pub use crate::languages::Locales;
    pub use crate::module::RUNTIME;
    pub use crate::sentence::{WholeNumber, counted, filled, said};
    pub use crate::wording::Worded;
}
