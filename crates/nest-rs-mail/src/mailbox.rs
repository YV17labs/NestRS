use std::fmt;
use std::str::FromStr;

use icu_normalizer::ComposingNormalizerBorrowed;
use lettre::Address;
use lettre::message::Mailbox as Parsed;
use serde::{Deserialize, Serialize};
use url::Host;

use crate::MailError;

/// The most characters a name takes. Lettre writes it on the line of its address, a
/// backslash before each quote, and a line stops at 998 (RFC 5322, 2.1.1).
const NAME_MAX: usize = 255;

const NOT_AN_ADDRESS: MailError = MailError::invalid(
    "address",
    "is no mail address: write `ada@acme.test` or `Ada <ada@acme.test>`",
);

/// An address and the name shown beside it, RFC 5322's *mailbox*.
///
/// It is read from `ada@acme.test` or `Ada <ada@acme.test>`, and refuses a
/// control character, a name of more than 255 characters, a list, and a domain that
/// is an IP address or holds a `%`; its domain is kept in ASCII and its local part in
/// NFC, so two spellings of one address are one. It has no `Display`, and its `Debug`
/// prints neither part: [`address`](Self::address) is the one read.
///
/// ```
/// use nest_rs_mail::Mailbox;
///
/// let ada: Mailbox = "Ada <ada@café.example>".parse()?;
/// assert_eq!(ada.name(), Some("Ada"));
/// assert_eq!(ada.address(), "ada@xn--caf-dma.example");
///
/// let injected = "ada@acme.test\r\nBcc: eve@evil.test".parse::<Mailbox>();
/// assert!(injected.is_err());
/// # Ok::<(), nest_rs_mail::MailError>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Stored", into = "Stored")]
pub struct Mailbox {
    name: Option<String>,
    address: Address,
}

/// A mailbox as a stored mail holds it, before it is checked.
#[derive(Serialize, Deserialize)]
struct Stored {
    address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

impl Mailbox {
    /// `address` under `name`, taken as written, commas and brackets included. A
    /// blank name is none.
    pub fn new(name: &str, address: &str) -> Result<Self, MailError> {
        refuse_control("name", name)?;
        refuse_control("address", address)?;
        Self::checked(Some(name), &parsed(address)?)
    }

    /// The name shown beside the address.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The address itself, its domain in ASCII.
    pub fn address(&self) -> &str {
        self.address.as_ref()
    }

    /// The address's domain, which a Message-ID and an EHLO are said with.
    pub(crate) fn domain(&self) -> &str {
        self.address.domain()
    }

    /// The address as an SMTP envelope holds it.
    pub(crate) const fn envelope(&self) -> &Address {
        &self.address
    }

    /// The mailbox as a header names it.
    pub(crate) fn header(&self) -> Parsed {
        Parsed::new(self.name.clone(), self.address.clone())
    }

    /// `address`, already parsed, with its domain read as a host name.
    fn checked(name: Option<&str>, address: &Address) -> Result<Self, MailError> {
        let domain = match host(address.domain()) {
            Some(Host::Domain(domain)) => domain,
            Some(_) => {
                return Err(MailError::invalid(
                    "address",
                    "names an IP address for a domain: name the domain",
                ));
            }
            None => return Err(NOT_AN_ADDRESS),
        };
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        if name.is_some_and(|name| name.chars().count() > NAME_MAX) {
            return Err(MailError::invalid("name", "is longer than 255 characters"));
        }
        let user = ComposingNormalizerBorrowed::new_nfc().normalize(address.user());
        Ok(Self {
            name: name.map(str::to_owned),
            address: parsed(&format!("{user}@{domain}"))?,
        })
    }
}

#[expect(
    clippy::map_err_ignore,
    reason = "the parser's error may quote the address"
)]
fn parsed<T: FromStr>(input: &str) -> Result<T, MailError> {
    input.parse().map_err(|_| NOT_AN_ADDRESS)
}

/// The host `text` names, a DNS name in lower-case ASCII.
pub(crate) fn host(text: &str) -> Option<Host> {
    // `Host` reads a URL's host, where `%2E` is a dot: another name.
    if text.contains('%') {
        return None;
    }
    // Nor does it hold a name to its labels: `$(POD_NAME)` and `a..b` are hosts to it.
    Host::parse(text)
        .ok()
        .filter(|host| !matches!(host, Host::Domain(name) if !is_domain(name)))
}

/// Whether `name` is a domain name as RFC 5321 writes it (section 4.1.2).
fn is_domain(name: &str) -> bool {
    name.len() <= 253 && name.split('.').all(is_label)
}

/// Whether `label` is one of a domain name.
pub(crate) fn is_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

/// A line break in a header's value starts another header.
pub(crate) fn refuse_control(part: &'static str, value: &str) -> Result<(), MailError> {
    if value.contains(char::is_control) {
        return Err(MailError::invalid(part, "holds a control character"));
    }
    Ok(())
}

impl FromStr for Mailbox {
    type Err = MailError;

    fn from_str(input: &str) -> Result<Self, MailError> {
        refuse_control("address", input)?;
        let Parsed { name, email } = parsed(input)?;
        Self::checked(name.as_deref(), &email)
    }
}

impl TryFrom<&str> for Mailbox {
    type Error = MailError;

    fn try_from(input: &str) -> Result<Self, MailError> {
        input.parse()
    }
}

impl TryFrom<&String> for Mailbox {
    type Error = MailError;

    fn try_from(input: &String) -> Result<Self, MailError> {
        input.parse()
    }
}

impl TryFrom<String> for Mailbox {
    type Error = MailError;

    fn try_from(input: String) -> Result<Self, MailError> {
        input.parse()
    }
}

impl TryFrom<Stored> for Mailbox {
    type Error = MailError;

    fn try_from(stored: Stored) -> Result<Self, MailError> {
        Self::new(stored.name.as_deref().unwrap_or_default(), &stored.address)
    }
}

impl From<Mailbox> for Stored {
    fn from(mailbox: Mailbox) -> Self {
        Self {
            address: mailbox.address.to_string(),
            name: mailbox.name,
        }
    }
}

impl fmt::Debug for Mailbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mailbox").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use lettre::message::Mailboxes;
    use lettre::message::header::{Headers, ReplyTo};
    use nest_rs_testing::printed;

    use super::*;

    fn read(input: &str) -> Mailbox {
        input
            .parse()
            .unwrap_or_else(|error| panic!("{input}: {error}"))
    }

    #[test]
    fn an_address_is_read_bare_or_named() {
        for (input, name, address) in [
            ("ada@acme.test", None, "ada@acme.test"),
            ("Ada <ada@acme.test>", Some("Ada"), "ada@acme.test"),
            (
                "\"Lovelace, Ada\" <ada@acme.test>",
                Some("Lovelace, Ada"),
                "ada@acme.test",
            ),
            ("<ada@acme.test>", None, "ada@acme.test"),
            ("\"  \" <ada@acme.test>", None, "ada@acme.test"),
            ("ada@café.example", None, "ada@xn--caf-dma.example"),
            ("zoé@acme.test", None, "zoé@acme.test"),
            ("ada%40home@acme.test", None, "ada%40home@acme.test"),
        ] {
            let mailbox = read(input);
            assert_eq!(
                (mailbox.name(), mailbox.address()),
                (name, address),
                "{input}"
            );
        }
    }

    #[test]
    fn two_spellings_of_one_local_part_are_one_mailbox() {
        let composed = read("zo\u{e9}@home.test");
        assert_eq!(composed.address(), "zo\u{e9}@home.test");
        let decomposed = "zoe\u{301}@home.test";
        let stored = serde_json::json!({ "address": decomposed });
        for (by, mailbox) in [
            ("parsing", read(decomposed)),
            ("new", Mailbox::new("", decomposed).expect("an address")),
            ("decoding", serde_json::from_value(stored).expect("stored")),
        ] {
            assert_eq!(mailbox, composed, "by {by}");
        }
    }

    #[test]
    fn a_name_is_taken_as_written_and_a_blank_one_is_none() {
        let named = |name| Mailbox::new(name, "ada@acme.test").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(named("Lovelace, <Ada>").name(), Some("Lovelace, <Ada>"));
        assert_eq!(named("  Ada ").name(), Some("Ada"));
        assert_eq!(named(" ").name(), None);
        assert_eq!(named(""), read("ada@acme.test"));
    }

    #[test]
    fn what_no_mailbox_holds_is_refused_without_being_quoted() {
        for input in [
            "",
            "ada",
            "ada@",
            "@acme.test",
            "Ada <ada@acme.test",
            "ada@acme.test, bob@acme.test",
            "Ada <ada@acme.test>, Bob <bob@acme.test>",
            "ada@acme.test\r\nBcc: eve@evil.test",
            "ada@acme.test\n",
            "Ada\r\nBcc: eve@evil.test <ada@acme.test>",
            "Ada\0 <ada@acme.test>",
            "Ada\t <ada@acme.test>",
            "ada@[127.0.0.1]",
            "ada@[IPv6:::1]",
            "ada@127.0.0.1",
            "ada@::1",
            "ada@acme%2Etest",
            "Ada <ada@acme%2Etest>",
            "ada@b%6Cocked.test",
            "ada@acme_mail.test",
            "ada@acme..test",
            "ada@-acme.test",
        ] {
            let error = input.parse::<Mailbox>().expect_err(input);
            assert!(error.is_permanent(), "{input}");
            let printed = printed(&error);
            for marked in ["acme.test>,", "bob", "eve", "127", "Ada\r"] {
                assert!(!printed.contains(marked), "{input:?} is quoted: {printed}");
            }
        }
        for name in ["Ada\r\nBcc: eve@evil.test", "Ada\n", "Ada\0", "Ada\t"] {
            let error = Mailbox::new(name, "ada@acme.test").expect_err(name);
            assert_eq!(
                error.to_string(),
                "the mail's name holds a control character"
            );
        }
        let long = "Eve".repeat(86);
        for refused in [
            Mailbox::new(&long, "ada@acme.test"),
            format!("{long} <ada@acme.test>").parse(),
        ] {
            assert_eq!(
                refused.expect_err("too long").to_string(),
                "the mail's name is longer than 255 characters"
            );
        }
    }

    #[test]
    fn the_longest_name_and_address_stand_on_one_line() {
        let label = "a".repeat(63);
        let address = format!("{label}@{label}.{label}.{label}.{}", &label[..61]);
        let longest = Mailbox::new(&"\"".repeat(255), &address).expect("a mailbox");
        let mut headers = Headers::new();
        headers.set(ReplyTo::from(Mailboxes::from(longest.header())));
        assert!(headers.to_string().lines().all(|line| line.len() <= 998));
    }

    #[test]
    fn a_refusal_says_what_to_write() {
        for (input, said) in [
            (
                "ada\n@acme.test",
                "the mail's address holds a control character",
            ),
            (
                "ada",
                "the mail's address is no mail address: write `ada@acme.test` or `Ada <ada@acme.test>`",
            ),
            (
                "ada@127.0.0.1",
                "the mail's address names an IP address for a domain: name the domain",
            ),
        ] {
            assert_eq!(input.parse::<Mailbox>().expect_err(input).to_string(), said);
        }
    }

    #[test]
    fn a_stored_mailbox_is_read_through_the_same_refusals() {
        let ada = read("Ada <ada@acme.test>");
        let stored = serde_json::to_value(&ada).expect("a mailbox is written");
        assert_eq!(
            stored,
            serde_json::json!({ "address": "ada@acme.test", "name": "Ada" })
        );
        assert_eq!(
            serde_json::from_value::<Mailbox>(stored).expect("read back"),
            ada
        );
        assert_eq!(
            serde_json::to_value(read("ada@acme.test")).expect("written"),
            serde_json::json!({ "address": "ada@acme.test" })
        );
        for refused in [
            serde_json::json!({ "address": "ada@acme.test\r\nBcc: eve@evil.test" }),
            serde_json::json!({ "address": "ada@acme.test", "name": "Ada\r\nBcc: x" }),
            serde_json::json!({ "name": "Ada" }),
            serde_json::json!({ "address": "ada@acme%2Etest" }),
        ] {
            serde_json::from_value::<Mailbox>(refused).expect_err("refused again");
        }
    }

    #[test]
    fn debug_prints_neither_the_name_nor_the_address() {
        let printed = format!(
            "{:?} {:#?}",
            read("Ada <ada@acme.test>"),
            read("bob@acme.test")
        );
        for marked in ["Ada", "ada", "bob", "acme"] {
            assert!(!printed.contains(marked), "{printed}");
        }
    }
}
