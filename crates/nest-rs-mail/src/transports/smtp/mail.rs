use std::time::SystemTime;

use lettre::Message;
use lettre::address::Envelope;
use lettre::message::SinglePart;

use crate::{MailDelivery, MailError, Mailbox};

/// A mail as the server takes it: the envelope it is told, and the one text whose
/// length is announced and which DATA hands over.
pub(super) struct SmtpMail {
    pub(super) envelope: Envelope,
    /// As RFC 5322 writes it, ended by CRLF.
    pub(super) written: Vec<u8>,
}

impl SmtpMail {
    pub(super) fn of(delivery: &MailDelivery) -> Result<Self, MailError> {
        const UNWRITABLE: MailError =
            MailError::invalid("message", "cannot be written as an RFC 5322 message");
        let mail = delivery.as_written();
        let recipients = delivery
            .message()
            .recipients()
            .into_iter()
            .map(|to| to.envelope().clone())
            .collect();
        #[expect(
            clippy::map_err_ignore,
            reason = "its one case is an envelope with no recipient"
        )]
        let envelope = Envelope::new(Some(delivery.return_path().envelope().clone()), recipients)
            .map_err(|_| UNWRITABLE)?;
        let mut message = Message::builder()
            .from(delivery.from().header())
            .to(mail.to().header())
            .subject(mail.subject())
            .message_id(Some(delivery.message_id().to_string()))
            .date_now()
            .envelope(envelope.clone());
        for copied in mail.cc() {
            message = message.cc(copied.header());
        }
        if let Some(reply_to) = mail.reply_to().map(Mailbox::header) {
            message = message.reply_to(reply_to);
        }
        #[expect(
            clippy::map_err_ignore,
            reason = "the builder's error may quote an address"
        )]
        let mut written = message
            .singlepart(SinglePart::plain(mail.text().to_owned()))
            .map_err(|_| UNWRITABLE)?
            .formatted();
        if !written.ends_with(b"\r\n") {
            written.extend_from_slice(b"\r\n");
        }
        if let Some(signer) = delivery.signer() {
            written = signer.signed(&written, SystemTime::now())?;
        }
        Ok(Self { envelope, written })
    }
}
