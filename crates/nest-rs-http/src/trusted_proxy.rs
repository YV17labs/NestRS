//! [`TrustedProxy`]: one entry of the proxies a deployment believes, an address
//! or a CIDR range, parsed once at boot and compared per request.

use std::borrow::Cow;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use nest_rs_config::FromSetting;

use crate::error::TrustedProxyError;

/// One entry of [`HttpConfig::trusted_proxies`](crate::HttpConfig::trusted_proxies):
/// a proxy's address, or the CIDR range an ingress's addresses move within.
///
/// An IPv4-mapped address is the IPv4 address it carries, so `10.0.0.1` names
/// the proxy a dual-stack listener reports as `::ffff:10.0.0.1`. No value of
/// this type holds a range of every address: `/0` is refused, since it would
/// believe every caller's forwarding headers.
///
/// In code a literal is [`trusted_proxy!`](macro@crate::trusted_proxy), checked as the
/// program compiles, so a typo fails the build rather than the boot; a value read
/// at run time is `.parse()?`.
///
/// ```
/// use std::net::IpAddr;
/// use nest_rs_http::{HttpConfig, TrustedProxy};
///
/// let range: TrustedProxy = "10.0.0.0/8".parse()?;
/// let mapped: TrustedProxy = "::ffff:10.0.0.0/104".parse()?;
/// assert_eq!(range, mapped);
///
/// let proxy = TrustedProxy::from(IpAddr::from([10, 0, 0, 1]));
/// assert_eq!(proxy, "10.0.0.1/32".parse()?);
///
/// assert!("0.0.0.0/0".parse::<TrustedProxy>().is_err());
///
/// let pinned = HttpConfig {
///     trusted_proxies: vec![
///         nest_rs_http::trusted_proxy!("10.0.0.1"),
///         nest_rs_http::trusted_proxy!("10.42.0.0/16"),
///     ],
///     ..HttpConfig::default()
/// };
/// # assert_eq!(pinned.trusted_proxies[0], proxy);
/// # Ok::<(), nest_rs_http::TrustedProxyError>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TrustedProxy {
    network: IpAddr,
    /// From 1, so the bits it leaves out of a comparison are a valid shift.
    prefix: u8,
}

impl TrustedProxy {
    /// `address` and its `prefix` length, a mapped range being the IPv4 range
    /// it carries; or the way they are no range this type holds.
    const fn range(address: IpAddr, prefix: u8) -> Result<Self, TrustedProxyError> {
        let (network, prefix) = match address {
            IpAddr::V6(v6) if prefix >= MAPPED_PREFIX => match v6.to_ipv4_mapped() {
                Some(v4) => (IpAddr::V4(v4), prefix - MAPPED_PREFIX),
                None => (address, prefix),
            },
            _ => (address, prefix),
        };
        if prefix > full_length(network) {
            return Err(TrustedProxyError::PrefixLength);
        }
        if prefix == 0 {
            return Err(TrustedProxyError::EveryAddress);
        }
        let past_the_prefix = match network {
            IpAddr::V4(v4) => {
                matches!(v4.to_bits().checked_shl(prefix as u32), Some(rest) if rest != 0)
            }
            IpAddr::V6(v6) => {
                matches!(v6.to_bits().checked_shl(prefix as u32), Some(rest) if rest != 0)
            }
        };
        if past_the_prefix {
            return Err(TrustedProxyError::BitsPastPrefix);
        }
        Ok(Self { network, prefix })
    }

    /// The proxy at `address` alone.
    const fn address(address: IpAddr) -> Self {
        let network = address.to_canonical();
        Self {
            network,
            prefix: full_length(network),
        }
    }

    /// The first and the last address this entry holds, as its family's bits.
    fn span(self) -> (u128, u128) {
        let first = match self.network {
            IpAddr::V4(v4) => u128::from(v4.to_bits()),
            IpAddr::V6(v6) => v6.to_bits(),
        };
        // From 1, the prefix leaves at most 127 bits: a valid shift.
        let host_bits = u32::from(full_length(self.network) - self.prefix);
        (first, first | ((1_u128 << host_bits) - 1))
    }

    /// Whether `ip`, in canonical form, is this proxy or lies in this range.
    /// An address of the other family never does.
    fn contains(self, ip: IpAddr) -> bool {
        let prefix = u32::from(self.prefix);
        match (self.network, ip) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => {
                (network.to_bits() ^ ip.to_bits()) >> (u32::BITS - prefix) == 0
            }
            (IpAddr::V6(network), IpAddr::V6(ip)) => {
                (network.to_bits() ^ ip.to_bits()) >> (u128::BITS - prefix) == 0
            }
            _ => false,
        }
    }
}

/// What [`trusted_proxy!`](macro@crate::trusted_proxy) expands to: the entry its
/// literal parsed to, `None` for one that is neither form, checked as the
/// constant it initializes is evaluated, so a refusal fails the build.
#[expect(
    clippy::panic,
    reason = "evaluated only as a constant, where a panic is the compile error"
)]
pub const fn literal(parsed: Option<(IpAddr, Option<u8>)>) -> TrustedProxy {
    let refused = match parsed {
        Some((address, None)) => return TrustedProxy::address(address),
        Some((address, Some(prefix))) => match TrustedProxy::range(address, prefix) {
            Ok(range) => return range,
            Err(refused) => refused,
        },
        None => TrustedProxyError::Grammar,
    };
    panic!("{}", refused.literal_refusal())
}

/// `::ffff:0:0/96`, the prefix every IPv4-mapped address shares (RFC 4291
/// §2.5.5.2).
const MAPPED_PREFIX: u8 = 96;

/// How many bits an address of `network`'s family holds.
const fn full_length(network: IpAddr) -> u8 {
    match network {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

/// What no caller connects from, held by every list: IPv4's multicast and reserved
/// ranges, `224.0.0.0/4` and `240.0.0.0/4` (RFC 1112 §4), IPv6's multicast
/// `ff00::/8` (RFC 4291 §2.7), and the mapped `::ffff:0:0/96`, which a peer reads
/// as the IPv4 address it carries.
const NO_CALLER: [TrustedProxy; 4] = [
    TrustedProxy {
        network: IpAddr::V4(Ipv4Addr::new(224, 0, 0, 0)),
        prefix: 4,
    },
    TrustedProxy {
        network: IpAddr::V4(Ipv4Addr::new(240, 0, 0, 0)),
        prefix: 4,
    },
    TrustedProxy {
        network: IpAddr::V6(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0)),
        prefix: 8,
    },
    TrustedProxy {
        network: IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0, 0)),
        prefix: MAPPED_PREFIX,
    },
];

/// The family every address a caller connects from of which `proxies` hold
/// between them, a `/0` in all but name (`0.0.0.0/1` and `128.0.0.0/1`, or
/// `0.0.0.0/1,128.0.0.0/2,192.0.0.0/3`, which leaves out only [`NO_CALLER`]'s),
/// which the boot refuses as it does a `/0`: under it every caller could forge
/// the address it is attributed to.
pub(crate) fn whole_family(proxies: &[TrustedProxy]) -> Option<&'static str> {
    [
        ("IPv4", false, u128::from(u32::MAX)),
        ("IPv6", true, u128::MAX),
    ]
    .into_iter()
    .find_map(|(family, v6, last)| {
        let mut spans: Vec<_> = proxies
            .iter()
            .chain(&NO_CALLER)
            .filter(|proxy| proxy.network.is_ipv6() == v6)
            .map(|proxy| proxy.span())
            .collect();
        spans.sort_unstable();
        // The first address no span before this one holds.
        let mut unheld = 0;
        for (first, end) in spans {
            if first > unheld {
                return None;
            }
            if end >= last {
                return Some(family);
            }
            unheld = unheld.max(end + 1);
        }
        None
    })
}

/// Whether `proxies` name `ip`, the one comparison every reader of the list
/// makes: a mapped address reads as the IPv4 address it carries.
pub(crate) fn lists(proxies: &[TrustedProxy], ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    proxies.iter().any(|proxy| proxy.contains(ip))
}

impl From<IpAddr> for TrustedProxy {
    /// The proxy at `address` alone.
    fn from(address: IpAddr) -> Self {
        Self::address(address)
    }
}

impl FromStr for TrustedProxy {
    type Err = TrustedProxyError;

    /// An IP address, or one and its prefix length (`10.0.0.0/8`, `fd00::/8`).
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let address = |text: &str| {
            text.parse::<IpAddr>()
                .ok()
                .ok_or(TrustedProxyError::Grammar)
        };
        let Some((network, prefix)) = text.split_once('/') else {
            return address(text).map(Self::from);
        };
        // `u8`'s parser takes a leading `+`, which no CIDR notation writes.
        let prefix = Some(prefix)
            .filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse::<u8>().ok())
            .ok_or(TrustedProxyError::Grammar)?;
        Self::range(address(network)?, prefix)
    }
}

impl FromSetting for TrustedProxy {
    fn from_setting(text: &str) -> Result<Self, Cow<'static, str>> {
        text.parse()
            .map_err(|refused: TrustedProxyError| refused.predicate().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().expect("a test literal is an address")
    }

    fn proxy(s: &str) -> TrustedProxy {
        s.parse().expect("a test literal is an entry")
    }

    #[test]
    fn a_range_holds_every_address_under_its_prefix_and_no_other() {
        for (entry, inside, outside) in [
            ("10.0.0.0/8", "10.255.255.255", "11.0.0.0"),
            ("10.0.0.0/8", "10.0.0.0", "9.255.255.255"),
            ("192.168.1.128/25", "192.168.1.128", "192.168.1.127"),
            ("128.0.0.0/1", "255.255.255.255", "127.255.255.255"),
            ("10.0.0.1/32", "10.0.0.1", "10.0.0.2"),
            ("10.0.0.1", "10.0.0.1", "10.0.0.0"),
            ("fd00::/8", "fdff:ffff::1", "fe00::"),
            ("2001:db8::/33", "2001:db8:7fff::", "2001:db8:8000::"),
            ("8000::/1", "ffff::", "7fff::"),
            ("2001:db8::1/128", "2001:db8::1", "2001:db8::2"),
            ("2001:db8::1", "2001:db8::1", "2001:db8::"),
        ] {
            let listed = [proxy(entry)];
            assert!(lists(&listed, ip(inside)), "{entry} holds {inside}");
            assert!(!lists(&listed, ip(outside)), "{entry} holds no {outside}");
        }
    }

    /// A family's range never answers for the other family, whichever range
    /// its bits would fall in.
    #[test]
    fn a_range_holds_no_address_of_the_other_family() {
        assert!(!lists(&[proxy("::/1")], ip("10.0.0.1")));
        assert!(!lists(&[proxy("::/1")], ip("::ffff:10.0.0.1")));
        assert!(!lists(&[proxy("10.0.0.0/8")], ip("a00::1")));
    }

    /// A mapped peer, a mapped entry and a mapped range are the IPv4 they carry.
    #[test]
    fn a_mapped_address_or_range_is_the_ipv4_it_carries() {
        for entry in ["10.0.0.1", "::ffff:10.0.0.1", "::ffff:10.0.0.1/128"] {
            assert_eq!(proxy(entry), proxy("10.0.0.1/32"), "{entry}");
            assert!(lists(&[proxy(entry)], ip("10.0.0.1")), "{entry}");
            assert!(lists(&[proxy(entry)], ip("::ffff:10.0.0.1")), "{entry}");
        }
        assert_eq!(proxy("::ffff:10.0.0.0/104"), proxy("10.0.0.0/8"));
        assert!(lists(&[proxy("10.0.0.0/8")], ip("::ffff:10.1.2.3")));
        assert_eq!(
            TrustedProxy::from(ip("::ffff:10.0.0.1")),
            TrustedProxy::from(ip("10.0.0.1"))
        );
        assert_eq!(TrustedProxy::from(ip("10.0.0.1")), proxy("10.0.0.1"));
        assert_eq!(TrustedProxy::from(ip("::1")), proxy("::1/128"));
    }

    #[test]
    fn a_value_that_names_no_proxy_is_refused_by_kind() {
        for (entry, kind) in [
            ("", TrustedProxyError::Grammar),
            ("proxy.example", TrustedProxyError::Grammar),
            ("10.0.0.oops", TrustedProxyError::Grammar),
            ("10.0.0.0/", TrustedProxyError::Grammar),
            ("/8", TrustedProxyError::Grammar),
            ("10.0.0.0/+8", TrustedProxyError::Grammar),
            ("10.0.0.0/-8", TrustedProxyError::Grammar),
            ("10.0.0.0/8/8", TrustedProxyError::Grammar),
            ("10.0.0.0/255.0.0.0", TrustedProxyError::Grammar),
            ("10.0.0.0/256", TrustedProxyError::Grammar),
            ("10.0.0.0 /8", TrustedProxyError::Grammar),
            ("[::1]", TrustedProxyError::Grammar),
            ("10.0.0.0/33", TrustedProxyError::PrefixLength),
            ("fd00::/129", TrustedProxyError::PrefixLength),
            ("::ffff:10.0.0.0/129", TrustedProxyError::PrefixLength),
            ("0.0.0.0/0", TrustedProxyError::EveryAddress),
            ("10.0.0.0/0", TrustedProxyError::EveryAddress),
            ("::/0", TrustedProxyError::EveryAddress),
            ("::ffff:0:0/96", TrustedProxyError::EveryAddress),
            ("::ffff:10.0.0.1/0", TrustedProxyError::EveryAddress),
            ("10.0.0.1/8", TrustedProxyError::BitsPastPrefix),
            ("fd00::1/8", TrustedProxyError::BitsPastPrefix),
            ("::ffff:10.0.0.1/104", TrustedProxyError::BitsPastPrefix),
            ("::ffff:0:0/95", TrustedProxyError::BitsPastPrefix),
        ] {
            assert_eq!(entry.parse::<TrustedProxy>(), Err(kind), "{entry:?}");
        }
    }

    #[test]
    fn ranges_holding_every_address_of_a_family_between_them_are_found() {
        let list = |entries: &[&str]| entries.iter().map(|entry| proxy(entry)).collect::<Vec<_>>();
        for (entries, family) in [
            (&["0.0.0.0/1", "128.0.0.0/1"][..], Some("IPv4")),
            (&["128.0.0.0/1", "0.0.0.0/2", "64.0.0.0/2"], Some("IPv4")),
            (&["0.0.0.0/1", "0.0.0.0/2", "128.0.0.0/1"], Some("IPv4")),
            (&["::/1", "8000::/1"], Some("IPv6")),
            (&["::ffff:0.0.0.0/97", "::ffff:128.0.0.0/97"], Some("IPv4")),
            (&["0.0.0.0/1", "128.0.0.0/2", "192.0.0.0/3"], Some("IPv4")),
            (
                &["0.0.0.0/1", "128.0.0.0/2", "192.0.0.0/3", "240.0.0.0/4"],
                Some("IPv4"),
            ),
            (
                &["255.255.255.255", "0.0.0.0/1", "128.0.0.0/2", "192.0.0.0/3"],
                Some("IPv4"),
            ),
            (
                &[
                    "::/1", "8000::/2", "c000::/3", "e000::/4", "f000::/5", "f800::/6", "fc00::/7",
                    "fe00::/8",
                ],
                Some("IPv6"),
            ),
            (&["0.0.0.0/1", "128.0.0.0/2"], None),
            (&["0.0.0.0/1", "192.0.0.0/2"], None),
            (&["0.0.0.0/1", "128.0.0.0/2", "192.0.0.0/4"], None),
            (&["0.0.0.0/1", "::/1", "8000::/2"], None),
            (
                &["::/1", "8000::/2", "c000::/3", "e000::/4", "f000::/5"],
                None,
            ),
            (&["224.0.0.0/4"], None),
            (&[], None),
        ] {
            assert_eq!(whole_family(&list(entries)), family, "{entries:?}");
        }
    }

    #[test]
    fn a_literal_is_the_entry_its_text_parses_to() {
        assert_eq!(
            literal(Some((ip("10.42.0.0"), Some(16)))),
            proxy("10.42.0.0/16")
        );
        assert_eq!(
            literal(Some((ip("::ffff:10.0.0.1"), None))),
            proxy("10.0.0.1")
        );
        const CHECKED: TrustedProxy = literal(Some((
            IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 0)),
            Some(8),
        )));
        assert_eq!(CHECKED, proxy("10.0.0.0/8"));
    }

    /// The error alone, what an app's own `?` prints, says what it refused and
    /// quotes nothing it was handed.
    #[test]
    fn a_refusal_read_on_its_own_says_what_it_refused() {
        for entry in ["hunter2_secret", "10.0.0.1/8", "0.0.0.0/0", "10.0.0.0/33"] {
            let said = entry.parse::<TrustedProxy>().expect_err(entry).to_string();
            assert!(said.starts_with("this trusted proxy entry is "), "{said}");
            assert!(!said.contains(entry), "{said}");
        }
    }

    /// What a boot's refusal ends with reads after `entry N of the list`, and
    /// quotes nothing it was handed.
    #[test]
    fn a_refusal_says_what_was_expected_and_quotes_no_value() {
        for entry in ["hunter2_secret", "10.0.0.1/8", "0.0.0.0/0", "10.0.0.0/33"] {
            let said = TrustedProxy::from_setting(entry).expect_err(entry);
            assert!(said.starts_with("is "), "{said}");
            assert!(!said.contains("hunter2_secret"), "{said}");
            assert!(!said.contains("10.0.0.1"), "{said}");
            assert!(!said.contains("10.0.0.0/33"), "{said}");
        }
        assert_eq!(
            TrustedProxy::from_setting("10.0.0.0/8"),
            Ok(proxy("10.0.0.0/8"))
        );
    }
}
