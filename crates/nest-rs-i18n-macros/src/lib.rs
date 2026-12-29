//! Proc macro of [`nest-rs-i18n`], which re-exports it: `t!`, whose every sentence is
//! read and checked as it compiles.
//!
//! [`nest-rs-i18n`]: https://docs.rs/nest-rs-i18n
#![warn(missing_docs)]

mod catalog;
mod forms;
mod locales;
mod pages;
mod t;

use std::path::PathBuf;

use proc_macro::TokenStream;

/// Say a sentence of the crate's `locales/`, in the language of its reader.
///
/// `nest-rs-i18n` documents it, with an example.
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(t::expand(input.into(), &this_crate())).into()
}

/// What `#[module]` writes for the crate's `locales/`.
#[doc(hidden)]
#[proc_macro]
pub fn locales(input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(locales::expand(input.into(), &this_crate())).into()
}

/// What `#[mail]` writes for a mail whose subject is a `t!`.
#[doc(hidden)]
#[proc_macro]
pub fn pages(input: TokenStream) -> TokenStream {
    pages::expand(input.into(), &this_crate()).into()
}

/// The framework's own sentences in the languages of `nest-rs-i18n`'s `locales/`.
#[doc(hidden)]
#[proc_macro]
pub fn shipped(_: TokenStream) -> TokenStream {
    locales::shipped(&this_crate()).into()
}

/// The folder of the crate being compiled, which Cargo names.
#[expect(
    clippy::disallowed_methods,
    reason = "Cargo's own variable, read while compiling: no app's configuration"
)]
fn this_crate() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(PathBuf::new, PathBuf::from)
}
