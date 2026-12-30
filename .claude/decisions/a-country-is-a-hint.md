# A country is a hint, so its file never stops an app

2026-12-30, from issue #198: an app showing where a session was opened wanted the
country of its client's address, from a file its deployment holds.

**`GeoIp::country_of` answers a country or none, and an app with no file, or a bad
one, boots and says so once.** Correctness decided. A country is a guess: a VPN
answers from its own, a file is out of date the day it is published. Nothing an app
does may depend on having one, so a vendor's outage at a deploy, or a volume that did
not mount, must not cost a sign-in. It is the documented default `AGENTS.md` allows,
logged at `warn` with its chain; the crate's `//!` holds the policy.

- **The file is proven to hold a country before it is taken.** An ASN file opens in
  the same format and answers nothing, in silence; a country file answers after a few
  networks.
- **It is read whole, off the runtime's threads, bounded in size and in time.**
  Security decided against `mmap`: a file cut while it is mapped ends the process.
- **The address is the client's or none.** `ClientIp::ip` is the proxy's own address
  where a trusted proxy named nobody, which would answer the proxy's country, the same
  for everybody behind it.
- **`CountryCode` is two capital letters, held to no list.** No ISO 3166 crate is the
  standard, and a list goes stale and refuses `XK`, which is in use and assigned to
  nobody. `ZZ` is what a vendor writes for none, and is none.
- **The provider is `GeoIp`, not `GeoIpService`**: `Service` is domain logic's
  (`architecture.md`, *Providers*), and `Storage` and `Encrypter` are bare too.

Refused:

- **A boot refusal, a health indicator**: an outage that must not stop the boot must
  not take a replica out of rotation.
- **A reload, or a watcher**: a timer, a swap, and a policy for a new file that turns
  out bad, for data a restart renews.
- **An HTTP API**: it sends each client's address to a third party, on the sign-in's
  own time. **A CDN's header**: it says a country only behind that CDN, and is the
  caller's to write anywhere else.
- **Data shipped in the crate**: its licence is the vendor's to give and the
  deployment's to accept, and it is stale at the next release.
- **A default country**: a made-up answer reads as a real one.
- **`registered_country` as a fallback**: it is where the network was registered,
  another fact.
- **A country on a log line or a span**: the access line names the client's address
  already, which says more.
- **A GraphQL scalar, a typed column**: `String::from` writes either.
- **VPN and proxy detection**: the owner's word, the country alone.
