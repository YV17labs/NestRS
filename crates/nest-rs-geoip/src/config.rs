//! [`GeoIpConfig`] — the country file a deployment names, from `<PREFIX>_GEOIP__*`.

use std::path::PathBuf;

use nest_rs_config::config;

/// The country file addresses are looked up in, set through `<PREFIX>_GEOIP__*` or pinned
/// through [`GeoIpModule::for_root`](crate::GeoIpModule::for_root).
#[config(namespace = "geoip")]
#[derive(Clone, Debug, Default)]
pub struct GeoIpConfig {
    /// The path of an MMDB country file, `<PREFIX>_GEOIP__DATABASE`, relative to the working
    /// directory. Unset, every address has no country.
    pub database: Option<PathBuf>,
}
