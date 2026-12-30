//! Covers `src/geoip.rs` — what an address is looked up as, and who a request says it is.

use std::net::IpAddr;
use std::sync::Arc;

use nest_rs_core::module;
use nest_rs_geoip::{CountryCode, GeoIp, GeoIpModule};
use nest_rs_http::{ClientIp, HttpConfig, Json, controller, routes};
use nest_rs_testing::__private::country_file;
use nest_rs_testing::{LogCapture, TestApp};

use crate::{code, ip, lines};

const FRANCE: &str = "203.0.113.9";
const KOSOVO: &str = "2001:db8::7";
/// A proxy the deployment lists, which is in a country as well.
const PROXY: &str = "10.0.0.1";

fn over(ip_version: u16, countries: &[(&str, &str)]) -> GeoIp {
    let countries: Vec<_> = countries
        .iter()
        .map(|&(address, country)| (ip(address), country))
        .collect();
    nest_rs_geoip::__private::opened(country_file(ip_version, "iso_code", &countries))
        .expect("a country file")
}

#[test]
fn an_address_has_the_country_the_file_says_and_none_where_it_says_none() {
    let geoip = over(6, &[(FRANCE, "FR"), (KOSOVO, "XK"), ("198.51.100.4", "ZZ")]);
    let logs = LogCapture::install();
    for (address, country) in [
        (FRANCE, Some("FR")),
        ("::ffff:203.0.113.9", Some("FR")),
        (KOSOVO, Some("XK")),
        ("198.51.100.4", None),
        ("203.0.113.10", None),
        ("127.0.0.1", None),
        ("::1", None),
    ] {
        assert_eq!(
            code(geoip.country_of(ip(address))).as_deref(),
            country,
            "{address}"
        );
    }
    assert_eq!(geoip.country_of(None::<IpAddr>), None);
    assert!(lines(&logs).is_empty(), "{:?}", lines(&logs));
}

#[test]
fn a_file_of_ipv4_addresses_has_no_country_for_an_ipv6_one_and_says_nothing() {
    let geoip = over(4, &[(FRANCE, "FR")]);
    let logs = LogCapture::install();
    assert_eq!(code(geoip.country_of(ip(FRANCE))).as_deref(), Some("FR"));
    assert_eq!(
        code(geoip.country_of(ip("::ffff:203.0.113.9"))).as_deref(),
        Some("FR")
    );
    assert_eq!(geoip.country_of(ip(KOSOVO)), None);
    assert!(lines(&logs).is_empty(), "{:?}", lines(&logs));
}

#[test]
fn a_damaged_record_has_no_country_and_is_said_once_without_the_address() {
    let mut file = country_file(6, "iso_code", &[(ip(FRANCE), "FR"), (ip(KOSOVO), "XK")]);
    let at = file
        .windows(2)
        .rposition(|two| two == b"XK")
        .expect("the second code");
    // The type of a value, and the byte saying which: no type the format has.
    file[at - 1] = 0;
    file[at] = 0xff;
    let geoip = nest_rs_geoip::__private::opened(file).expect("it opens all the same");
    let logs = LogCapture::install();
    assert_eq!(code(geoip.country_of(ip(FRANCE))).as_deref(), Some("FR"));
    assert_eq!(geoip.country_of(ip(KOSOVO)), None);
    let [failed] = &lines(&logs)[..] else {
        panic!("one line: {:?}", lines(&logs));
    };
    assert_eq!(
        failed.message,
        "country lookup failed; this address has no country"
    );
    assert_eq!(failed.level, "warn");
    let error = failed.field("error").expect("the cause");
    assert!(error.starts_with("invalid database"), "{error}");
    assert!(!failed.quotes(KOSOVO), "{failed:?}");
}

#[controller(path = "/login")]
struct SignInController {
    #[inject]
    geoip: Arc<GeoIp>,
}

#[routes]
impl SignInController {
    #[post("/")]
    #[public]
    async fn login(&self, client: ClientIp) -> Json<Option<CountryCode>> {
        Json(self.geoip.country_of(client))
    }
}

#[module(imports = [GeoIpModule], providers = [SignInController])]
struct SignInHttpModule;

#[tokio::test]
async fn a_request_is_in_its_clients_country_and_never_in_its_proxys() {
    let logs = LogCapture::install();
    let app = TestApp::builder()
        .module::<SignInHttpModule>()
        .provide(HttpConfig {
            trusted_proxies: vec![PROXY.parse().unwrap()],
            ..HttpConfig::default()
        })
        .countries([(FRANCE, "FR"), (PROXY, "DE")])
        .build()
        .await
        .expect("the app boots");

    let from = |peer: &str| {
        app.http()
            .post("/login")
            .peer_addr(format!("{peer}:4711").parse().unwrap())
    };
    from(FRANCE).send().await.assert_text(r#""FR""#).await;
    from(PROXY)
        .header("x-forwarded-for", FRANCE)
        .send()
        .await
        .assert_text(r#""FR""#)
        .await;
    from(PROXY).send().await.assert_text("null").await;
    app.http()
        .post("/login")
        .send()
        .await
        .assert_text("null")
        .await;

    assert!(lines(&logs).is_empty(), "{:?}", lines(&logs));
}
