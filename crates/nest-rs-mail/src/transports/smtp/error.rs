use std::borrow::Cow;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::client_operation::TIMEOUT;
use nest_rs_core::operation_log::OTHER;

use crate::MailError;

/// Why an exchange with the mail server failed: the command and the code, never
/// the server's words, which repeat the address it refused.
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
    #[error(
        "the mail server offers neither AUTH OAUTHBEARER nor AUTH XOAUTH2, which a token is \
         sent with"
    )]
    NoTokenAuth,
    #[error("no token could be fetched to sign in with")]
    NoToken(#[source] Arc<MailError>),
    #[error("the token source did not answer within {within:?}")]
    TokenUnanswered { within: Duration },
    #[error("the mail server did not answer {step} within {within:?}")]
    Unanswered { step: Step, within: Duration },
    #[error("the connection to the mail server was lost at {step}: {kind}")]
    Lost { step: Step, kind: io::ErrorKind },
    #[error("the mail server's answer to {step} could not be read")]
    Unreadable { step: Step },
    #[error("the mail server answered {step} with {code}, an answer {step} does not take")]
    OutOfStep { step: Step, code: u16 },
    #[error("the mail server answered the message with {code} before its end")]
    Early { code: u16 },
    #[error("the mail server refused {step} with {refusal}")]
    Refused { step: Step, refusal: Refusal },
    /// Each recipient refused by its rank from 1, over the mail's `to`, its cc then
    /// its bcc, one address once: the rank finds it in the caller's own list.
    #[error("the mail server refused {}", ranked(.refused, *.of))]
    RefusedRecipients {
        refused: Vec<(usize, Refusal)>,
        of: usize,
    },
    #[error(
        "an address holds a character outside ASCII, and the mail server takes none: it does \
         not offer SMTPUTF8 and 8BITMIME"
    )]
    NonAscii,
    #[error("the mail is {size} bytes, more than the {limit} the mail server takes")]
    TooLarge { size: usize, limit: u64 },
}

fn ranked(refused: &[(usize, Refusal)], of: usize) -> String {
    let said: Vec<_> = refused
        .iter()
        .map(|(rank, refusal)| format!("recipient {rank} of {of} with {refusal}"))
        .collect();
    said.join(", ")
}

/// The refusal that answers for the mail: the first for good, else the first.
fn answering(refused: &[(usize, Refusal)]) -> Option<&Refusal> {
    let mut heard = refused.iter().map(|(_, refusal)| refusal);
    heard
        .clone()
        .find(|refusal| refusal.is_permanent())
        .or_else(|| heard.next())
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
    pub(super) fn new(code: u16, text: &str) -> Self {
        let enhanced = text
            .split_whitespace()
            .next()
            .filter(|word| is_enhanced(word, code / 100));
        Self {
            code,
            enhanced: enhanced.map(str::to_owned),
        }
    }

    /// Whether the server closes the connection with it, whatever it answers.
    pub(super) const fn closes(&self) -> bool {
        self.code == 421
    }

    /// Whether it says the credentials are wanting, which an operator mends: it is
    /// no word on the mail.
    const fn wants_sign_in(&self) -> bool {
        matches!(self.code, 530 | 534 | 535 | 538)
    }

    /// Whether the same mail would be refused again.
    const fn is_permanent(&self) -> bool {
        self.code >= 500 && !self.wants_sign_in()
    }

    /// What the mail it answers has become.
    fn verdict(&self) -> fn(SmtpError) -> MailError {
        if self.closes() || self.wants_sign_in() {
            MailError::unavailable
        } else if self.is_permanent() {
            MailError::permanent
        } else {
            MailError::transient
        }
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
    /// A message written whole, its answer awaited.
    End,
    Quit,
}

impl Step {
    /// Whether `code` answers it: another positive one answers some other command,
    /// and going on would hand the mail to whatever reads next.
    pub(super) const fn takes(self, code: u16) -> bool {
        match self {
            Self::Data => code / 100 == 3,
            Self::Auth => code / 100 == 2 || code == 334,
            _ => code / 100 == 2,
        }
    }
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
            Self::End => "the end of the message",
            Self::Quit => "QUIT",
        })
    }
}

impl SmtpError {
    /// The connection failing at `step`.
    pub(super) fn lost(step: Step, error: &io::Error) -> Self {
        Self::Lost {
            step,
            kind: error.kind(),
        }
    }

    /// This failure of the message's answer, awaited once the message was written
    /// whole: the server may have taken it.
    pub(super) fn past_the_end(self) -> Self {
        let step = Step::End;
        match self {
            Self::Lost { kind, .. } => Self::Lost { step, kind },
            Self::Unreadable { .. } => Self::Unreadable { step },
            Self::OutOfStep { code, .. } => Self::OutOfStep { step, code },
            // A refusal says the server took nothing.
            refused => refused,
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

    /// Whether the server refused for good what it was signed in to with.
    pub(super) const fn is_sign_in_refused(&self) -> bool {
        matches!(self, Self::Refused { step: Step::Auth, refusal } if refusal.code >= 500)
    }

    /// The class a failed send is recorded under: the server's code, a wait of
    /// the transport's own run out, else the conventions' `_OTHER`.
    pub(super) fn class(&self) -> Cow<'static, str> {
        let refusal = match self {
            Self::Refused { refusal, .. } => Some(refusal),
            Self::RefusedRecipients { refused, .. } => answering(refused),
            Self::Unanswered { .. } | Self::TokenUnanswered { .. } => {
                return Cow::Borrowed(TIMEOUT);
            }
            _ => None,
        };
        refusal.map_or(Cow::Borrowed(OTHER), |refusal| {
            Cow::Owned(refusal.code.to_string())
        })
    }
}

impl From<SmtpError> for MailError {
    fn from(error: SmtpError) -> Self {
        let verdict: fn(SmtpError) -> Self = match &error {
            SmtpError::NonAscii | SmtpError::TooLarge { .. } => Self::permanent,
            SmtpError::Refused {
                step: Step::Mail | Step::Rcpt | Step::Data | Step::Message,
                refusal,
            } => refusal.verdict(),
            SmtpError::RefusedRecipients { refused, .. } => {
                answering(refused).map_or(Self::unavailable, Refusal::verdict)
            }
            SmtpError::Lost {
                step: Step::End, ..
            }
            | SmtpError::Unreadable { step: Step::End }
            | SmtpError::OutOfStep {
                step: Step::End, ..
            } => Self::unconfirmed,
            // What fails while a session opens is the server's state or the
            // deployment's settings, never the mail.
            _ => Self::unavailable,
        };
        verdict(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_enhanced_code_is_three_numbers_of_the_reply_s_class() {
        for (code, text, shown) in [
            (550, "5.1.1 unknown", "550 5.1.1"),
            (450, "4.2.100", "450 4.2.100"),
            (571, "5.7.1 no", "571 5.7.1"),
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
