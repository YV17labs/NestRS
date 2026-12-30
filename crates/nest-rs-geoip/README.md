# nest-rs-geoip

IP geolocation for NestRS: an injectable `GeoIp` answers the country an address is in, read from an MMDB file the deployment names. The file is read at boot and kept in memory, so a lookup calls nobody and no address leaves the server. No file, or a bad one, never stops the app: every address then has no country, and one line says why. The crate ships no data; DB-IP and MaxMind each publish a country file of their own under their own licence.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features geoip
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path.

[Documentation](https://nestrs.dev/7.x/geoip/) · [GitHub](https://github.com/YV17labs/NestRS)
