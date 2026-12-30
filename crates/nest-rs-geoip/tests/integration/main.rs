//! Integration tests mirroring `src/`; `country_code` carries its own unit tests.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod geoip;
mod module;

use std::net::IpAddr;

use nest_rs_geoip::{CountryCode, TARGET};
use nest_rs_testing::{CapturedEvent, LogCapture};

pub(crate) fn ip(address: &str) -> IpAddr {
    address.parse().expect("an address")
}

pub(crate) fn code(country: Option<CountryCode>) -> Option<String> {
    country.map(String::from)
}

/// Every line the crate filed.
pub(crate) fn lines(logs: &LogCapture) -> Vec<CapturedEvent> {
    logs.events()
        .into_iter()
        .filter(|event| event.target == TARGET)
        .collect()
}
