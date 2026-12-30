//! `TestAppBuilder::countries`: the countries a test names, in place of the deployment's
//! file.

use nest_rs_core::{UnclaimedOverrideError, module};
use nest_rs_geoip::{GeoIp, GeoIpModule};
use nest_rs_testing::HeadlessApp;

#[module(imports = [GeoIpModule])]
struct WithCountriesModule;

#[module]
struct WithoutModule;

#[tokio::test]
async fn an_app_looks_addresses_up_in_the_countries_a_test_names() {
    let app = HeadlessApp::builder()
        .module::<WithCountriesModule>()
        .countries([
            ("203.0.113.9", "FR"),
            ("::ffff:198.51.100.4", "CA"),
            ("2001:db8::7", "XK"),
        ])
        .build_headless()
        .await
        .expect("the app boots");
    let geoip = app.container().get::<GeoIp>().expect("provided");
    let country = |address: &str| {
        let address: std::net::IpAddr = address.parse().expect("an address");
        geoip.country_of(address).map(String::from)
    };
    assert_eq!(country("203.0.113.9").as_deref(), Some("FR"));
    assert_eq!(country("198.51.100.4").as_deref(), Some("CA"));
    assert_eq!(country("2001:db8::7").as_deref(), Some("XK"));
    assert_eq!(country("203.0.113.10"), None);
}

#[tokio::test]
async fn an_app_that_looks_nothing_up_refuses_the_countries_it_was_given() {
    let Err(refused) = HeadlessApp::builder()
        .module::<WithoutModule>()
        .countries([("203.0.113.9", "FR")])
        .build_headless()
        .await
    else {
        panic!("nothing in the app provides GeoIp");
    };
    assert!(refused.is::<UnclaimedOverrideError>(), "{refused:#}");
}

#[test]
#[should_panic(expected = "`203.0.113` is no IP address")]
fn an_address_that_is_none_is_named() {
    HeadlessApp::builder().countries([("203.0.113", "FR")]);
}

#[test]
#[should_panic(expected = "`fr`, the country of 203.0.113.9, is not a country's code")]
fn a_country_that_is_none_is_named() {
    HeadlessApp::builder().countries([("203.0.113.9", "fr")]);
}
