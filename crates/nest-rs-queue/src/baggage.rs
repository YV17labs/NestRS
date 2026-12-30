//! A job's W3C Baggage: the `baggage` list its envelope carried, kept raw for
//! the attempt and written back on every push the attempt makes — carried, never
//! trusted, and read by the framework for one member, the job's language.

use std::sync::Arc;

use nest_rs_core::__private::{Locale, is_http_token};
use nest_rs_core::{AmbientValue, Continuation};

/// The list-members W3C Baggage has every platform propagate: a list holding
/// more is dropped whole, never cut.
const MAX_MEMBERS: usize = 64;

/// The bytes W3C Baggage has every platform propagate.
const MAX_BYTES: usize = 8192;

/// The member naming a job's language, as OpenID Connect Core §5.1 names a person's.
const LOCALE: &str = "locale";

/// A W3C Baggage list a job carried, within the specification's limits, as it
/// was written.
#[derive(PartialEq, Eq)]
pub(crate) struct Baggage(String);

/// Its size, never its members: a producer's baggage may name a user.
impl std::fmt::Debug for Baggage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Baggage({} bytes)", self.0.len())
    }
}

impl Baggage {
    /// `raw` when it is a W3C Baggage list within the limits every platform
    /// propagates; otherwise what is wrong with it, never the value.
    pub(crate) fn parse(raw: &str) -> Result<Self, BaggageRefusal> {
        if raw.len() > MAX_BYTES {
            return Err(BaggageRefusal::Oversized);
        }
        for (index, member) in raw.split(',').enumerate() {
            if index == MAX_MEMBERS {
                return Err(BaggageRefusal::Oversized);
            }
            if !list_member(member.trim_matches(is_ows)) {
                return Err(BaggageRefusal::Malformed);
            }
        }
        Ok(Self(raw.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// `carried` naming `locale` and no other language; `None` where the member would
    /// pass what every platform propagates.
    pub(crate) fn speaking(carried: Option<&Self>, locale: Locale) -> Option<Self> {
        let others = carried.into_iter().flat_map(|carried| carried.0.split(','));
        let mut members: Vec<&str> = others
            .filter(|member| language_in(member).is_none())
            .collect();
        let named = format!("{LOCALE}={locale}");
        members.push(&named);
        Self::parse(&members.join(",")).ok()
    }

    /// The language the list names, where the app speaks it: whoever wrote the list, no
    /// other text of it is read.
    pub(crate) fn locale(&self) -> Option<Locale> {
        self.0
            .split(',')
            .find_map(language_in)
            .and_then(Locale::matching)
    }
}

/// Propagated wherever the attempt continues, a push included: W3C Baggage has
/// a platform pass on what it does not understand.
impl AmbientValue for Baggage {
    fn carry(self: Arc<Self>, _into: Continuation) -> Option<Arc<Self>> {
        Some(self)
    }
}

/// Why a job's `baggage` was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BaggageRefusal {
    /// Not a list W3C Baggage's grammar reads.
    Malformed,
    /// More list-members or bytes than every platform propagates.
    Oversized,
}

/// What a member naming a language says, without its properties.
fn language_in(member: &str) -> Option<&str> {
    let pair = member.split(';').next()?;
    let (key, value) = pair.split_once('=')?;
    (key.trim_matches(is_ows) == LOCALE).then(|| value.trim_matches(is_ows))
}

/// `key OWS "=" OWS value *( OWS ";" OWS property )`, its surrounding white
/// space already trimmed.
fn list_member(member: &str) -> bool {
    let mut parts = member.split(';');
    let pair = parts.next().unwrap_or_default();
    pair.split_once('=')
        .is_some_and(|(key, value)| key_value(key, value))
        && parts.all(|property| {
            let property = property.trim_matches(is_ows);
            match property.split_once('=') {
                Some((key, value)) => key_value(key, value),
                None => is_http_token(property),
            }
        })
}

/// `key OWS "=" OWS value`, split at its `=`.
fn key_value(key: &str, value: &str) -> bool {
    is_http_token(key.trim_end_matches(is_ows))
        && value.trim_matches(is_ows).bytes().all(baggage_octet)
}

/// US-ASCII but controls, white space, `"`, `,`, `;` and `\`.
fn baggage_octet(byte: u8) -> bool {
    matches!(byte, 0x21 | 0x23..=0x2B | 0x2D..=0x3A | 0x3C..=0x5B | 0x5D..=0x7E)
}

/// RFC 9110's optional white space.
fn is_ows(c: char) -> bool {
    c == ' ' || c == '\t'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_the_grammar_reads_is_kept_as_it_was_written() {
        for raw in [
            "region=eu",
            "region=eu,plan=pro",
            "region = eu , plan=pro",
            "userId=alice%40example.com;ttl=60;sensitive,serverNode=DF%2028",
            "token=a=b",
            "empty=",
            "k=v ; flag",
        ] {
            let kept = Baggage::parse(raw).unwrap_or_else(|refusal| panic!("{raw:?}: {refusal:?}"));
            assert_eq!(kept.as_str(), raw, "nothing is rewritten");
        }
    }

    #[test]
    fn a_list_the_grammar_refuses_is_malformed() {
        for raw in [
            "",
            "region",
            "=eu",
            "re gion=eu",
            "region=e u",
            "region=\"eu\"",
            "region=eu,",
            ",region=eu",
            "region=eu,,plan=pro",
            "region=é",
            "region=eu;=x",
            "region=eu;",
            "region=eu\\",
        ] {
            assert_eq!(
                Baggage::parse(raw),
                Err(BaggageRefusal::Malformed),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn a_list_past_what_every_platform_propagates_is_oversized() {
        let members = |count: usize| Vec::from_fn(count, |n| format!("k{n}=v")).join(",");
        assert!(Baggage::parse(&members(MAX_MEMBERS)).is_ok());
        assert_eq!(
            Baggage::parse(&members(MAX_MEMBERS + 1)),
            Err(BaggageRefusal::Oversized)
        );

        let at_most = format!("k={}", "v".repeat(MAX_BYTES - 2));
        assert_eq!(at_most.len(), MAX_BYTES);
        assert!(Baggage::parse(&at_most).is_ok());
        assert_eq!(
            Baggage::parse(&format!("{at_most}v")),
            Err(BaggageRefusal::Oversized)
        );
    }
}
