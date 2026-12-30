//! The countries a test's addresses are in, in place of the deployment's file (feature
//! `geoip`).

use std::net::IpAddr;

use nest_rs_geoip::CountryCode;

use crate::TestAppBuilder;

impl TestAppBuilder {
    /// Look addresses up in `countries`, each address beside its country's code, in place of
    /// the file the deployment names; any other address has no country. A request names its
    /// address with `peer_addr`.
    ///
    /// The boot refuses an app that imports no `GeoIpModule`.
    ///
    /// ```
    /// # use nest_rs_core::module;
    /// # use nest_rs_geoip::{GeoIp, GeoIpModule};
    /// # use nest_rs_testing::HeadlessApp;
    /// # #[module(imports = [GeoIpModule])]
    /// # struct SignInModule;
    /// # #[nest_rs_core::main]
    /// # async fn main() -> anyhow::Result<()> {
    /// let app = HeadlessApp::builder()
    ///     .module::<SignInModule>()
    ///     .countries([("203.0.113.9", "FR"), ("2001:db8::7", "CA")])
    ///     .build_headless()
    ///     .await?;
    /// # let geoip = app.container().get::<GeoIp>().expect("provided");
    /// # let address: std::net::IpAddr = "203.0.113.9".parse()?;
    /// # assert_eq!(geoip.country_of(address).map(String::from).as_deref(), Some("FR"));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// On an address or a country's code that is none, naming it.
    #[track_caller]
    pub fn countries<'a>(self, countries: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut listed = Vec::new();
        // A loop, since a panic in a closure is at no line of the caller's.
        for (address, code) in countries {
            let Ok(ip) = address.parse::<IpAddr>() else {
                panic!("`{address}` is no IP address");
            };
            if let Err(refused) = code.parse::<CountryCode>() {
                panic!("`{code}`, the country of {address}, is {refused}");
            }
            listed.push((ip.to_canonical(), code));
        }
        let file = country_file(6, "iso_code", &listed);
        self.override_value(
            nest_rs_geoip::__private::opened(file).expect("the harness writes a country file"),
        )
    }
}

/// One side of a node of the search tree.
#[derive(Clone, Copy)]
enum Side {
    Empty,
    Node(usize),
    Record(usize),
}

/// An MMDB file of `ip_version` addresses, each holding its country's code under `key`
/// (<https://maxmind.github.io/MaxMind-DB/>).
pub fn country_file(ip_version: u16, key: &str, countries: &[(IpAddr, &str)]) -> Vec<u8> {
    let width = if ip_version == 4 { 32 } else { 128 };
    let mut nodes = vec![[Side::Empty; 2]];
    let mut records = Vec::new();
    for (address, code) in countries {
        let bits = match address {
            IpAddr::V4(address) => u32::from(*address).into(),
            IpAddr::V6(address) => u128::from(*address),
        };
        let record = Side::Record(records.len());
        map(&mut records, 1);
        text(&mut records, "country");
        map(&mut records, 1);
        text(&mut records, key);
        text(&mut records, code);
        let mut node = 0;
        for bit in (0..width).rev() {
            let side = usize::from((bits >> bit) & 1 == 1);
            if bit == 0 {
                nodes[node][side] = record;
            } else if let Side::Node(next) = nodes[node][side] {
                node = next;
            } else {
                nodes.push([Side::Empty; 2]);
                let next = nodes.len() - 1;
                nodes[node][side] = Side::Node(next);
                node = next;
            }
        }
    }
    let count = nodes.len();
    let mut file = Vec::new();
    for side in nodes.into_iter().flatten() {
        let at = match side {
            Side::Empty => count,
            Side::Node(node) => node,
            // The 16 bytes between the tree and the records count too.
            Side::Record(at) => count + 16 + at,
        };
        file.extend(small(at).to_be_bytes());
    }
    file.extend([0; 16]);
    file.append(&mut records);
    file.extend(b"\xab\xcd\xefMaxMind.com");
    map(&mut file, 8);
    text(&mut file, "binary_format_major_version");
    number(&mut file, UINT16, &2_u16.to_be_bytes());
    text(&mut file, "binary_format_minor_version");
    number(&mut file, UINT16, &0_u16.to_be_bytes());
    text(&mut file, "build_epoch");
    // 2026-12-01.
    number(&mut file, UINT64, &1_796_083_200_u64.to_be_bytes());
    text(&mut file, "database_type");
    text(&mut file, "nestrs-Country-Test");
    text(&mut file, "description");
    map(&mut file, 0);
    text(&mut file, "ip_version");
    number(&mut file, UINT16, &ip_version.to_be_bytes());
    text(&mut file, "node_count");
    number(&mut file, UINT32, &small(count).to_be_bytes());
    text(&mut file, "record_size");
    number(&mut file, UINT16, &32_u16.to_be_bytes());
    file
}

/// The types of the format this file writes.
const TEXT: u8 = 2;
const UINT16: u8 = 5;
const UINT32: u8 = 6;
const MAP: u8 = 7;
const UINT64: u8 = 9;

/// A type past 7 is written 0, and in full on the byte after.
fn number(file: &mut Vec<u8>, kind: u8, bytes: &[u8]) {
    if kind <= 7 {
        file.push(kind << 5 | size(bytes));
    } else {
        file.extend([size(bytes), kind - 7]);
    }
    file.extend(bytes);
}

fn map(file: &mut Vec<u8>, pairs: u8) {
    file.push(MAP << 5 | pairs);
}

fn text(file: &mut Vec<u8>, text: &str) {
    file.push(TEXT << 5 | size(text.as_bytes()));
    file.extend(text.as_bytes());
}

/// A size past 28 takes bytes of its own, which nothing here needs.
fn size(bytes: &[u8]) -> u8 {
    u8::try_from(bytes.len())
        .ok()
        .filter(|size| *size < 29)
        .expect("a test's texts are short")
}

fn small(count: usize) -> u32 {
    u32::try_from(count).expect("a test's file is small")
}
