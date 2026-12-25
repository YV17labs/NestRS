use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use lettre::Message;
use lettre::address::Envelope;
use lettre::message::header::{
    ContentTransferEncoding, ContentType, HeaderName, HeaderValue, Headers,
};
use lettre::message::{Attachment, Body, MessageBuilder, MultiPart, SinglePart};

use crate::{MailAttachment, MailDelivery, MailError, MailMessage, headers};

/// The most characters a line holds, its end left out (RFC 5322, 2.1.1).
const LINE_MAX: usize = 998;

/// The most bytes an encoded word holds: 60 characters of base64 between its marks, of
/// the 75 it may take (RFC 2047, 2).
const ENCODED: usize = 45;

/// A mail as the server takes it: the envelope it is told, and the one text whose
/// length is announced and which DATA hands over.
pub(in crate::transports) struct SmtpMail {
    pub(super) envelope: Envelope,
    /// As RFC 5322 writes it, ended by CRLF.
    pub(in crate::transports) written: Vec<u8>,
}

impl SmtpMail {
    pub(in crate::transports) fn of(delivery: &MailDelivery) -> Result<Self, MailError> {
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
        let mut written = message(headed, mail).ok_or(UNWRITABLE)?.formatted();
        if !written.ends_with(b"\r\n") {
            written.extend_from_slice(b"\r\n");
        }
        if let Some(signer) = delivery.signer() {
            written = signer.signed(&written, SystemTime::now())?;
        }
        Ok(Self { envelope, written })
    }
}

/// `mail` under the headers `headed` opens: what it says, alone or followed by its files.
fn message(headed: MessageBuilder, mail: &MailMessage) -> Option<Message> {
    let text = SinglePart::plain(mail.text().to_owned());
    let files = mail.attachments();
    let asking = files.iter().position(|file| file.calendar().is_some());
    // The same mail said again, each time better: a reader shows the last it can (RFC 2046,
    // 5.1.4).
    let mut again = MultiPart::alternative().singlepart(text.clone());
    if let Some(html) = mail.html() {
        let html = SinglePart::html(html.to_owned());
        again = match mail.images() {
            [] => again.singlepart(html),
            images => again.multipart(shown(html, images)?),
        };
    }
    if let Some(at) = asking {
        again = again.singlepart(calendar(&files[at])?);
    }
    let said = (mail.html().is_some() || asking.is_some()).then_some(again);
    let mut whole = match (said, files) {
        (None, []) => return headed.singlepart(text).ok(),
        (Some(said), []) => return headed.multipart(said).ok(),
        (None, _) => MultiPart::mixed().singlepart(text),
        (Some(said), _) => MultiPart::mixed().multipart(said),
    };
    for (at, attachment) in files.iter().enumerate() {
        // Said to be a calendar again, it would ask twice.
        let kind = match asking {
            Some(shown) if shown == at => "application/ics",
            _ => attachment.content_type(),
        };
        let file = Attachment::new(attachment.name().to_owned());
        whole = whole.singlepart(held(file, attachment, kind)?);
    }
    headed.multipart(whole).ok()
}

/// `html` with the `images` it shows (RFC 2387).
fn shown(html: SinglePart, images: &[MailAttachment]) -> Option<MultiPart> {
    let mut shown = MultiPart::related().singlepart(html);
    // The type of what is read first, which lettre leaves unsaid (3.1).
    let kind = shown.headers().get_raw("Content-Type")?;
    let kind = ContentType::parse(&format!("{kind}; type=\"text/html\"")).ok()?;
    shown.headers_mut().set(kind);
    for image in images {
        let (named, name) = (image.content_id()?.to_owned(), image.name().to_owned());
        let inline = Attachment::new_inline_with_name(named, name);
        shown = shown.singlepart(held(inline, image, image.content_type())?);
    }
    Some(shown)
}

/// The calendar `invitation` holds, which a reader able to answer it shows in the place of
/// what the mail says (RFC 6047, 2.4).
fn calendar(invitation: &MailAttachment) -> Option<SinglePart> {
    let kind = ContentType::parse(invitation.content_type()).ok()?;
    let calendar = invitation.calendar()?.to_owned();
    Some(SinglePart::builder().header(kind).body(calendar))
}

/// What `file` holds as a part of its own, said to be of `kind`, in base64 whatever it is:
/// the one encoding no relay rewrites on the way (RFC 2049, 3).
fn held(part: Attachment, file: &MailAttachment, kind: &str) -> Option<SinglePart> {
    let kind = ContentType::parse(kind).ok()?;
    let content = file.content()?.to_vec();
    let content = Body::new_with_encoding(content, ContentTransferEncoding::Base64).ok()?;
    Some(part.body(content, kind))
}

/// The header `name`: its value as written where it is ASCII, holds no `=?` and fits its
/// lines, and encoded whole otherwise. Lettre encodes word by word, and a reader drops the
/// spaces between two encoded words (RFC 2047, 6.2).
fn header(name: &str, value: &str) -> Option<HeaderValue> {
    let named = HeaderName::new_from_ascii(name.to_owned()).ok()?;
    let written = HeaderValue::new(named.clone(), value.to_owned());
    let mut alone = Headers::new();
    alone.insert_raw(written.clone());
    let fits = alone.to_string().lines().all(|line| line.len() <= LINE_MAX);
    // Encoded, an identifier or a URL is none (RFC 2047, 5).
    if headers::is_keyed(name) || (fits && value.is_ascii() && !value.contains("=?")) {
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
