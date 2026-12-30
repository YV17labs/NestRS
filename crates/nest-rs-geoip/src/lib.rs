//! The country an IP address is in, read from a file of the deployment's own.
//!
//! Import [`GeoIpModule`], name an MMDB country file in `<PREFIX>_GEOIP__DATABASE`, inject
//! `Arc<GeoIp>` and ask [`GeoIp::country_of`]. The file is read once, at boot, and kept in
//! memory: nothing is sent to anyone, and a newer file is for the next start. The crate
//! ships no data, and the lookup is no extension point.
//!
//! A country is a hint, never proof of where somebody is, so nothing is refused for the
//! want of one: the file is exempt from the boot proof and ships no health indicator. An
//! app with no file, or a bad one, boots, says so once, and every address has no country.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod config;
mod country_code;
mod error;
mod geoip;
mod module;

/// This crate's span target: what became of the country file at boot, and a lookup it
/// failed. No line of it holds an address.
pub const TARGET: &str = "nest_rs::geoip";

pub use config::GeoIpConfig;
pub use country_code::{CountryCode, CountryCodeError};
pub use geoip::GeoIp;
pub use module::{GeoIpModule, GeoIpSetup};

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's sibling crates. Not API: may change in any release.

    pub use crate::geoip::opened;
}
