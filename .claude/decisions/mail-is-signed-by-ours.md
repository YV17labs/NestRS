# A mail is signed by our own DKIM, one key or two

2026-12-23. A mail no key signs is filed as spam by most large providers, and the
signature must cover what the server is handed, byte for byte. Decided on Security: a
signature that leaves a header open lets anyone add a second one.

**What holds:**

- **The signer reads the message as the server receives it** and adds its headers above it:
  relaxed canonicalization of headers and body, `rsa-sha256`
  from 2048 bits, `ed25519-sha256` beside it, on aws-lc-rs.
- **Every header a reader sees is named once more than it stands** (RFC 6376 §8.15): one
  added on the way breaks the signature. `List-Unsubscribe` is named before a mail writes
  one.
- **Two keys at most, each over the message as it stood before either.** That is what a
  rotation takes, and an Ed25519 key beside an RSA one.
- **The domain covers the configured sender, checked at boot, and each mail's own sender,
  checked as it is sent**: a signature by another domain aligns with nothing (RFC 7489).
- **The signature is the mailer's, whichever server takes the mail**: a fallback changes the
  server, never who answers for the mail.
- **SMTP alone signs.** A vendor's API signs for itself, and so does a provider that rewrites
  headers: the page says to leave the key unset there.

**Refused:**

- **lettre's `dkim` feature** (`upstream/lettre.md`): it brings RustCrypto's `rsa` and
  `ed25519-dalek` beside the provider the framework runs on, supports naming no header more
  than it stands, and holds one signature a mail.
- **Leaving `Date` and `Message-ID` unsigned**, for the providers that rewrite them: every
  other server would relay two headers anyone may change, and those providers sign.
- **Reading the DNS record at boot**: a resolver would be a dependency of the boot, for a
  record an operator may publish an hour later.
- **A list of keys**: the third is a key nobody retired.
- **RSA keys of 1024 bits**: RFC 8301 asks signers for 2048.

Held by the unit suite of `crates/nest-rs-mail/src/signer.rs`, and by
`tests/integration/signer.rs`, whose verifier shares no code with the signer.

## 2026-12-24 — the signed headers are a closed list

A mail now writes headers of its own, so the list is said: the fourteen a reader or its
provider acts on, `In-Reply-To`, `References` and the unsubscribe pair RFC 8058 §4 wants signed
among them, each named once more than it stands. The body's hash covers the files.

**Refused:** signing every header the mail writes. A provider removes the ones it reads, a
tag's for instance, and a signature naming a header that is gone no longer verifies
(RFC 6376 §5.4.1).

## 2026-12-29 — a sender is held to the domain where a server that signs may take the mail

SMTP alone signs, and a mail nobody signs has no domain to align with. The check reads the
mailer's own server and each one its fallback leads to, before any is asked, so what a mail
becomes never depends on which server is up. A test's double counts as a server that signs,
which holds a suite tighter than a production whose transport signs nothing.

**Refused:** the check in the SMTP writer, under which a suite would accept what production
refuses.
