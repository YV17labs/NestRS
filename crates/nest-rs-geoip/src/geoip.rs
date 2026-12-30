//! [`GeoIp`] — the country file, opened once, and what an address is looked up in.

use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use chrono::DateTime;
use maxminddb::{LookupResult, MaxMindDbError, PathElement, Reader, WithinOptions};
use nest_rs_config::__private::read_bounded;
use nest_rs_config::Namespaced as _;
use nest_rs_core::{Unanswered, contained_panic, error_message, within};

use crate::error::GeoIpError;
use crate::{CountryCode, GeoIpConfig, TARGET};

type CountryFile = Reader<Vec<u8>>;

/// The most a country file holds: the largest one published, 401 MB, and a margin.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// How long the boot waits for the file, which a mount that hangs never gives.
pub(crate) const READ_WAIT: Duration = Duration::from_secs(10);

/// The country an address is in, read from the file the deployment names: injected as
/// `Arc<GeoIp>` where [`GeoIpModule`](crate::GeoIpModule) is imported.
///
/// ```
/// use std::sync::Arc;
///
/// use nest_rs_core::injectable;
/// use nest_rs_geoip::{CountryCode, GeoIp};
/// use nest_rs_http::ClientIp;
///
/// #[injectable]
/// struct SessionsService {
///     #[inject]
///     geoip: Arc<GeoIp>,
/// }
///
/// impl SessionsService {
///     fn opened_from(&self, client: ClientIp) -> Option<CountryCode> {
///         self.geoip.country_of(client)
///     }
/// }
/// ```
pub struct GeoIp {
    file: Option<CountryFile>,
}

impl nest_rs_core::ProviderResidency for GeoIp {
    const SINGLETON: bool = true;
}

impl GeoIp {
    /// The country `client` is in: a request's `ClientIp`, an address, or none of one.
    ///
    /// `None` where the file does not say, where there is no file, and for a client a proxy
    /// named no address of. A guess all the same, since a VPN answers from its own country:
    /// never what decides who may do what.
    pub fn country_of(&self, client: impl Into<Option<IpAddr>>) -> Option<CountryCode> {
        let file = self.file.as_ref()?;
        let address = client.into()?.to_canonical();
        // Asked for an IPv6 address, a file of IPv4 ones answers an error.
        if address.is_ipv6() && file.metadata().ip_version == 4 {
            return None;
        }
        file.lookup(address)
            .and_then(|record| country(&record))
            .unwrap_or_else(|failed| {
                tracing::warn!(
                    target: TARGET,
                    error = %error_message(&failed),
                    "country lookup failed; this address has no country",
                );
                None
            })
    }

    pub(crate) async fn open(config: &GeoIpConfig) -> Self {
        let Some(database) = &config.database else {
            tracing::info!(
                target: TARGET,
                variable = GeoIpConfig::DATABASE.var(GeoIpConfig::NAMESPACE),
                "no country file is set; every address has no country",
            );
            return Self { file: None };
        };
        let path = database.clone();
        let file = match read(move || country_file(&path)).await {
            Ok(file) => file,
            Err(unusable) => {
                tracing::warn!(
                    target: TARGET,
                    database = %database.display(),
                    error = %error_message(&unusable),
                    "country file unusable; every address has no country",
                );
                return Self { file: None };
            }
        };
        let metadata = file.metadata();
        let built = i64::try_from(metadata.build_epoch)
            .ok()
            .and_then(|seconds| DateTime::from_timestamp(seconds, 0));
        tracing::info!(
            target: TARGET,
            database = %database.display(),
            database_type = metadata.database_type,
            built = built.map(|at| tracing::field::display(at.date_naive())),
            ip_version = metadata.ip_version,
            "country file open",
        );
        Self { file: Some(file) }
    }
}

/// `open`'s answer, off the runtime's threads, which a file does not hand over to.
async fn read(
    open: impl FnOnce() -> Result<CountryFile, GeoIpError> + Send + 'static,
) -> Result<CountryFile, GeoIpError> {
    match within(READ_WAIT, async { tokio::task::spawn_blocking(open).await }).await {
        Ok(Ok(opened)) => opened,
        // tokio's conversion says a panic without its payload, which the hook filed.
        Ok(Err(failed)) => Err(GeoIpError::Read(failed.into())),
        Err(Unanswered::Panicked(payload)) => {
            contained_panic!(target: TARGET, payload.as_ref(), "the country file's read panicked");
            Err(GeoIpError::Read(io::Error::other("its read panicked")))
        }
        Err(_elapsed) => Err(GeoIpError::Unanswered),
    }
}

fn country_file(path: &Path) -> Result<CountryFile, GeoIpError> {
    let bytes = read_bounded(path, MAX_FILE_BYTES).map_err(GeoIpError::Read)?;
    let file = Reader::from_source(bytes).map_err(GeoIpError::Format)?;
    // A file of another kind opens as well and answers nothing, in silence: one country is
    // found before it is taken.
    for network in file
        .networks(WithinOptions::default())
        .map_err(GeoIpError::Format)?
    {
        let found = network.and_then(|network| country(&network));
        if found.map_err(GeoIpError::Format)?.is_some() {
            return Ok(file);
        }
    }
    Err(GeoIpError::NoCountry)
}

fn country(record: &LookupResult<'_, Vec<u8>>) -> Result<Option<CountryCode>, MaxMindDbError> {
    let code =
        record.decode_path::<&str>(&[PathElement::Key("country"), PathElement::Key("iso_code")])?;
    // `ZZ`, or whatever else a vendor writes for none, is no country.
    Ok(code.and_then(|code| code.parse().ok()))
}

/// Over `bytes`, a file a test made.
pub fn opened(bytes: Vec<u8>) -> Result<GeoIp, MaxMindDbError> {
    Ok(GeoIp {
        file: Some(Reader::from_source(bytes)?),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// A blocked thread keeps a paused clock still, so the test moves it.
    #[tokio::test(start_paused = true)]
    async fn a_file_a_mount_never_gives_is_given_up_after_the_wait() {
        let (release, held) = mpsc::channel::<()>();
        let reading = tokio::spawn(read(move || {
            held.recv().expect_err("released by its drop");
            Err(GeoIpError::NoCountry)
        }));
        tokio::task::yield_now().await;
        tokio::time::advance(READ_WAIT).await;
        tokio::task::yield_now().await;
        assert!(reading.is_finished(), "the wait is over");
        let given_up = reading.await.expect("no panic").expect_err("no file");
        assert_eq!(given_up.to_string(), "the file was not read within 10 s");
        drop(release);
    }

    #[tokio::test]
    async fn a_read_that_panics_is_an_error_saying_so_without_its_payload() {
        let failed = read(|| panic!("marked")).await.expect_err("no file");
        let said = error_message(&failed);
        assert!(said.contains("panicked"), "{said}");
        assert!(!said.contains("marked"), "{said}");
    }
}
