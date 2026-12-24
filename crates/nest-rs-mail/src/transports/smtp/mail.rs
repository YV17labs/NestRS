use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use lettre::Message;
use lettre::address::Envelope;
use lettre::message::SinglePart;
use lettre::message::header::{HeaderName, HeaderValue, Headers};

use crate::{MailDelivery, MailError, headers};

/// The most characters a line holds, its end left out (RFC 5322, 2.1.1).
const LINE_MAX: usize = 998;

/// The most bytes an encoded word holds: 60 characters of base64 between its marks, of
/// the 75 it may take (RFC 2047, 2).
const ENCODED: usize = 45;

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
        let mut headed = Message::builder()
            .from(delivery.from().header())
            .message_id(Some(delivery.message_id().to_string()))
            .date_now()
            .envelope(envelope.clone());
        for to in mail.to() {
            headed = headed.to(to.header());
        }
        for copied in mail.cc() {
            headed = headed.cc(copied.header());
        }
        for answered in mail.reply_to() {
            headed = headed.reply_to(answered.header());
        }
        let subject = std::iter::once(("Subject", mail.subject()));
        for (name, value) in subject.chain(mail.headers()) {
            headed = headed.raw_header(header(name, value).ok_or(UNWRITABLE)?);
        }
        #[expect(
            clippy::map_err_ignore,
            reason = "the builder's error may quote an address"
        )]
        let mut written = headed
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

/// The header `name`, its value as lettre writes it but where a reader would not read what
/// was written: a text that looks encoded, or one past the length of a line, is encoded whole.
fn header(name: &str, value: &str) -> Option<HeaderValue> {
    let named = HeaderName::new_from_ascii(name.to_owned()).ok()?;
    let written = HeaderValue::new(named.clone(), value.to_owned());
    let mut alone = Headers::new();
    alone.insert_raw(written.clone());
    let fits = alone.to_string().lines().all(|line| line.len() <= LINE_MAX);
    // Encoded, an identifier or a URL is none (RFC 2047, 5).
    if headers::is_keyed(name) || (fits && !headers::looks_encoded(value)) {
        return Some(written);
    }
    let mut encoded = String::new();
    let mut rest = value;
    while !rest.is_empty() {
        let (word, after) = rest.split_at(rest.floor_char_boundary(ENCODED));
        encoded.push_str("\r\n =?utf-8?b?");
        BASE64.encode_string(word, &mut encoded);
        encoded.push_str("?=");
        rest = after;
    }
    Some(HeaderValue::dangerous_new_pre_encoded(
        named,
        value.to_owned(),
        encoded,
    ))
}
