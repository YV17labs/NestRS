use std::borrow::Cow;
use std::error::Error as _;
use std::fmt;
use std::io;
use std::time::Duration;

use lettre::transport::smtp::response::Response;
use nest_rs_core::client_operation::TIMEOUT;
use nest_rs_core::operation_log::OTHER;

use crate::MailError;

/// Why an exchange with the mail server failed: the command and the code, never
/// the server's words, which repeat the address it refused. It holds no error of
/// lettre's, whose own sentence quotes them.
#[derive(Debug, thiserror::Error)]
pub(super) enum SmtpError {
    #[error("the mail server could not be reached")]
    Unreachable(#[source] io::Error),
    #[error("the TLS handshake failed: {remedy}")]
    Handshake {
        remedy: String,
        #[source]
        error: io::Error,
    },
    #[error(
        "the mail server offers no STARTTLS, which `smtp://` requires: name it `smtps://` where \
         it speaks TLS from the first byte, or write `?tls=none` where it speaks none"
    )]
    NoStartTls,
    #[error(
        "the mail server sent bytes after its answer to STARTTLS, in clear: the connection is \
         dropped"
    )]
    Injected,
    #[error(
        "the mail server offers neither AUTH PLAIN nor AUTH LOGIN, which the credentials are \
         sent with"
    )]
    NoAuth,
    #[error("the mail server did not answer {step} within {within:?}")]
    Unanswered { step: Step, within: Duration },
    #[error("the connection to the mail server was lost at {step}: {kind}")]
    Lost { step: Step, kind: io::ErrorKind },
    #[error("the mail server's answer to {step} could not be read")]
    Unreadable { step: Step },
    #[error("the mail server answered {step} with {code}, an answer {step} does not take")]
    OutOfStep { step: Step, code: u16 },
    #[error("the mail server refused {step} with {refusal}")]
    Refused { step: Step, refusal: Refusal },
    #[error("the mail server refused {refused} of {of} recipients: {refusal}")]
    Recipients {
        refused: usize,
        of: usize,
        /// The first refusal for good, else the first.
        refusal: Refusal,
    },
    #[error(
        "an address holds a character outside ASCII, and the mail server takes none: it does \
         not offer SMTPUTF8 and 8BITMIME"
    )]
    NonAscii,
}

/// A server's refusal: its reply code, and its enhanced one where it gave one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Refusal {
    code: u16,
    /// RFC 3463's, three numbers of the reply's own class: `5.1.1`.
    enhanced: Option<String>,
}

impl Refusal {
    /// `text` is what the server wrote after the code: its first word alone is
    /// read, and kept as a code or not at all.
    fn new(code: u16, text: &str) -> Self {
        let enhanced = text
            .split_whitespace()
            .next()
            .filter(|word| is_enhanced(word, code / 100));
        Self {
            code,
            enhanced: enhanced.map(str::to_owned),
        }
    }

    pub(super) fn of(reply: &Response) -> Self {
        Self::new(reply.code().into(), reply.first_line().unwrap_or_default())
    }

    /// Whether the same mail would be refused again: a 5yz, but for the four
    /// that say the credentials are wanting, which an operator mends.
    pub(super) const fn is_permanent(&self) -> bool {
        self.code >= 500 && !matches!(self.code, 530 | 534 | 535 | 538)
    }

    /// Whether the server closes the connection with it, whatever it answers.
    pub(super) const fn closes(&self) -> bool {
        self.code == 421
    }
}

fn is_enhanced(word: &str, class: u16) -> bool {
    let mut numbers = word.split('.');
    numbers
        .next()
        .is_some_and(|first| first == class.to_string())
        && numbers.clone().count() == 2
        && numbers.all(|number| {
            (1..=3).contains(&number.len()) && number.bytes().all(|digit| digit.is_ascii_digit())
        })
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code)?;
        match &self.enhanced {
            Some(enhanced) => write!(f, " {enhanced}"),
            None => Ok(()),
        }
    }
}

/// What was asked of the server, as RFC 5321 names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Connection,
    Handshake,
    Ehlo,
    StartTls,
    Auth,
    Mail,
    Rcpt,
    Data,
    Message,
    Reset,
    Quit,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Connection => "the connection",
            Self::Handshake => "the TLS handshake",
            Self::Ehlo => "EHLO",
            Self::StartTls => "STARTTLS",
            Self::Auth => "AUTH",
            Self::Mail => "MAIL",
            Self::Rcpt => "RCPT",
            Self::Data => "DATA",
            Self::Message => "the message",
            Self::Reset => "RSET",
            Self::Quit => "QUIT",
        })
    }
}

impl SmtpError {
    /// What lettre's error at `step` was, read by kind.
    pub(super) fn at(step: Step, error: &lettre::transport::smtp::Error) -> Self {
        if let Some(code) = error.status() {
            // lettre keeps the words of a refusal as the source of its error.
            let words = error.source().map(ToString::to_string).unwrap_or_default();
            return Self::Refused {
                step,
                refusal: Refusal::new(code.into(), &words),
            };
        }
        let lost = error
            .source()
            .and_then(|source| source.downcast_ref::<io::Error>())
            .map(io::Error::kind);
        match lost {
            Some(kind) => Self::Lost { step, kind },
            None => Self::Unreadable { step },
        }
    }

    /// Whether the server gave the connection up before it took anything of the
    /// mail, as one does to a connection left idle.
    pub(super) const fn is_given_up(&self) -> bool {
        match self {
            Self::Lost {
                step: Step::Mail, ..
            } => true,
            Self::Refused {
                step: Step::Mail,
                refusal,
            } => refusal.closes(),
            _ => false,
        }
    }

    /// The class a failed send is recorded under: the server's code, a wait of
    /// the transport's own run out, else the conventions' `_OTHER`.
    pub(super) fn class(&self) -> Cow<'static, str> {
        match self {
            Self::Refused { refusal, .. } | Self::Recipients { refusal, .. } => {
                Cow::Owned(refusal.code.to_string())
            }
            Self::Unanswered { .. } => Cow::Borrowed(TIMEOUT),
            _ => Cow::Borrowed(OTHER),
        }
    }

    /// Whether the same mail would be refused again. What fails while a session
    /// opens is the server's state or the deployment's settings, never the mail.
    fn is_permanent(&self) -> bool {
        match self {
            Self::NonAscii => true,
            Self::Recipients { refusal, .. }
            | Self::Refused {
                step: Step::Mail | Step::Data | Step::Message,
                refusal,
            } => refusal.is_permanent(),
            _ => false,
        }
    }
}

impl From<SmtpError> for MailError {
    fn from(error: SmtpError) -> Self {
        if error.is_permanent() {
            Self::permanent(error)
        } else {
            Self::transient(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// lettre reads no second digit past five: a reply code RFC 5321 does not name,
    /// `571`, is an answer it cannot read, so it drops the connection and is tried
    /// again. The day it reads one, that refusal is permanent as its class says.
    #[test]
    fn lettre_reads_no_code_whose_second_digit_is_past_five() {
        "571 no\r\n".parse::<Response>().expect_err("unread");
        "551 no\r\n".parse::<Response>().expect("read");
    }

    #[test]
    fn an_enhanced_code_is_three_numbers_of_the_reply_s_class() {
        for (code, text, shown) in [
            (550, "5.1.1 unknown", "550 5.1.1"),
            (450, "4.2.100", "450 4.2.100"),
            (550, "4.1.1 unknown", "550"),
            (550, "5.1 unknown", "550"),
            (550, "5.1.1.1 unknown", "550"),
            (550, "5.1.1000 unknown", "550"),
            (550, "5.1.ada unknown", "550"),
            (550, "", "550"),
        ] {
            assert_eq!(Refusal::new(code, text).to_string(), shown, "{text}");
        }
    }
}
