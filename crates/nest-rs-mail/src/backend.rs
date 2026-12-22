//! [`Backend`] — the transport `<PREFIX>_MAIL__URL` names, read off its scheme.

use std::fmt;

/// The transport a URL names, parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    /// `memory:///`: every mail accepted and none sent, for development and
    /// tests.
    Memory,
}

/// Why a URL names no transport, a sentence that never quotes the URL, whose
/// userinfo may hold a credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unsendable {
    /// No URL, or one of another scheme.
    NoServer,
    /// `memory://` with anything after it.
    MemoryPart,
}

impl fmt::Display for Unsendable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoServer => {
                "names no mail server: write `smtps://<host>` or `smtp://<host>`, or \
                 `memory:///` in development"
            }
            Self::MemoryPart => "names something after `memory:///`, which takes nothing: drop it",
        })
    }
}

impl Backend {
    /// The transport `url` names, or why it names none.
    pub(crate) fn parse(url: &str) -> Result<Self, Unsendable> {
        #[expect(
            clippy::map_err_ignore,
            reason = "the parser's error may quote the URL, whose userinfo may hold a credential"
        )]
        let parsed = url::Url::parse(url.trim()).map_err(|_| Unsendable::NoServer)?;
        match parsed.scheme() {
            "memory" if parsed.as_str() == "memory:///" => Ok(Self::Memory),
            "memory" => Err(Unsendable::MemoryPart),
            _ => Err(Unsendable::NoServer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_names_its_transport_or_is_refused_without_being_quoted() {
        assert_eq!(Backend::parse(" memory:/// "), Ok(Backend::Memory));
        for (url, why) in [
            ("s3cr3t", Unsendable::NoServer),
            ("https://ada:s3cr3t@mail.test", Unsendable::NoServer),
            ("memory://s3cr3t", Unsendable::MemoryPart),
            ("memory:///s3cr3t", Unsendable::MemoryPart),
            ("memory:///?s3cr3t", Unsendable::MemoryPart),
        ] {
            let refused = Backend::parse(url).expect_err(url);
            assert_eq!(refused, why, "{url}");
            assert!(!refused.to_string().contains("s3cr3t"), "{refused}");
        }
    }
}
