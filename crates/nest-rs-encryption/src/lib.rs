//! Encryption of what a NestRS app stores, under keys that rotate.
//!
//! Import [`EncryptionModule`], inject `Arc<Encrypter>`, and name what each
//! value is with [`purpose!`]: [`Encrypter::encrypt`] answers the text to store,
//! and [`Encrypter::keyed_hash`] what a value is looked up by. A queue declared
//! `encrypted` needs none of it.
//!
//! A value is encrypted with AES-256-GCM under a key derived for it alone with
//! HKDF-SHA-256. The cipher is no extension point; a key held elsewhere comes
//! through [`EncryptionModule::for_root`].

#![warn(missing_docs)]

mod config;
mod encrypter;
mod error;
mod key;
mod module;
mod purpose;

pub use config::EncryptionConfig;
pub use encrypter::Encrypter;
pub use error::EncryptionError;
pub use key::EncryptionKey;
pub use module::{EncryptionModule, EncryptionSetup};
pub use purpose::Purpose;

#[doc(hidden)]
pub mod __private {
    //! Called by [`purpose!`](macro@crate::purpose)'s expansion. Not API: may
    //! change in any release.

    pub use nest_rs_core::inventory;

    pub use crate::purpose::{Declared, declare};
}
