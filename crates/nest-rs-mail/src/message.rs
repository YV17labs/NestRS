use std::fmt;

use serde::{Deserialize, Serialize};

use crate::mailbox::refuse_control;
use crate::{MailError, Mailbox};

/// The format this release writes and reads whole. A later one only adds keys
/// and raises it.
const FORMAT: u32 = 1;

/// The longest name a mail is stored under, in characters.
pub const NAME_MAX: usize = 128;

/// One mail, addressed and written, as `Mailer` sends it and as the queue stores
/// it.
///
/// A `#[mail]` struct's `to` builds it; the `with_` methods add who else reads
/// it, each taking an address as `to` does. Its subject holds no control
/// character, so no value written in it starts a header, and its text keeps its
/// line endings as LF. `Debug` prints the type that declared it and none of its
/// values.
///
/// Stored, it is a JSON object carrying its format, `v`: decoding runs every
/// refusal again and ignores a key it does not know, a later format adds keys
/// and raises `v`, and `Mailer` refuses a mail of a format it would send without
/// a part of it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "Stored")]
#[must_use = "a mail leaves once it is sent or pushed"]
pub struct MailMessage {
    v: u32,
    mail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<Mailbox>,
    to: Mailbox,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cc: Vec<Mailbox>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bcc: Vec<Mailbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_to: Option<Mailbox>,
    subject: String,
    text: String,
}

/// A mail as stored, before it is checked.
#[derive(Deserialize)]
struct Stored {
    v: u32,
    mail: String,
    from: Option<Mailbox>,
    to: Mailbox,
    #[serde(default)]
    cc: Vec<Mailbox>,
    #[serde(default)]
    bcc: Vec<Mailbox>,
    reply_to: Option<Mailbox>,
    subject: String,
    text: String,
}

/// The mail `name` declares, written to `address`.
pub fn addressed(
    name: &str,
    address: impl TryInto<Mailbox, Error: Into<MailError>>,
    subject: String,
    text: String,
) -> Result<MailMessage, MailError> {
    Stored {
        v: FORMAT,
        mail: name.to_owned(),
        from: None,
        to: address.try_into().map_err(Into::into)?,
        cc: Vec::new(),
        bcc: Vec::new(),
        reply_to: None,
        subject,
        text,
    }
    .try_into()
}

impl TryFrom<Stored> for MailMessage {
    type Error = MailError;

    fn try_from(stored: Stored) -> Result<Self, MailError> {
        let Stored {
            v,
            mail,
            from,
            to,
            cc,
            bcc,
            reply_to,
            subject,
            text,
        } = stored;
        let named = (1..=NAME_MAX).contains(&mail.chars().count())
            && mail.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !named {
            return Err(MailError::invalid(
                "type",
                "is not named by 1 to 128 letters, digits and `_`",
            ));
        }
        refuse_control("subject", &subject)?;
        if text.contains('\0') {
            return Err(MailError::invalid("text", "holds a NUL"));
        }
        let text = if text.contains('\r') {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text
        };
        Ok(Self {
            v,
            mail,
            from,
            to,
            cc,
            bcc,
            reply_to,
            subject,
            text,
        })
    }
}

impl MailMessage {
    /// This mail, a copy also going to `address`, named in its headers.
    pub fn with_cc(
        mut self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.cc.push(address.try_into().map_err(Into::into)?);
        Ok(self)
    }

    /// This mail, a copy also going to `address`, which no other recipient reads.
    pub fn with_bcc(
        mut self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.bcc.push(address.try_into().map_err(Into::into)?);
        Ok(self)
    }

    /// This mail, its answers going to `address`, the last one given.
    pub fn with_reply_to(
        mut self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.reply_to = Some(address.try_into().map_err(Into::into)?);
        Ok(self)
    }

    /// This mail, sent by `address` in place of the configured sender.
    pub fn with_from(
        mut self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.from = Some(address.try_into().map_err(Into::into)?);
        Ok(self)
    }

    /// The type that declared this mail, `WelcomeMail`.
    pub fn name(&self) -> &str {
        &self.mail
    }

    /// Who sends it, where it is not the configured sender.
    pub fn from(&self) -> Option<&Mailbox> {
        self.from.as_ref()
    }

    /// Who it is written to.
    pub fn to(&self) -> &Mailbox {
        &self.to
    }

    /// Who reads a copy, named in its headers.
    pub fn cc(&self) -> &[Mailbox] {
        &self.cc
    }

    /// Who reads a copy no other recipient is told of.
    pub fn bcc(&self) -> &[Mailbox] {
        &self.bcc
    }

    /// Where its answers go, when not to the sender.
    pub fn reply_to(&self) -> Option<&Mailbox> {
        self.reply_to.as_ref()
    }

    /// Its subject.
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// Its text, line endings as LF.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether a newer release wrote it, with parts this one does not read.
    pub(crate) const fn is_newer(&self) -> bool {
        self.v > FORMAT
    }

    /// Everyone it reaches, each address once.
    pub(crate) fn recipients(&self) -> Vec<&Mailbox> {
        let mut recipients: Vec<&Mailbox> = Vec::with_capacity(1 + self.cc.len() + self.bcc.len());
        for mailbox in std::iter::once(&self.to).chain(&self.cc).chain(&self.bcc) {
            if !recipients
                .iter()
                .any(|known| known.address() == mailbox.address())
            {
                recipients.push(mailbox);
            }
        }
        recipients
    }
}

impl fmt::Debug for MailMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailMessage")
            .field("mail", &self.mail)
            .finish_non_exhaustive()
    }
}

/// The queue every pushed mail rides.
///
/// ```
/// use std::sync::Arc;
/// use nest_rs_core::injectable;
/// use nest_rs_mail::{MailError, MailQueue, mail};
/// use nest_rs_queue::{Jobs, QueueError};
///
/// #[mail(subject = "Your invoice {number}", text = "It is due in thirty days.")]
/// pub struct InvoiceMail {
///     pub number: u32,
/// }
///
/// #[derive(Debug, thiserror::Error)]
/// pub enum IssueError {
///     #[error("the invoice's mail could not be written")]
///     Mail(#[from] MailError),
///     #[error("the invoice's mail could not be queued")]
///     Queue(#[from] QueueError),
/// }
///
/// #[injectable]
/// pub struct InvoicesService {
///     #[inject]
///     jobs: Arc<Jobs>,
/// }
///
/// impl InvoicesService {
///     /// In a transaction, the mail leaves once it commits, and never otherwise.
///     pub async fn issue(&self, email: &str, number: u32) -> Result<(), IssueError> {
///         let mail = InvoiceMail { number }.to(email)?;
///         self.jobs.push(MailQueue, mail).await?;
///         Ok(())
///     }
/// }
/// ```
#[cfg(feature = "queue")]
#[nest_rs_queue::queue(name = "nestrs_mail", job = MailMessage)]
pub struct MailQueue;

#[cfg(test)]
mod tests {
    use nest_rs_testing::printed;
    use serde_json::json;

    use super::*;

    fn mailbox(input: &str) -> Mailbox {
        input
            .parse()
            .unwrap_or_else(|error| panic!("{input}: {error}"))
    }

    fn message(subject: &str, text: &str) -> Result<MailMessage, MailError> {
        addressed(
            "WelcomeMail",
            mailbox("Ada <ada@acme.test>"),
            subject.to_owned(),
            text.to_owned(),
        )
    }

    #[test]
    fn a_control_character_in_the_subject_and_a_nul_in_the_text_are_refused() {
        for subject in [
            "Hello\r\nBcc: eve@evil.test",
            "Hello\n",
            "Hello\0",
            "Hello\t",
        ] {
            let error = message(subject, "text").expect_err(subject);
            assert_eq!(
                error.to_string(),
                "the mail's subject holds a control character"
            );
            assert!(!printed(&error).contains("eve"));
        }
        let error = message("Hello", "se\0cret").expect_err("a NUL");
        assert_eq!(error.to_string(), "the mail's text holds a NUL");
    }

    #[test]
    fn the_text_keeps_its_line_endings_as_lf() {
        let kept = message("Hello", "one\r\ntwo\rthree\nfour").expect("a mail");
        assert_eq!(kept.text(), "one\ntwo\nthree\nfour");
    }

    #[test]
    fn a_mail_is_named_by_a_rust_type() {
        for name in [
            "",
            "Welcome Mail",
            "a\nb",
            "Order\u{b7}Mail",
            &"a".repeat(129),
        ] {
            let error = addressed(name, mailbox("ada@acme.test"), String::new(), String::new())
                .expect_err(name);
            assert_eq!(
                error.to_string(),
                "the mail's type is not named by 1 to 128 letters, digits and `_`"
            );
        }
    }

    #[test]
    fn copies_accumulate_and_the_sender_and_the_reply_address_are_one() {
        let mail = message("Hello", "text")
            .and_then(|mail| mail.with_cc("bob@acme.test"))
            .and_then(|mail| mail.with_cc(mailbox("cat@acme.test")))
            .and_then(|mail| mail.with_bcc(String::from("dan@acme.test")))
            .and_then(|mail| mail.with_reply_to("help@acme.test"))
            .and_then(|mail| mail.with_from("Acme <no-reply@acme.test>"))
            .unwrap_or_else(|error| panic!("{error}"));
        let addresses = |list: &[Mailbox]| {
            list.iter()
                .map(|m| m.address().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(mail.name(), "WelcomeMail");
        assert_eq!(mail.to().address(), "ada@acme.test");
        assert_eq!(addresses(mail.cc()), ["bob@acme.test", "cat@acme.test"]);
        assert_eq!(addresses(mail.bcc()), ["dan@acme.test"]);
        assert_eq!(
            mail.reply_to().map(Mailbox::address),
            Some("help@acme.test")
        );
        assert_eq!(mail.from().and_then(Mailbox::name), Some("Acme"));

        message("Hello", "text")
            .and_then(|mail| mail.with_cc("bob@acme.test\r\nBcc: eve@evil.test"))
            .expect_err("an injected header");
    }

    #[test]
    fn a_stored_mail_is_read_back_whole() {
        let mail = message("Héllo", "one\r\ntwo")
            .and_then(|mail| mail.with_bcc("dan@acme.test"))
            .expect("a mail");
        let stored = serde_json::to_value(&mail).expect("written");
        assert_eq!(
            stored,
            json!({
                "v": 1,
                "mail": "WelcomeMail",
                "to": { "address": "ada@acme.test", "name": "Ada" },
                "bcc": [{ "address": "dan@acme.test" }],
                "subject": "Héllo",
                "text": "one\ntwo",
            })
        );
        let read: MailMessage = serde_json::from_value(stored).expect("read back");
        assert_eq!((read.subject(), read.text()), ("Héllo", "one\ntwo"));
        assert_eq!(read.bcc(), mail.bcc());
    }

    #[test]
    fn decoding_runs_every_refusal_again_and_keeps_a_newer_format() {
        let stored = |changed: serde_json::Value| {
            let mut stored = json!({
                "v": 1, "mail": "WelcomeMail", "to": { "address": "ada@acme.test" },
                "subject": "Hello", "text": "text",
            });
            for (key, value) in changed.as_object().expect("an object") {
                stored[key] = value.clone();
            }
            serde_json::from_value::<MailMessage>(stored)
        };
        for refused in [
            json!({ "subject": "Hello\r\nBcc: eve@evil.test" }),
            json!({ "text": "a\0b" }),
            json!({ "mail": "a b" }),
            json!({ "to": { "address": "ada@acme.test\n" } }),
            json!({ "cc": [{ "address": "ada" }] }),
        ] {
            stored(refused.clone()).expect_err(&refused.to_string());
        }
        let odd = stored(json!({ "color": "blue" })).expect("an unknown key is ignored");
        assert_eq!(odd.subject(), "Hello");
        let newer = stored(json!({ "v": 2, "html": "<p>" })).expect("a newer format decodes");
        assert_eq!(serde_json::to_value(newer).expect("written")["v"], 2);
    }

    #[test]
    fn debug_prints_the_mail_s_type_and_none_of_its_values() {
        let mail = message("Subject-marked", "text-marked")
            .and_then(|mail| mail.with_cc("Bob <bob@acme.test>"))
            .expect("a mail");
        let printed = format!("{mail:?} {mail:#?}");
        assert!(printed.contains("WelcomeMail"), "{printed}");
        for marked in ["marked", "Ada", "ada@", "Bob", "acme"] {
            assert!(!printed.contains(marked), "{printed}");
        }
    }
}
