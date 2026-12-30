//! [`GeoIpError`] — why a country file cannot be used, which one line says at boot.

use std::io;

use maxminddb::MaxMindDbError;

use crate::geoip::READ_WAIT;

#[derive(Debug, thiserror::Error)]
pub(crate) enum GeoIpError {
    #[error("the file could not be read")]
    Read(#[source] io::Error),
    #[error("the file was not read within {} s", READ_WAIT.as_secs())]
    Unanswered,
    #[error("the file is not in the MMDB format: still compressed, or damaged")]
    Format(#[source] MaxMindDbError),
    #[error("the file holds no country: it is of another kind, such as an ASN one")]
    NoCountry,
}
