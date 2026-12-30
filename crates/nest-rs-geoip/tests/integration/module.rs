//! Covers `src/module.rs` — the bare import, the pin, and every file an app boots without.

use std::fs::File;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nest_rs_core::{App, Module, injectable, module};
use nest_rs_geoip::{GeoIp, GeoIpConfig, GeoIpModule};
use nest_rs_testing::__private::country_file;
use nest_rs_testing::{CapturedEvent, LogCapture};
use tempfile::TempDir;

use crate::{code, ip, lines};

const ADDRESS: &str = "203.0.113.9";
/// The empty file, compressed.
const GZIP: &[u8] = b"\x1f\x8b\x08\0\0\0\0\0\0\x03\x03\0\0\0\0\0\0\0\0\0";

/// Runs `boot` in a process whose `<PREFIX>_GEOIP__DATABASE` is `database`, read off the
/// process environment, which `figment::Jail` scopes to its closure.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn jailed<F, T>(database: Option<&Path>, boot: impl FnOnce() -> F) -> T
where
    F: Future<Output = T>,
{
    let mut out = None;
    figment::Jail::expect_with(|jail| {
        if let Some(database) = database {
            jail.set_env(
                nest_rs_config::var_name("geoip", "DATABASE"),
                database.display(),
            );
        }
        out = Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(boot()),
        );
        Ok(())
    });
    out.expect("the jailed boot ran")
}

#[injectable]
struct SessionsService {
    #[inject]
    geoip: Arc<GeoIp>,
}

#[module(imports = [GeoIpModule], providers = [SessionsService])]
struct BareModule;

/// The country of [`ADDRESS`] in a booted `M`, and the one line the boot filed.
async fn boots<M: Module + 'static>() -> (Option<String>, CapturedEvent) {
    let logs = LogCapture::install();
    let app = App::builder()
        .module::<M>()
        .build()
        .await
        .expect("no file stops an app");
    let svc = app.container().get::<SessionsService>().expect("listed");
    let country = code(svc.geoip.country_of(ip(ADDRESS)));
    let [line] = &lines(&logs)[..] else {
        panic!("one line: {:?}", lines(&logs));
    };
    (country, line.clone())
}

/// The path of a file `name` holding `bytes` in `scratch`.
fn holding(scratch: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = scratch.path().join(name);
    std::fs::write(&path, bytes).expect("written");
    path
}

fn of(country: &str) -> Vec<u8> {
    country_file(6, "iso_code", &[(ip(ADDRESS), country)])
}

#[test]
fn the_bare_import_opens_the_file_the_variable_names_and_says_what_it_is() {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let path = holding(&scratch, "country.mmdb", &of("FR"));
    let (country, line) = jailed(Some(&path), boots::<BareModule>);
    assert_eq!(country.as_deref(), Some("FR"));
    assert_eq!(
        (&*line.level, &*line.message),
        ("info", "country file open")
    );
    let said = |field: &str| line.field(field).expect("said");
    assert_eq!(said("database"), path.display().to_string());
    assert_eq!(said("database_type"), "nestrs-Country-Test");
    assert_eq!(said("built"), "2026-12-01");
    assert_eq!(said("ip_version"), "6");
}

#[test]
fn for_root_pins_a_file_under_the_process_variable() {
    /// The pinned file, relative to the directory the test runs in.
    const PINNED: &str = "pinned.mmdb";

    #[module(
        imports = [GeoIpModule::for_root(GeoIpConfig { database: Some(PINNED.into()) })],
        providers = [SessionsService],
    )]
    struct PinnedModule;

    let scratch = tempfile::tempdir().expect("a scratch directory");
    let set = holding(&scratch, "set.mmdb", &of("CA"));
    let pinned = || async {
        std::fs::write(PINNED, of("FR")).expect("written in the jail");
        boots::<PinnedModule>().await.0
    };
    assert_eq!(jailed(None, pinned).as_deref(), Some("FR"));
    assert_eq!(jailed(Some(&set), pinned).as_deref(), Some("CA"));
}

#[test]
fn an_app_with_no_file_boots_and_says_so_naming_the_variable() {
    for unset in [None, Some(Path::new(""))] {
        let (country, line) = jailed(unset, boots::<BareModule>);
        assert_eq!(country, None);
        assert_eq!(
            (&*line.level, &*line.message),
            (
                "info",
                "no country file is set; every address has no country"
            )
        );
        assert_eq!(
            line.field("variable").as_deref(),
            Some("NESTRS_GEOIP__DATABASE")
        );
    }
}

#[test]
fn an_app_whose_file_cannot_be_used_boots_and_says_why() {
    const UNREAD: &str = "the file could not be read: ";
    const NOT_MMDB: &str = "the file is not in the MMDB format: still compressed, or damaged: ";
    const NO_COUNTRY: &str = "the file holds no country: it is of another kind, such as an ASN one";

    let scratch = tempfile::tempdir().expect("a scratch directory");
    let whole = of("FR");
    let oversized = scratch.path().join("oversized.mmdb");
    File::create(&oversized)
        .and_then(|file| file.set_len(512 * 1024 * 1024 + 1))
        .expect("a file of no block");
    let irregular = format!("{UNREAD}not a regular file — a directory, a device or a pipe");

    for (path, why) in [
        (
            scratch.path().join("missing.mmdb"),
            format!("{UNREAD}No such file"),
        ),
        (scratch.path().to_owned(), irregular.clone()),
        ("/dev/zero".into(), irregular),
        (
            oversized,
            format!("{UNREAD}the file is larger than 536870912 bytes"),
        ),
        (holding(&scratch, "empty.mmdb", b""), NOT_MMDB.into()),
        (holding(&scratch, "country.mmdb.gz", GZIP), NOT_MMDB.into()),
        (
            holding(&scratch, "cut.mmdb", &whole[..whole.len() - 1]),
            NOT_MMDB.into(),
        ),
        (
            holding(
                &scratch,
                "asn.mmdb",
                &country_file(6, "asn", &[(ip(ADDRESS), "FR")]),
            ),
            NO_COUNTRY.into(),
        ),
        (
            holding(&scratch, "unknown.mmdb", &of("ZZ")),
            NO_COUNTRY.into(),
        ),
        (
            holding(&scratch, "none.mmdb", &country_file(6, "iso_code", &[])),
            NO_COUNTRY.into(),
        ),
    ] {
        let (country, line) = jailed(Some(&path), boots::<BareModule>);
        assert_eq!(country, None, "{path:?}");
        assert_eq!(
            (&*line.level, &*line.message),
            (
                "warn",
                "country file unusable; every address has no country"
            ),
            "{path:?}"
        );
        assert_eq!(line.field("database"), Some(path.display().to_string()));
        let said = line.field("error").expect("the cause");
        assert!(said.starts_with(&why), "{path:?}: {said}");
    }
}

#[tokio::test]
async fn a_lookup_no_import_provides_is_refused_naming_its_module() {
    #[module(providers = [SessionsService])]
    struct WithoutTheImport;

    let Err(refused) = App::builder().module::<WithoutTheImport>().build().await else {
        panic!("no module provides GeoIp");
    };
    let said = format!("{refused:#}");
    assert!(said.contains("nest_rs::geoip::GeoIpModule"), "{said}");
}
