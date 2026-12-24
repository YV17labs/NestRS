//! [`MailSigner`] — a mail signed with DKIM: RFC 6376, and RFC 8463 for Ed25519.

use std::time::{SystemTime, UNIX_EPOCH};

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{Ed25519KeyPair, RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use nest_rs_config::{ConfigError, ConfigService};
use nest_rs_core::Secret;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;
use tokio_rustls::rustls::pki_types::pem::PemObject as _;
use url::Host;

use crate::config::held;
use crate::instance::MailInstance;
use crate::mailbox::{host, is_label};
use crate::{MailDkim, MailError, Mailbox, TARGET};

/// The headers a signature covers, each signed once more than it stands, so that one
/// added on the way breaks the signature instead of being read in the place of the signed
/// one. Any other is left out: a provider takes the ones it reads off the mail, and a
/// server adds some (RFC 6376, 5.4.1).
const SEALED: [&str; 14] = [
    "from",
    "to",
    "cc",
    "subject",
    "date",
    "reply-to",
    "message-id",
    "in-reply-to",
    "references",
    "mime-version",
    "content-type",
    "content-transfer-encoding",
    "list-unsubscribe",
    "list-unsubscribe-post",
];

/// How many characters of a signature stand on a line.
const LINE: usize = 64;

/// What signs a mailer's mails: the domain it answers for, and one key or two.
pub(crate) struct MailSigner {
    domain: String,
    keys: Vec<Published>,
}

/// A key and the name its public half is published under.
struct Published {
    selector: String,
    key: SigningKey,
}

enum SigningKey {
    Rsa(RsaKeyPair),
    Ed25519(Ed25519KeyPair),
}

impl MailSigner {
    /// The signer `dkim` describes for the mails of `sender`, none where it holds no
    /// key. A refusal names the variable of `env` to change and quotes no value.
    pub(crate) fn of(
        dkim: &MailDkim,
        sender: &Mailbox,
        env: &ConfigService,
    ) -> nest_rs_config::Result<Option<Self>> {
        let first = published(
            env,
            (MailDkim::SELECTOR, &dkim.selector),
            (MailDkim::KEY, &dkim.key),
        )?;
        let second = published(
            env,
            (MailDkim::SECOND_SELECTOR, &dkim.second_selector),
            (MailDkim::SECOND_KEY, &dkim.second_key),
        )?;
        let refuse = |key: &str, why: &str| Err(ConfigError::parse(env.var_name(key), why));
        match (first, second) {
            (None, Some(_)) => Err(ConfigError::unset(
                env.namespace(),
                MailDkim::SELECTOR,
                format!(
                    "{} is set, and a second key signs beside a first",
                    env.var_name(MailDkim::SECOND_SELECTOR)
                ),
            )),
            (None, None) if !dkim.domain.trim().is_empty() => refuse(
                MailDkim::DOMAIN,
                "names a domain nothing is signed for: set a selector and its key, or unset it",
            ),
            (None, None) => Ok(None),
            (Some(first), Some(second))
                if second.selector.eq_ignore_ascii_case(&first.selector) =>
            {
                refuse(
                    MailDkim::SECOND_SELECTOR,
                    "names the first key's selector: each key is published under its own",
                )
            }
            (Some(first), second) => Ok(Some(Self {
                domain: signing_domain(env, &dkim.domain, sender)?,
                keys: std::iter::once(first).chain(second).collect(),
            })),
        }
    }

    /// Whether a mail from `sender` may be signed: a reader believes a signature by
    /// the sender's domain or a parent of it alone.
    pub(crate) fn covers(&self, sender: &Mailbox) -> bool {
        covers(&self.domain, sender)
    }

    /// Say each key `instance`'s mails are signed with.
    pub(crate) fn announce(&self, instance: &MailInstance) {
        for Published { selector, key } in &self.keys {
            tracing::info!(
                target: TARGET,
                instance = instance.name(),
                domain = self.domain,
                selector,
                algorithm = key.algorithm(),
                "mails sent by SMTP are signed",
            );
        }
    }

    /// `written`, an RFC 5322 message ended by CRLF, under one signature a key, each
    /// made at `at` over the message as it stood before either.
    pub(crate) fn signed(&self, written: &[u8], at: SystemTime) -> Result<Vec<u8>, MailError> {
        let (head, body) = split(written);
        let headers = headers(head);
        let names: Vec<&str> = headers
            .iter()
            .map(|header| header.name.as_str())
            .filter(|name| SEALED.contains(name))
            .chain(SEALED)
            .collect();
        let listed: Vec<_> = names.chunks(3).map(|names| names.join(":")).collect();
        let listed = listed.join(":\r\n\t");
        let body = BASE64.encode(digest(&SHA256, &relaxed_body(body)));
        let at = at
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let mut signed = Vec::with_capacity(written.len() + 1024 * self.keys.len());
        for Published { selector, key } in &self.keys {
            let mut field = format!(
                " v=1; a={}; c=relaxed/relaxed;\r\n\td={};\r\n\ts={selector};\r\n\tt={at};\r\n\t\
                 h={listed};\r\n\tbh={body};\r\n\tb=",
                key.algorithm(),
                self.domain,
            );
            let signature = BASE64.encode(key.sign(&hashed(&headers, &names, &field))?);
            for line in signature.as_bytes().chunks(LINE) {
                field.push_str(&String::from_utf8_lossy(line));
                field.push_str("\r\n\t");
            }
            signed.extend_from_slice(format!("DKIM-Signature:{}\r\n", field.trim_end()).as_bytes());
        }
        signed.extend_from_slice(written);
        Ok(signed)
    }
}

impl SigningKey {
    /// The key `pem` holds, none where no mail can be signed with it.
    fn read(pem: &Secret<String>) -> Option<Self> {
        match PrivateKeyDer::from_pem_slice(pem.expose_secret().as_bytes()).ok()? {
            PrivateKeyDer::Pkcs8(der) => {
                let der = der.secret_pkcs8_der();
                Ed25519KeyPair::from_pkcs8(der)
                    .map(Self::Ed25519)
                    // Refuses fewer than 2048 bits, as PKCS#1 does.
                    .or_else(|_| RsaKeyPair::from_pkcs8(der).map(Self::Rsa))
                    .ok()
            }
            PrivateKeyDer::Pkcs1(der) => RsaKeyPair::from_der(der.secret_pkcs1_der())
                .map(Self::Rsa)
                .ok(),
            _ => None,
        }
    }

    const fn algorithm(&self) -> &'static str {
        match self {
            Self::Rsa(_) => "rsa-sha256",
            Self::Ed25519(_) => "ed25519-sha256",
        }
    }

    fn sign(&self, hashed: &[u8]) -> Result<Vec<u8>, MailError> {
        let signature = match self {
            Self::Rsa(key) => {
                let mut signature = vec![0; key.public_modulus_len()];
                key.sign(
                    &RSA_PKCS1_SHA256,
                    &SystemRandom::new(),
                    hashed,
                    &mut signature,
                )
                .map(|()| signature)
            }
            // RFC 8463 section 3: the digest is what is signed.
            Self::Ed25519(key) => key
                .try_sign(digest(&SHA256, hashed).as_ref())
                .map(|signature| signature.as_ref().to_vec()),
        };
        signature.map_err(|_unspecified| {
            MailError::unavailable("the mail could not be signed with its DKIM key")
        })
    }
}

/// The key set under the two settings, none where neither is, and half a pair or a
/// value that is none refused.
fn published(
    env: &ConfigService,
    (selector_key, selector): (&str, &str),
    (key_key, key): (&str, &Secret<String>),
) -> nest_rs_config::Result<Option<Published>> {
    const PAIR: &str = "a signature takes a selector and its key: set both, or neither";
    match (!selector.trim().is_empty(), held(key)) {
        (false, false) => return Ok(None),
        (true, false) => return Err(ConfigError::unset(env.namespace(), key_key, PAIR)),
        (false, true) => return Err(ConfigError::unset(env.namespace(), selector_key, PAIR)),
        (true, true) => {}
    }
    if !selector.split('.').all(is_label) {
        return Err(ConfigError::parse(
            env.var_name(selector_key),
            "is no selector: write labels of letters, digits and `-`, separated by dots",
        ));
    }
    let Some(key) = SigningKey::read(key) else {
        return Err(ConfigError::parse(
            env.var_name(key_key),
            "holds no key a mail can be signed with: an RSA key of 2048 bits at least, or an \
             Ed25519 one, in PEM",
        ));
    };
    Ok(Some(Published {
        selector: selector.to_owned(),
        key,
    }))
}

/// The domain the keys are published under: `configured`, else `sender`'s own.
fn signing_domain(
    env: &ConfigService,
    configured: &str,
    sender: &Mailbox,
) -> nest_rs_config::Result<String> {
    if configured.trim().is_empty() {
        return Ok(sender.domain().to_owned());
    }
    let refuse = |why| Err(ConfigError::parse(env.var_name(MailDkim::DOMAIN), why));
    match host(configured) {
        Some(Host::Domain(domain)) if covers(&domain, sender) => Ok(domain),
        Some(Host::Domain(_)) => refuse(
            "does not cover the configured sender's domain: name that domain, or a parent of it",
        ),
        _ => refuse("is no domain: write the DNS name the key is published under"),
    }
}

/// Whether `domain` is `sender`'s or a parent of it, on a label's boundary.
fn covers(domain: &str, sender: &Mailbox) -> bool {
    sender
        .domain()
        .strip_suffix(domain)
        .is_some_and(|below| below.is_empty() || below.ends_with('.'))
}

/// A header as the message holds it, its value folded as written.
struct Header<'a> {
    /// In lower case.
    name: String,
    value: &'a [u8],
}

/// The headers of `written`, each ended by CRLF, and its body.
fn split(written: &[u8]) -> (&[u8], &[u8]) {
    match written.windows(4).position(|end| end == b"\r\n\r\n") {
        Some(blank) => (&written[..blank + 2], &written[blank + 4..]),
        None => (written, &[]),
    }
}

/// Each header of `head`, top first.
fn headers(head: &[u8]) -> Vec<Header<'_>> {
    let mut headers = Vec::new();
    let mut from = 0;
    for end in 0..head.len() {
        // A line opening with a space or a tab goes on with the header before it.
        let ended = head[end] == b'\n' && !matches!(head.get(end + 1), Some(b' ' | b'\t'));
        if !ended {
            continue;
        }
        let field = &head[from..end];
        from = end + 1;
        if let Some(colon) = field.iter().position(|&byte| byte == b':') {
            let name = String::from_utf8_lossy(&field[..colon]);
            headers.push(Header {
                name: name.trim().to_ascii_lowercase(),
                value: &field[colon + 1..],
            });
        }
    }
    headers
}

/// What a signature is computed over: each header `names` lists, its instances from
/// the bottom up and one that does not stand adding nothing, then the signature's own
/// `field`, its `b=` empty.
fn hashed(headers: &[Header<'_>], names: &[&str], field: &str) -> Vec<u8> {
    let mut hashed = Vec::new();
    for (at, name) in names.iter().enumerate() {
        let before = names[..at].iter().filter(|it| *it == name).count();
        let mut standing = headers.iter().rev().filter(|it| it.name == *name);
        if let Some(header) = standing.nth(before) {
            relaxed_header(name, header.value, &mut hashed);
            hashed.extend_from_slice(b"\r\n");
        }
    }
    relaxed_header("dkim-signature", field.as_bytes(), &mut hashed);
    hashed
}

/// RFC 6376 section 3.4.2, but for the final CRLF.
fn relaxed_header(name: &str, value: &[u8], relaxed: &mut Vec<u8>) {
    relaxed.extend_from_slice(name.as_bytes());
    relaxed.push(b':');
    let unfolded = value.trim_ascii_start().iter().copied();
    collapsed(
        unfolded.filter(|byte| !matches!(byte, b'\r' | b'\n')),
        relaxed,
    );
}

/// RFC 6376 section 3.4.4.
fn relaxed_body(mut body: &[u8]) -> Vec<u8> {
    let mut relaxed = Vec::with_capacity(body.len() + 2);
    // Where the last line that is not empty ends.
    let mut end = 0;
    while !body.is_empty() {
        let break_at = body.windows(2).position(|at| at == b"\r\n");
        let (line, next) = body.split_at(break_at.unwrap_or(body.len()));
        body = next.strip_prefix(b"\r\n").unwrap_or(next);
        let begun = relaxed.len();
        collapsed(line.iter().copied(), &mut relaxed);
        let is_empty = relaxed.len() == begun;
        relaxed.extend_from_slice(b"\r\n");
        if !is_empty {
            end = relaxed.len();
        }
    }
    relaxed.truncate(end);
    relaxed
}

/// `text` with each run of spaces and tabs made one space, and none at its end.
fn collapsed(text: impl Iterator<Item = u8>, relaxed: &mut Vec<u8>) {
    let mut gap = false;
    for byte in text {
        if matches!(byte, b' ' | b'\t') {
            gap = true;
            continue;
        }
        if gap {
            relaxed.push(b' ');
            gap = false;
        }
        relaxed.push(byte);
    }
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::encoding::AsDer as _;
    use aws_lc_rs::rsa::KeySize;
    use nest_rs_config::var_name;

    use super::*;

    fn env() -> ConfigService {
        ConfigService::for_namespace("mail")
    }

    fn sender() -> Mailbox {
        "Acme <no-reply@mail.acme.test>"
            .parse()
            .expect("an address")
    }

    fn pem(label: &str, der: &[u8]) -> String {
        let text = BASE64.encode(der);
        format!("-----BEGIN {label}-----\n{text}\n-----END {label}-----\n")
    }

    /// An Ed25519 key in PKCS#8's first version, the seed alone.
    fn ed25519_v1(seed: &[u8]) -> String {
        const HEAD: &[u8] = b"\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20";
        pem("PRIVATE KEY", &[HEAD, seed].concat())
    }

    fn ed25519() -> String {
        ed25519_v1(&[7; 32])
    }

    /// An RSA key as PKCS#8 and as the PKCS#1 key it wraps.
    fn rsa() -> [String; 2] {
        let key = RsaKeyPair::generate(KeySize::Rsa2048).expect("a key");
        let der = key.as_der().expect("written");
        let der = der.as_ref();
        [
            pem("PRIVATE KEY", der),
            // The version and the algorithm stand before it, 26 bytes at this size.
            pem("RSA PRIVATE KEY", &der[26..]),
        ]
    }

    fn one(selector: &str, key: &str) -> MailDkim {
        MailDkim {
            selector: selector.to_owned(),
            key: Secret::new(key.to_owned()),
            ..MailDkim::default()
        }
    }

    #[track_caller]
    fn refusal(dkim: &MailDkim) -> String {
        let Err(refused) = MailSigner::of(dkim, &sender(), &env()) else {
            panic!("refused");
        };
        refused.to_string()
    }

    #[test]
    fn what_signs_nothing_is_refused_naming_its_variable() {
        let key = ed25519();
        let first = one("s2026", &key);
        let of = |change: &dyn Fn(&mut MailDkim)| {
            let mut dkim = first.clone();
            change(&mut dkim);
            dkim
        };
        let second = |selector: &str, second_key: &str| {
            of(&|it| {
                it.second_selector = selector.to_owned();
                it.second_key = Secret::new(second_key.to_owned());
            })
        };
        let alone = MailDkim {
            selector: String::new(),
            key: Secret::default(),
            ..second("s2027", &key)
        };
        let nothing = MailDkim {
            domain: "acme.test".into(),
            ..MailDkim::default()
        };
        let pair = "a selector and its key";
        for (dkim, named, why) in [
            (one("s2026", ""), "DKIM_KEY", pair),
            (one("", &key), "DKIM_SELECTOR", pair),
            (second("s2027", ""), "DKIM_SECOND_KEY", pair),
            (second("", &key), "DKIM_SECOND_SELECTOR", pair),
            (alone, "DKIM_SELECTOR", "a second key signs beside a first"),
            (nothing, "DKIM_DOMAIN", "nothing is signed for"),
            (
                second("S2026", &key),
                "DKIM_SECOND_SELECTOR",
                "the first key's selector",
            ),
        ] {
            let said = refusal(&dkim);
            assert!(said.contains(&var_name("mail", named)), "{said}");
            assert!(said.contains(why), "{said}");
        }
        for (domain, why) in [
            ("192.0.2.7", "is no domain"),
            ("a b", "is no domain"),
            ("elsewhere.test", "does not cover"),
            ("cme.test", "does not cover"),
            ("a.mail.acme.test", "does not cover"),
        ] {
            let said = refusal(&of(&|it| it.domain = domain.to_owned()));
            assert!(said.contains(&var_name("mail", "DKIM_DOMAIN")), "{said}");
            assert!(said.contains(why), "{said}");
        }
        for selector in ["a_b", "a;b", "a..b", "\u{e9}", &"a".repeat(64)] {
            let said = refusal(&one(selector, &key));
            assert!(said.contains("is no selector"), "{selector}: {said}");
        }
    }

    #[test]
    fn a_selector_and_a_domain_are_read_as_dns_reads_them() {
        for (selector, domain, signed_for) in [
            ("s2026", "", "mail.acme.test"),
            ("2026-01.acme", "ACME.test", "acme.test"),
            (&"a".repeat(63), "mail.acme.test", "mail.acme.test"),
        ] {
            let dkim = MailDkim {
                domain: domain.to_owned(),
                ..one(selector, &ed25519())
            };
            let signer = MailSigner::of(&dkim, &sender(), &env()).expect(selector);
            assert_eq!(signer.expect("a signer").domain, signed_for);
        }
        assert!(
            MailSigner::of(&MailDkim::default(), &sender(), &env())
                .expect("nothing set")
                .is_none()
        );
    }

    #[test]
    fn a_key_is_read_whatever_wraps_it_and_one_that_signs_no_mail_is_refused() {
        let [pkcs8, pkcs1] = rsa();
        let v2 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("a key");
        for (key, algorithm) in [
            (pkcs8, "rsa-sha256"),
            (pkcs1, "rsa-sha256"),
            (ed25519(), "ed25519-sha256"),
            (pem("PRIVATE KEY", v2.as_ref()), "ed25519-sha256"),
        ] {
            let signer = MailSigner::of(&one("s2026", &key), &sender(), &env())
                .unwrap_or_else(|refused| panic!("{refused}"))
                .expect("a signer");
            assert_eq!(signer.keys[0].key.algorithm(), algorithm);
        }
        let ec = aws_lc_rs::signature::EcdsaKeyPair::generate_pkcs8(
            &aws_lc_rs::signature::ECDSA_P256_SHA256_ASN1_SIGNING,
            &SystemRandom::new(),
        )
        .expect("a key");
        for key in [
            &pem("PRIVATE KEY", ec.as_ref()),
            "Key-marked",
            &pem("PRIVATE KEY", b"Key-marked"),
        ] {
            let said = refusal(&one("s2026", key));
            assert!(said.contains(&var_name("mail", "DKIM_KEY")), "{said}");
            assert!(
                said.contains("holds no key a mail can be signed with"),
                "{said}"
            );
            for quoted in key.lines() {
                assert!(!said.contains(quoted), "{said}");
            }
        }
    }

    /// RFC 6376 section 3.4.5.
    #[test]
    fn a_header_and_a_body_are_relaxed_as_the_rfc_shows() {
        let headers = headers(b"A: X\r\nB : Y\t\r\n\tZ  \r\n");
        let relaxed: Vec<String> = headers
            .iter()
            .map(|header| {
                let mut relaxed = Vec::new();
                relaxed_header(&header.name, header.value, &mut relaxed);
                String::from_utf8(relaxed).expect("ASCII")
            })
            .collect();
        assert_eq!(relaxed, ["a:X", "b:Y Z"]);
        assert_eq!(relaxed_body(b" C \r\nD \t E\r\n\r\n\r\n"), b" C\r\nD E\r\n");
        assert!(relaxed_body(b"\r\n \r\n").is_empty());
    }

    /// RFC 8463 appendix A.
    #[test]
    fn the_rfc_s_mail_signs_as_the_rfc_shows() {
        const BODY_HASH: &str = "2jUSOH9NhtVGCQWNr9BrIAPreKQjO6Sn7XIkfJVOzv8=";
        let written = [
            "From: Joe SixPack <joe@football.example.com>",
            "To: Suzie Q <suzie@shopping.example.net>",
            "Subject: Is dinner ready?",
            "Date: Fri, 11 Jul 2003 21:00:37 -0700 (PDT)",
            "Message-ID: <20030712040037.46341.5F8J@football.example.com>",
            "",
            "Hi.",
            "",
            "We lost the game.  Are you hungry yet?",
            "",
            "Joe.",
            "",
        ]
        .join("\r\n");
        let seed = BASE64
            .decode("nWGxne/9WmC6hEr0kuwsxERJxWl7MmkZcDusAxyuf2A=")
            .expect("the RFC\'s key");
        let key = SigningKey::read(&Secret::new(ed25519_v1(&seed))).expect("a key");
        let (head, body) = split(written.as_bytes());
        assert_eq!(
            BASE64.encode(digest(&SHA256, &relaxed_body(body))),
            BODY_HASH
        );
        let field = format!(
            "v=1; a=ed25519-sha256; c=relaxed/relaxed; d=football.example.com; \
             i=@football.example.com; q=dns/txt; s=brisbane; t=1528637909; h=from : to : subject \
             : date : message-id : from : subject : date; bh={BODY_HASH}; b="
        );
        let names = [
            "from",
            "to",
            "subject",
            "date",
            "message-id",
            "from",
            "subject",
            "date",
        ];
        let signature = key
            .sign(&hashed(&headers(head), &names, &field))
            .expect("signed");
        assert_eq!(
            BASE64.encode(signature),
            "/gCrinpcQOoIfuHNQIbq4pgh9kyIK3AQUdt9OdqQehSwhEIug4D11BusFa3bT3FY5OsU7ZbnKELq+eXdp1Q1Dw=="
        );
    }
}
