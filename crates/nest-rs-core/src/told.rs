//! [`told`] — a failure of a call to another service as a line tells it: its
//! chain, no URL in it past its origin and no status past its code. An HTTP
//! client's error quotes the URL its request was sent to, whose userinfo, path
//! and query hold what the caller sent — a password, an identifier, a token —
//! and, of a status, the reason phrase the dependency wrote; a middleware's or
//! an app's own sentence may quote either, and whoever tells such a failure
//! cuts it here.

use std::borrow::Cow;
use std::error::Error;

use crate::error_message;

/// What a line tells of `error`: its chain, as
/// [`error_message`](fn@error_message) says it, with every URL in it cut to
/// its origin — its scheme, its host and a port of digits — whatever wrote the
/// sentence: a client's error, with or without a `SafeLink` of its driver's
/// linked in, or an error handing that sentence on as its own
/// (`#[error(transparent)]`), which hides the client's error from the chain.
/// Every sentence the framework says of a failure of a call to another service
/// is cut here: a resilience policy's lines, the cause a `ReqwestError` keeps,
/// and what `nest-rs-reqwest`'s `SafeLink` says of a middleware's own failure
/// inside reqwest-middleware's error.
///
/// A URL is read wherever `://` is written, whatever precedes it, up to the
/// next whitespace, control character, double quote or angle bracket. A
/// closing bracket or quote it does not open is the sentence's, with the
/// punctuation after it, and so is the punctuation ending an authority alone;
/// both stay. Of what follows the `://`:
///
/// - the host is read after the last `@` of the authority, so no byte of a
///   userinfo is told, an `@` in a password included, nor digits of it as a
///   port;
/// - the authority ends at a `/`, `?` or `#`, or at the `\` a browser reads as
///   a `/`; an `@` after one is a userinfo's that holds it unencoded, or the
///   path's own: the host cannot be told from either, and the URL is told by
///   its scheme alone, as one whose IPv6 literal does not close;
/// - a run that ends on an authority alone, with an `@` after it ahead of the
///   next `/`, `?`, `#` or `\`, ends inside a userinfo holding what ended it
///   unencoded — a password with a space in it, which a parser encodes: the URL
///   goes on through that `@` and is told by its scheme alone, and so is one a
///   sentence goes on from to an address of mail, the words between cut too;
/// - no byte of the path, the query or the fragment is told, nor a port that
///   is no number.
///
/// The cut reads each URL a fixed number of times, whatever it holds.
///
/// A status reqwest's own sentence says, where an error hands that sentence
/// on and no `SafeLink` reads it, is told by its class and its code, and the
/// chain no further: reqwest writes after the code the reason phrase the
/// dependency answered with, which can end anywhere. The phrase its `Debug`
/// quotes — a sentence formatting reqwest's error with `{:?}` — is hyper's
/// `ReasonPhrase` holding a byte string, whose escapes say where it ends: it is
/// told `ReasonPhrase(..)`, and the chain after it as it is, but for one that
/// does not close, where the chain ends.
///
/// Not caught: a path, a query or a fragment holding a whitespace, a control
/// character, a double quote or an angle bracket unencoded — read as ending
/// there, what follows it said as the sentence's — and a userinfo holding one
/// beside a `/`, `?`, `#` or `\`, which no parser reads as a URL's; an
/// address with no `://` — a URI with no authority (`mailto:`), a reference
/// with no scheme (`//host/path`), a bare `user@host`, a path or a query quoted
/// alone, a URL written in parts — `url::Url`'s `Debug`, which a request's
/// `{:?}` prints beside its headers; and a value an error quotes that is no URL
/// and no status's phrase — what a cause beneath a sentence handed on says of
/// its own, which only an error naming its client's as its source — bare,
/// behind an `Arc` or a `Box`, or inside the I/O error a reader over a body
/// makes of it — leaves to that client's `SafeLink`. The line an edge files for
/// an error an app returns is [`error_message`](fn@error_message)'s to say.
pub fn told(error: &(dyn Error + 'static)) -> String {
    let chain = error_message(error);
    let chain = ended_at_a_status(&chain).unwrap_or(chain);
    let chain = phrases_cut(&chain).unwrap_or(chain);
    match origins(&chain) {
        Cow::Borrowed(_) => chain,
        Cow::Owned(cut) => cut,
    }
}

/// What reqwest's own sentence for a status opens with, up to its class.
const STATUS_SAID: &str = "HTTP status ";

/// What follows there for each class reqwest tells, up to the code.
const STATUS_CLASSES: [&str; 2] = ["client error (", "server error ("];

/// `text` ended at the code of the first status reqwest's own sentence says in
/// it, where a phrase follows that code — `None` where none does. reqwest
/// writes there the reason phrase the dependency answered with, which may hold
/// anything, a closing parenthesis included: nothing after the code can be
/// told from it.
fn ended_at_a_status(text: &str) -> Option<String> {
    let mut from = 0;
    while let Some(found) = text[from..].find(STATUS_SAID) {
        from += found + STATUS_SAID.len();
        let Some(code) = STATUS_CLASSES
            .iter()
            .find_map(|class| text[from..].strip_prefix(class))
        else {
            continue;
        };
        let digits = code.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && code[digits..].starts_with(' ') {
            let ends = text.len() - code.len() + digits;
            return Some(format!("{})", &text[..ends]));
        }
    }
    None
}

/// What reqwest's `Debug` of a status writes before the reason phrase the
/// dependency answered with: hyper's type, holding its bytes.
const PHRASE_QUOTED: &str = "ReasonPhrase(";

/// `text`, each reason phrase reqwest's `Debug` quotes in it told
/// `ReasonPhrase(..)` — `None` where none is. One that does not close as a byte
/// string ends the text there: nothing after it can be told from the phrase.
fn phrases_cut(text: &str) -> Option<String> {
    let mut cut = String::new();
    // Up to `kept`, `text` is in `cut` as it is told.
    let mut kept = 0;
    while let Some(found) = text[kept..].find(PHRASE_QUOTED) {
        let opened = kept + found + PHRASE_QUOTED.len();
        cut.push_str(&text[kept..opened]);
        cut.push_str("..)");
        let Some(quoted) = closed_phrase(&text[opened..]) else {
            return Some(cut);
        };
        kept = opened + quoted;
    }
    if kept == 0 {
        return None;
    }
    cut.push_str(&text[kept..]);
    Some(cut)
}

/// The length, at the start of `rest`, of a byte string and the parenthesis
/// closing it — `b"…")`, with the whitespace and the comma `{:#?}` writes
/// around it, or the `..)` a cut already wrote, so a sentence told twice says
/// the same — or `None` where `rest` opens no byte string that closes.
fn closed_phrase(rest: &str) -> Option<usize> {
    if rest.starts_with("..)") {
        return Some(3);
    }
    let bytes = rest.as_bytes();
    let spaces = |at: usize| {
        at + bytes[at..]
            .iter()
            .take_while(|byte| byte.is_ascii_whitespace())
            .count()
    };
    let mut at = spaces(0);
    if !rest[at..].starts_with("b\"") {
        return None;
    }
    at += 2;
    loop {
        match bytes.get(at)? {
            b'\\' => at += 2,
            b'"' => break,
            _ => at += 1,
        }
    }
    at = spaces(at + 1);
    if bytes.get(at) == Some(&b',') {
        at = spaces(at + 1);
    }
    (bytes.get(at) == Some(&b')')).then_some(at + 1)
}

/// Where RFC 3986 writes a URL's authority: after its scheme.
const AUTHORITY_FOLLOWS: &str = "://";

/// What may end a sentence, or a clause of it, after a URL.
const PUNCTUATION: [char; 6] = ['.', ',', ';', ':', '!', '?'];

/// `text`, each URL in it cut to its origin, as [`told`] reads one.
fn origins(text: &str) -> Cow<'_, str> {
    let mut cut = String::new();
    // Up to `kept`, `text` is in `cut` as it is told.
    let mut kept = 0;
    let mut from = 0;
    while let Some(found) = text[from..].find(AUTHORITY_FOLLOWS) {
        let after = from + found + AUTHORITY_FOLLOWS.len();
        let rest = &text[after..];
        let (url, origin) = match through_a_userinfo(rest) {
            Some(url) => (url, ""),
            None => {
                let url = unclosed(&rest[..rest.find(ends_a_url).unwrap_or(rest.len())]);
                (url, host_and_port(url))
            }
        };
        from = after + url.len();
        if origin.len() < url.len() {
            cut.push_str(&text[kept..after]);
            cut.push_str(origin);
            kept = from;
        }
    }
    if kept == 0 {
        return Cow::Borrowed(text);
    }
    cut.push_str(&text[kept..]);
    Cow::Owned(cut)
}

/// Where the authority `url` starts with ends: at RFC 3986's `/`, `?` or `#`,
/// or at the `\` a browser reads as a `/`.
fn authority_end(url: &str) -> Option<usize> {
    url.bytes()
        .position(|byte| matches!(byte, b'/' | b'?' | b'#' | b'\\'))
}

/// Whether no URL holds `character` unencoded, in any of its parts.
fn ends_a_url(character: char) -> bool {
    character.is_whitespace() || character.is_control() || matches!(character, '"' | '<' | '>')
}

/// The URL `rest` starts with where what ends its run is a userinfo's, held
/// unencoded as a password may hold a space, which a parser encodes: the run up
/// to it an authority alone, and an `@` following before the next `/`, `?`,
/// `#` or `\`. The URL goes on through the last such `@`, the host after it and
/// what follows up to the next character ending a run, and is told by its
/// scheme alone, the host being no more told apart from a sentence's words
/// going on to an address of mail. `None` where the run is the whole URL.
fn through_a_userinfo(rest: &str) -> Option<&str> {
    let run = rest.find(ends_a_url)?;
    if authority_end(&rest[..run]).is_some() {
        return None;
    }
    let past = &rest[run..];
    let at = run + past[..authority_end(past).unwrap_or(past.len())].rfind('@')?;
    let host = at + 1;
    let ends = rest[host..]
        .find(ends_a_url)
        .map_or(rest.len(), |ends| host + ends);
    Some(unclosed(&rest[..ends]))
}

/// `run` without what the sentence around it closes it with: a bracket or a
/// quote the run does not open, and the punctuation after it; and, where the
/// run is an authority alone, the punctuation ending it, which no host and no
/// port ends on. Punctuation after anything else may be the URL's own, and
/// stays in the run.
fn unclosed(run: &str) -> &str {
    let mut unopened = Unopened::of(run);
    let mut url = run;
    loop {
        let closed = url.trim_end_matches(PUNCTUATION);
        let closes = closed
            .chars()
            .next_back()
            .is_some_and(|last| unopened.takes(last));
        if !closes {
            let authority_alone = authority_end(closed).is_none();
            return if authority_alone { closed } else { url };
        }
        url = &closed[..closed.len() - 1];
    }
}

/// The closers a run holds and does not open, counted in one reading of it:
/// each bracket past the ones opened, and each quote left without its pair.
#[derive(Default)]
struct Unopened {
    round: isize,
    square: isize,
    curly: isize,
    single: bool,
    backtick: bool,
}

impl Unopened {
    fn of(run: &str) -> Self {
        let mut unopened = Self::default();
        for byte in run.bytes() {
            match byte {
                b'(' => unopened.round -= 1,
                b')' => unopened.round += 1,
                b'[' => unopened.square -= 1,
                b']' => unopened.square += 1,
                b'{' => unopened.curly -= 1,
                b'}' => unopened.curly += 1,
                b'\'' => unopened.single ^= true,
                b'`' => unopened.backtick ^= true,
                _ => {}
            }
        }
        unopened
    }

    /// Whether `last`, which the run ends with, is a closer it does not open,
    /// taken off the count: the run goes on without it.
    fn takes(&mut self, last: char) -> bool {
        let bracket = match last {
            ')' => &mut self.round,
            ']' => &mut self.square,
            '}' => &mut self.curly,
            '\'' => return std::mem::take(&mut self.single),
            '`' => return std::mem::take(&mut self.backtick),
            _ => return false,
        };
        let unopened = *bracket > 0;
        if unopened {
            *bracket -= 1;
        }
        unopened
    }
}

/// The host of `url`, what follows its `://`, and its port: the authority
/// after its last `@`, without a port that is no number, which no authority
/// holds — or nothing, where an `@` follows the authority's end and the host
/// cannot be told from a userinfo.
fn host_and_port(url: &str) -> &str {
    let (authority, past) = url.split_at(authority_end(url).unwrap_or(url.len()));
    if past.contains('@') {
        return "";
    }
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_userinfo, host_and_port)| host_and_port);
    let host_ends = match host_and_port.strip_prefix('[') {
        // A literal that does not close tells no host apart from a port: the scheme alone.
        Some(literal) => match literal.find(']') {
            Some(closing) => closing + 2,
            None => return "",
        },
        None => host_and_port.find(':').unwrap_or(host_and_port.len()),
    };
    let (host, port) = host_and_port.split_at(host_ends);
    let numbered = port
        .strip_prefix(':')
        .is_some_and(|port| port.bytes().all(|digit| digit.is_ascii_digit()));
    if numbered { host_and_port } else { host }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a URL below carries past its origin.
    const SENT: &str = "s3cr3t";

    /// An error saying `0`, above the cause it holds.
    #[derive(Debug, thiserror::Error)]
    #[error("{0}")]
    struct Said(&'static str, #[source] Option<Box<Said>>);

    /// A reason phrase reqwest's `Debug` quotes — a sentence formatting a
    /// status error with `{:?}` or `{:#?}` — is told `ReasonPhrase(..)`, an
    /// escaped quote and a parenthesis in it included, and the chain after it
    /// as it is; one that does not close ends the chain there.
    #[test]
    fn a_reason_phrase_reqwests_debug_quotes_is_told_without_its_bytes() {
        let compact = Said(
            r#"token fetch failed: reqwest::Error { kind: Status(401, Some(ReasonPhrase(b"ada@example.com \"locked\" (2)"))), url: "https://idp.example/token?id=s3cr3t" }"#,
            Some(Box::new(Said("the partner", None))),
        );
        assert_eq!(
            told(&compact),
            r#"token fetch failed: reqwest::Error { kind: Status(401, Some(ReasonPhrase(..))), url: "https://idp.example" }: the partner"#
        );
        let pretty = Said(
            "kind: Status(\n    401,\n    Some(\n        ReasonPhrase(\n            b\"ada locked\",\n        ),\n    ),\n)",
            None,
        );
        assert_eq!(
            told(&pretty),
            "kind: Status(\n    401,\n    Some(\n        ReasonPhrase(..),\n    ),\n)"
        );
        let open = Said("kind: Status(401, Some(ReasonPhrase(b\"ada locked", None);
        assert_eq!(told(&open), "kind: Status(401, Some(ReasonPhrase(..)");
        let once = told(&compact);
        let again = Said(Box::leak(once.clone().into_boxed_str()), None);
        assert_eq!(told(&again), once, "a sentence told twice says the same");
    }

    #[test]
    fn every_link_of_a_chain_is_told_with_its_urls_cut() {
        let chain = Said(
            "the tracker could not be reached",
            Some(Box::new(Said(
                "error sending request for url (https://tracker.example/parcels/s3cr3t)",
                Some(Box::new(Said(
                    "redirected to https://user:s3cr3t@login.example/?next=s3cr3t",
                    None,
                ))),
            ))),
        );
        assert_eq!(
            told(&chain),
            "the tracker could not be reached: error sending request for url \
             (https://tracker.example): redirected to https://login.example"
        );
        assert_eq!(
            told(&Said("the ledger refused the entry", None)),
            "the ledger refused the entry"
        );
    }

    #[test]
    fn a_status_reqwests_own_sentence_says_is_told_by_its_code_and_nothing_after_it() {
        for (text, told) in [
            (
                "HTTP status server error (503 shard db-7 refused token=s3cr3t) for url \
                 (https://host/parcels/s3cr3t)",
                "HTTP status server error (503)",
            ),
            (
                "the tracker failed: HTTP status client error (404 no parcel (s3cr3t) here)",
                "the tracker failed: HTTP status client error (404)",
            ),
            (
                "HTTP status server error (502): then HTTP status server error (503 s3cr3t)",
                "HTTP status server error (502): then HTTP status server error (503)",
            ),
        ] {
            assert_eq!(ended_at_a_status(text).as_deref(), Some(told), "{text}");
        }
        for as_said in [
            "the tracker failed: HTTP status server error (503)",
            "HTTP status server error (503): see https://host/parcels",
            "HTTP status server error (unknown s3cr3t)",
            "HTTP status server error (",
            "HTTP status of the tracker: client error",
            "HTTP status ",
        ] {
            assert_eq!(ended_at_a_status(as_said), None, "{as_said}");
        }
        assert_eq!(
            told(&Said(
                "token refused: HTTP status client error (401 user ada@example.com locked) for \
                 url (https://idp.example/token?client_secret=s3cr3t)",
                None,
            )),
            "token refused: HTTP status client error (401)",
            "the phrase cut first, the chain no further"
        );
    }

    #[test]
    fn a_url_is_cut_to_its_scheme_host_and_port_wherever_the_sentence_holds_it() {
        for (text, told) in [
            (
                "error sending request for url \
                 (https://user:pw@host:8443/parcels/s3cr3t?token=s3cr3t): client error (Connect)",
                "error sending request for url (https://host:8443): client error (Connect)",
            ),
            (
                "could not fetch https://host/parcels/s3cr3t",
                "could not fetch https://host",
            ),
            (
                "invalid URL \"https://host/p?token=s3cr3t\" given",
                "invalid URL \"https://host\" given",
            ),
            (
                "invalid URL 'https://host/p?token=s3cr3t', twice",
                "invalid URL 'https://host', twice",
            ),
            (
                "invalid URL `https://host/p?token=s3cr3t`: no base",
                "invalid URL `https://host`: no base",
            ),
            (
                "see <https://host/p?token=s3cr3t#s3cr3t> for more",
                "see <https://host> for more",
            ),
            (
                "from https://a.example/s3cr3t?k=1 to http://b.example:8080/y#s3cr3t",
                "from https://a.example to http://b.example:8080",
            ),
            (
                "proxied https://proxy.example/?to=https://inner.example/s3cr3t",
                "proxied https://proxy.example",
            ),
            (
                "query {https://host/p?filter={s3cr3t}|s3cr3t}",
                "query {https://host}",
            ),
            (
                "refused [https://host/s3cr3t], (https://host/s3cr3t). Then gave up",
                "refused [https://host], (https://host). Then gave up",
            ),
            ("https://host\\s3cr3t", "https://host"),
        ] {
            assert_eq!(origins(text), told);
            assert!(!origins(text).contains(SENT), "{text}");
        }
    }

    /// Punctuation ending a URL past its authority may be its own, so it goes
    /// with what is cut; after an authority alone it is the sentence's, no
    /// host and no port ending on one.
    #[test]
    fn punctuation_ending_a_url_is_the_sentences_after_an_authority_alone() {
        for (text, told) in [
            ("ws://host/socket?ticket=s3cr3t.", "ws://host"),
            (
                "could not fetch https://host/s3cr3t, then gave up",
                "could not fetch https://host then gave up",
            ),
            ("see https://host.", "see https://host."),
            ("see https://host:8443, then", "see https://host:8443, then"),
            ("is it https://host?", "is it https://host?"),
            (
                "refused by https://user:s3cr3t@host:8443.",
                "refused by https://host:8443.",
            ),
        ] {
            assert_eq!(origins(text), told);
        }
    }

    #[test]
    fn a_scheme_other_than_https_is_cut_the_same_and_its_userinfo_dropped() {
        for (text, told) in [
            (
                "postgres://ledger:s3cr3t@db.internal:5432/ledger?sslmode=verify-full refused",
                "postgres://db.internal:5432 refused",
            ),
            ("redis://:s3cr3t@cache:6379/0", "redis://cache:6379"),
            ("git+ssh://git@host/s3cr3t.git", "git+ssh://host"),
            (
                "jdbc:postgresql://db:5432/ledger?password=s3cr3t",
                "jdbc:postgresql://db:5432",
            ),
            ("x-app.v2://host/s3cr3t", "x-app.v2://host"),
            ("file:///var/run/s3cr3t", "file://"),
            ("(HTTPS://HOST/S3CR3T)", "(HTTPS://HOST)"),
        ] {
            assert_eq!(origins(text), told);
        }
    }

    /// `://` is read as a URL's whatever precedes it: a scheme RFC 3986 would
    /// refuse, or none, hides a userinfo and a path no better.
    #[test]
    fn what_follows_an_authoritys_mark_is_cut_whatever_precedes_it() {
        for (text, told) in [
            ("://user:s3cr3t@host/s3cr3t", "://host"),
            ("1.2://user:s3cr3t@host/s3cr3t", "1.2://host"),
            ("see a://b/c for more", "see a://b for more"),
            ("https://://s3cr3t", "https://:"),
        ] {
            assert_eq!(origins(text), told);
        }
    }

    #[test]
    fn an_ipv6_authority_keeps_its_literal_and_its_port() {
        for (text, told) in [
            (
                "https://[2001:db8::1]:8443/parcels/s3cr3t?token=s3cr3t",
                "https://[2001:db8::1]:8443",
            ),
            ("https://user:s3cr3t@[::1]/x", "https://[::1]"),
            ("https://user:s3cr3t@[::1]:8443/x", "https://[::1]:8443"),
            (
                "for url (https://[::1]): refused",
                "for url (https://[::1]): refused",
            ),
            ("https://[::1]:s3cr3t/x", "https://[::1]"),
            (
                "connect to https://[::1:s3cr3t/x failed",
                "connect to https:// failed",
            ),
        ] {
            assert_eq!(origins(text), told);
        }
    }

    #[test]
    fn a_port_that_is_no_number_is_not_told() {
        for (text, told) in [
            ("https://host:s3cr3t/x", "https://host"),
            ("https://host:80s3cr3t/x", "https://host"),
            ("https://host:8443/x", "https://host:8443"),
            ("https://host:/x", "https://host:"),
        ] {
            assert_eq!(origins(text), told);
        }
    }

    /// The host is what follows the last `@` of the authority, so nothing of a
    /// userinfo is told, an `@` in its password included, nor digits of it as
    /// a port.
    #[test]
    fn a_userinfo_is_never_told_as_a_host_or_a_port() {
        for (text, told) in [
            ("https://ledger@host/x failed", "https://host failed"),
            ("https://ledger:8443@host", "https://host"),
            ("https://ledger:s3@cr3t@host:8443/x", "https://host:8443"),
            ("https://led%2Fger:s3%40cr%3Ft@host/x", "https://host"),
            ("https://ledger:s3cr3t@", "https://"),
            ("https://ledger:s3cr3t@/x", "https://"),
            ("(https://ledger:s3cr3t)@host/x)", "(https://host)"),
        ] {
            assert_eq!(origins(text), told);
        }
    }

    /// A userinfo holding a `/`, a `?`, a `#` or a `\` it did not encode ends
    /// the authority early for a parser, and an `@` in a path follows one the
    /// same: the host cannot be told from either, so the scheme alone is.
    #[test]
    fn a_url_whose_host_cannot_be_told_from_a_userinfo_is_told_by_its_scheme_alone() {
        for (text, told) in [
            (
                "postgres://ledger:2024/Spring@db.internal:5432/ledger refused",
                "postgres:// refused",
            ),
            ("https://ledger:1234?x9@host/p", "https://"),
            ("https://ledger:s3cr/3t@host/x failed", "https:// failed"),
            ("https://ledger:s3cr#3t@host/x", "https://"),
            ("https://ledger:s3cr\\3t@host/x", "https://"),
            ("https://ledger:s3@cr/3t@host/x", "https://"),
            (
                "for url (https://api.example/users?email=ledger@corp.example): refused",
                "for url (https://): refused",
            ),
            ("https://api.example/users/ledger@corp.example", "https://"),
            (
                "proxied https://proxy.example/?to=https://ledger:s3cr3t@inner.example/x",
                "proxied https://",
            ),
        ] {
            assert_eq!(origins(text), told);
            for kept in [
                "ledger",
                "2024",
                "1234",
                "s3",
                "corp",
                "db.internal",
                "host",
            ] {
                assert!(!origins(text).contains(kept), "`{kept}` of {text}");
            }
        }
    }

    /// Every string of up to `length` characters of `alphabet`.
    fn strings(alphabet: &[char], length: usize) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut last = 0;
        for _ in 0..length {
            let from = std::mem::replace(&mut last, all.len());
            for at in from..all.len() {
                for character in alphabet {
                    let longer = format!("{}{character}", all[at]);
                    all.push(longer);
                }
            }
        }
        all
    }

    /// Every userinfo of a few characters — a name, digits, the delimiters a
    /// URL owes an encoding and the `:` and `@` it may hold — before a host
    /// and a port: none of its letters and none of its digits is told, in any
    /// place.
    #[test]
    fn no_userinfo_tells_a_byte_of_itself_whatever_delimiters_it_holds() {
        for userinfo in strings(&['U', '7', ':', '@', '/', '?', '#', '\\'], 4) {
            for rest in ["", "/p", ":5432/p?q#f"] {
                let text = format!("refused x://{userinfo}@h{rest} twice");
                let told = origins(&text);
                assert!(!told.contains(['U', '7']), "{text} is told {told}");
                assert!(
                    told.starts_with("refused x://") && told.ends_with(" twice"),
                    "{text} is told {told}"
                );
            }
        }
    }

    /// Every path, query and fragment of a few characters after a host and a
    /// port, an `@` in them included: none of its letters and none of its
    /// digits is told.
    #[test]
    fn nothing_past_an_authority_tells_a_byte_of_itself_whatever_it_holds() {
        for start in ['/', '?', '#', '\\'] {
            for past in strings(&['P', '7', ':', '@', '/', '?', '#', '.'], 3) {
                for authority in ["h", "h:5432", "u:w@h:5432"] {
                    let text = format!("refused x://{authority}{start}{past}");
                    let told = origins(&text);
                    assert!(!told.contains(['P', '7']), "{text} is told {told}");
                }
            }
        }
    }

    /// A userinfo holding a whitespace, a double quote or an angle bracket
    /// unencoded — a password a parser encodes — is read on to the `@` ahead
    /// of the authority's end, and the URL told by its scheme alone, as is one
    /// a sentence goes on from to an address of mail.
    #[test]
    fn a_userinfo_holding_what_ends_a_run_is_read_on_to_its_at() {
        for (text, told) in [
            (
                "postgres://ledger:s3 cr3t@db.internal/ledger refused",
                "postgres:// refused",
            ),
            (
                "postgres://ledger:correct horse s3cr3t@db/ledger?sslmode=require refused",
                "postgres:// refused",
            ),
            (
                "token refresh against https://svc:pa ss@idp.example/token?client_secret=s3cr3t failed",
                "token refresh against https:// failed",
            ),
            ("https://Ada Lovelace:s3cr3t@host/x", "https://"),
            ("https:// ledger:s3cr3t@host", "https://"),
            (
                "invalid URL \"https://ledger:s3\"cr3t@host/x\"",
                "invalid URL \"https://\"",
            ),
            ("see <https://ledger:s3<cr3t@host>.", "see <https://>."),
            ("(https://ledger:s3 cr3t@host:8443).", "(https://)."),
            (
                "request to https://api.example failed; ask ledger@corp.example for help",
                "request to https:// for help",
            ),
        ] {
            assert_eq!(origins(text), told);
            for kept in ["ledger", "s3", "cr3t", "horse", "Lovelace", "pa", "ss"] {
                assert!(!origins(text).contains(kept), "`{kept}` of {text}");
            }
        }
        for (text, told) in [
            (
                "https://host/x failed; ask ledger@corp.example",
                "https://host failed; ask ledger@corp.example",
            ),
            (
                "from https://a.example to https://b.example",
                "from https://a.example to https://b.example",
            ),
            (
                "https://a.example and https://ledger@b.example/x",
                "https://a.example and https://b.example",
            ),
        ] {
            assert_eq!(
                origins(text),
                told,
                "an `@` past an authority's end, or none"
            );
        }
    }

    /// Every userinfo of a few characters — a name, digits, the `:` and `@` it
    /// may hold and what ends a run that a parser encodes in it — before a host
    /// and a port: none of its letters and none of its digits is told.
    #[test]
    fn no_userinfo_tells_a_byte_of_itself_whatever_ends_a_run_in_it() {
        for userinfo in strings(&['U', '7', ':', '@', ' ', '"', '<', '>'], 4) {
            for rest in ["", "/p", ":5432/p?q#f"] {
                let text = format!("refused x://{userinfo}@h{rest} twice");
                let told = origins(&text);
                assert!(!told.contains(['U', '7']), "{text} is told {told}");
                assert!(
                    told.starts_with("refused x://") && told.ends_with(" twice"),
                    "{text} is told {told}"
                );
            }
        }
    }

    /// The limit `told` names: a path, a query or a fragment holding a
    /// whitespace, a double quote or an angle bracket unencoded is read as
    /// ending there, what follows said as the sentence's, and so is a userinfo
    /// holding one beside a `/`, which no parser reads as a URL's.
    #[test]
    fn a_path_holding_what_ends_a_run_is_read_as_ending_there() {
        for (text, told) in [
            (
                "could not fetch https://host/my s3cr3t?token=s3cr3t",
                "could not fetch https://host s3cr3t?token=s3cr3t",
            ),
            (
                "postgres://ledger:s3/cr3t pw@db/ledger refused",
                "postgres://ledger pw@db/ledger refused",
            ),
        ] {
            assert_eq!(origins(text), told);
        }
    }

    /// What `told` promises nothing of: an address with no `://`.
    #[test]
    fn what_holds_no_authoritys_mark_is_left_as_it_is_said() {
        for text in [
            "tcp connect error: 127.0.0.1:8443: Connection refused (os error 111)",
            "the upstream answered 503 at host:443",
            "expected `std::fmt::Display`, found a path: //comment",
            "mailto:ledger@corp.example bounced",
            "ledger@db.internal could not be reached",
            "ledger:pw@tcp(db.internal:3306)/ledger",
            "//db.internal/ledger",
            "https://",
            "",
        ] {
            assert!(matches!(origins(text), Cow::Borrowed(same) if same == text));
        }
    }

    /// How long a megabyte may take to cut before the suite calls it hung.
    const HANGS: std::time::Duration = std::time::Duration::from_secs(60);

    /// A megabyte of each shape a dependency may write is cut in a pass linear
    /// in it. No cost is measured: one pass over a megabyte takes
    /// milliseconds, and a pass reading the run again per character of it a
    /// quarter of an hour at the least, which [`HANGS`] tells apart on any
    /// machine.
    #[test]
    fn a_megabyte_of_any_shape_is_cut_in_one_pass() {
        const MEGABYTE: usize = 1 << 20;
        let of = |unit: &str| unit.repeat(MEGABYTE / unit.len());
        let shapes = [
            ("closers", format!("x://a{}", of(")")), None),
            (
                "closers and punctuation",
                format!("x://a/b{}", of(").]!}?")),
                Some(format!("x://a{}", of(").]!}?"))),
            ),
            (
                "openers",
                format!("x://a/{}", of("(")),
                Some("x://a".to_owned()),
            ),
            ("authority marks", of("://"), Some("://:".to_owned())),
            (
                "urls",
                of("a://b/c "),
                Some("a://b ".repeat(MEGABYTE / "a://b/c ".len())),
            ),
            ("port marks", format!("x://a{}", of(":")), None),
            (
                "userinfo marks",
                format!("x://{}", of("@")),
                Some("x://".to_owned()),
            ),
            (
                "userinfo marks in a path",
                format!("x://a/{}", of("@")),
                Some("x://".to_owned()),
            ),
            (
                "userinfos holding what ends a run",
                of("x://a @b "),
                Some("x:// ".repeat(MEGABYTE / "x://a @b ".len())),
            ),
            (
                "what ends a run before one userinfo mark",
                format!("x://a{}@b", of(" ")),
                Some("x://".to_owned()),
            ),
            ("one run", format!("x://{}", of("a")), None),
            (
                "one scheme",
                format!("{}://b/c", of("a")),
                Some(format!("{}://b", of("a"))),
            ),
        ];
        let count = shapes.len();
        let (cut, done) = std::sync::mpsc::channel();
        for (shape, text, told) in shapes {
            let cut = cut.clone();
            std::thread::spawn(move || {
                let as_told = origins(&text) == told.as_deref().unwrap_or(&text);
                cut.send((shape, as_told)).expect("the test waits");
            });
        }
        for _ in 0..count {
            let (shape, as_told) = done
                .recv_timeout(HANGS)
                .expect("a megabyte is cut in one pass");
            assert!(as_told, "{shape}");
        }
    }
}
