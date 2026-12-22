use std::fmt;
use std::io;
use std::time::Duration;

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
    #[error("the mail server refused {step} with {code}")]
    Refused { step: Step, code: u16 },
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
            Self::Quit => "QUIT",
        })
    }
}

impl SmtpError {
    /// What lettre's error at `step` was, read by kind.
    pub(super) fn at(step: Step, error: &lettre::transport::smtp::Error) -> Self {
        if let Some(code) = error.status() {
            return Self::Refused {
                step,
                code: code.into(),
            };
        }
        let lost = std::error::Error::source(error)
            .and_then(|source| source.downcast_ref::<io::Error>())
            .map(io::Error::kind);
        match lost {
            Some(kind) => Self::Lost { step, kind },
            None => Self::Unreadable { step },
        }
    }
}
