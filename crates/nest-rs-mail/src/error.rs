use std::convert::Infallible;
use std::error::Error;
use std::time::Duration;

/// Why a mail was not sent. No variant holds an address, a subject, a text or a
/// credential, so an error chain may be printed whole.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MailError {
    /// The mail holds what no mail can: a control character in its subject, an
    /// address that is none, a file nothing is stored of.
    #[error("the mail's {part} {reason}")]
    Invalid {
        /// The part refused: `address`, `attachment`, `header`, `html`, `in_reply_to`,
        /// `message`, `name`, `sender`, `subject`, `text`, `type` or `unsubscribe`, or an
        /// address its HTML writes, by its template and its line.
        part: &'static str,
        /// What the part does wrong, never its value.
        reason: &'static str,
    },
    /// The server refused the mail for good.
    #[error("the mail was refused, and sending it again would be refused too")]
    Permanent(#[source] Box<dyn Error + Send + Sync>),
    /// The server refused the mail for now.
    #[error("the mail was refused for now, and another attempt may be accepted")]
    Transient(#[source] Box<dyn Error + Send + Sync>),
    /// The server could not be used, so the mail did not leave.
    #[error("the mail did not leave: its server could not be used")]
    Unavailable(#[source] Box<dyn Error + Send + Sync>),
    /// A stored file the mail carries could not be read, so the mail did not leave.
    #[error("the mail did not leave: the storage holding a file it carries could not be used")]
    StorageUnavailable(#[source] Box<dyn Error + Send + Sync>),
    /// The mail was handed over whole and its answer never came: it may have left.
    #[error("the mail was handed over and its answer was lost: it may have left")]
    Unconfirmed(#[source] Box<dyn Error + Send + Sync>),
    /// The bound of the whole send, or of a check, ran out: the mail may have left.
    #[error("the mail was not accepted within {within:?}")]
    Unanswered {
        /// The bound that ran out.
        within: Duration,
    },
    /// The transport panicked; the panic is filed where it was caught.
    #[error("the mail transport panicked")]
    Panicked,
    /// The mail was stored by a newer release, in a format this one would send
    /// without a part of it.
    #[error("the mail was written by a newer release, which this one cannot read whole")]
    NewerFormat,
}

impl MailError {
    /// The server refused the mail for good, as a transport reports it.
    pub fn permanent(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Permanent(source.into())
    }

    /// The server refused the mail for now, as a transport reports it.
    pub fn transient(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Transient(source.into())
    }

    /// The server could not be used and the mail cannot have left, as a transport
    /// reports it.
    pub fn unavailable(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Unavailable(source.into())
    }

    /// The mail was handed over and no answer came, as a transport reports it.
    pub fn unconfirmed(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Unconfirmed(source.into())
    }

    pub(crate) const fn invalid(part: &'static str, reason: &'static str) -> Self {
        Self::Invalid { part, reason }
    }

    /// What to say of a value refused where another sentence names it.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Invalid { reason, .. } => (*reason).to_owned(),
            other => other.to_string(),
        }
    }

    /// The server cannot have taken the mail, which another may be asked to take.
    pub(crate) const fn is_untaken(&self) -> bool {
        matches!(self, Self::Transient(_) | Self::Unavailable(_))
    }

    /// The mail may have left, so no other server is asked.
    pub(crate) const fn may_have_left(&self) -> bool {
        matches!(
            self,
            Self::Unconfirmed(_) | Self::Unanswered { .. } | Self::Panicked
        )
    }

    /// Whether sending the same mail again would fail the same way.
    ///
    /// ```
    /// use nest_rs_mail::{MailError, Mailbox};
    ///
    /// let refused = "ada@acme.test, bob@acme.test".parse::<Mailbox>();
    /// assert!(refused.is_err_and(|error| error.is_permanent()));
    /// assert!(!MailError::NewerFormat.is_permanent());
    /// ```
    pub const fn is_permanent(&self) -> bool {
        match self {
            Self::Invalid { .. } | Self::Permanent(_) => true,
            Self::Transient(_)
            | Self::Unavailable(_)
            | Self::StorageUnavailable(_)
            | Self::Unconfirmed(_)
            | Self::Unanswered { .. }
            | Self::Panicked
            | Self::NewerFormat => false,
        }
    }
}

/// A [`Mailbox`](crate::Mailbox) given where an address is parsed cannot fail.
impl From<Infallible> for MailError {
    fn from(never: Infallible) -> Self {
        match never {}
    }
}

/// A mail refused for good is dead at once, and any other failure is tried again.
#[cfg(feature = "queue")]
impl From<MailError> for nest_rs_queue::JobError {
    fn from(error: MailError) -> Self {
        if error.is_permanent() {
            Self::abort(error)
        } else {
            Self::retry(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::Duration;

    use nest_rs_testing::printed;

    use super::*;

    #[test]
    fn a_failure_says_whether_sending_again_could_end_otherwise() {
        let refused = || io::Error::other("refused");
        for (error, permanent) in [
            (
                MailError::invalid("subject", "holds a control character"),
                true,
            ),
            (MailError::permanent(refused()), true),
            (MailError::transient(refused()), false),
            (MailError::unavailable(refused()), false),
            (MailError::StorageUnavailable(refused().into()), false),
            (MailError::unconfirmed(refused()), false),
            (
                MailError::Unanswered {
                    within: Duration::from_secs(15),
                },
                false,
            ),
            (MailError::Panicked, false),
            (MailError::NewerFormat, false),
        ] {
            assert_eq!(error.is_permanent(), permanent, "{error}");
            #[cfg(feature = "queue")]
            {
                let said = error.to_string();
                let job = nest_rs_queue::JobError::from(error);
                assert_eq!(job.retryable, !permanent, "{said}");
                assert_eq!(job.source.to_string(), said);
            }
        }
    }

    #[test]
    fn each_failure_keeps_its_sentence() {
        for (error, said) in [
            (
                MailError::invalid("text", "holds a NUL"),
                "the mail's text holds a NUL",
            ),
            (
                MailError::permanent(io::Error::other("why")),
                "the mail was refused, and sending it again would be refused too",
            ),
            (
                MailError::transient(io::Error::other("why")),
                "the mail was refused for now, and another attempt may be accepted",
            ),
            (
                MailError::unavailable(io::Error::other("why")),
                "the mail did not leave: its server could not be used",
            ),
            (
                MailError::StorageUnavailable("why".into()),
                "the mail did not leave: the storage holding a file it carries could not be used",
            ),
            (
                MailError::unconfirmed(io::Error::other("why")),
                "the mail was handed over and its answer was lost: it may have left",
            ),
            (
                MailError::Unanswered {
                    within: Duration::from_secs(15),
                },
                "the mail was not accepted within 15s",
            ),
            (MailError::Panicked, "the mail transport panicked"),
            (
                MailError::NewerFormat,
                "the mail was written by a newer release, which this one cannot read whole",
            ),
        ] {
            assert_eq!(error.to_string(), said);
        }
    }

    #[test]
    fn a_refusal_keeps_its_cause_in_its_chain() {
        let error = MailError::permanent(io::Error::other("the server said no"));
        assert!(printed(&error).contains("the server said no"));
    }
}
