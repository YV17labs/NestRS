use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use aws_lc_rs::digest::{SHA256, digest};
use lettre::message::header::ContentType;
use nest_rs_core::__private::media_type;
use serde::{Deserialize, Serialize};

use crate::MailError;
use crate::headers::{WORD_MAX, looks_encoded};
use crate::mailbox::refuse_control;

/// The most bytes a file's name takes, as a file system bounds it.
const NAME_MAX: usize = 255;

/// A file a mail carries: what its reader saves it as, its type and what it holds, which
/// is written here or read from the storage when the mail leaves.
///
/// A field of a `#[mail]` holding one attaches it, or shows it where its template names it in
/// an `<img>`, and so does an `Option` or a `Vec` of them. Its type is read off its name's extension unless
/// [`with_content_type`](Self::with_content_type) says it. `Debug` prints nothing of it.
///
/// ```
/// use nest_rs_mail::{MailAttachment, mail};
///
/// #[mail(subject = "Invoice {number}", text = "It is due in thirty days.")]
/// pub struct InvoiceMail {
///     pub number: u32,
///     pub invoice: MailAttachment,
/// }
///
/// let pdf: Vec<u8> = b"%PDF-1.7".to_vec();
/// let mail = InvoiceMail {
///     number: 42,
///     invoice: MailAttachment::new("invoice-42.pdf", pdf),
/// };
/// let mail = mail.to("ada@acme.test")?;
/// assert_eq!(mail.attachments()[0].content_type(), "application/pdf");
/// # Ok::<(), nest_rs_mail::MailError>(())
/// ```
#[derive(Clone, Serialize, Deserialize)]
pub struct MailAttachment {
    name: String,
    #[serde(rename = "type")]
    content_type: String,
    /// What the mail's HTML names it by, where it shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content_id: Option<String>,
    #[serde(flatten)]
    held: Held,
}

/// What a file holds, or where it is.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Held {
    #[serde(with = "base64")]
    Content(Arc<Vec<u8>>),
    Key(String),
    Calendar(String),
}

impl MailAttachment {
    /// The file `name`, holding `content`: a `Vec<u8>`, `Bytes`, a `String` or what
    /// `include_bytes!` reads.
    pub fn new(name: impl Into<String>, content: impl Into<Vec<u8>>) -> Self {
        Self::held(name.into(), Held::Content(Arc::new(content.into())))
    }

    /// The file `name`, whose content the storage holds at `key`: the mail carries the key
    /// alone, and what is stored there when it leaves.
    ///
    /// Whoever sends the mail reads it, the worker for a queued one, with the storage its
    /// app imports. A `key` nothing is stored at fails the mail for good, and one taken
    /// from a caller is first checked to be theirs.
    pub fn stored(name: impl Into<String>, key: impl Into<String>) -> Self {
        Self::held(name.into(), Held::Key(key.into()))
    }

    /// The invitation `calendar` writes, which a reader able to answer it shows in the place
    /// of the mail's text, and which every other finds among its files as `invite.ics`.
    ///
    /// Its `METHOD` says what it asks, `REQUEST` or `CANCEL`, and a calendar without one is
    /// refused (RFC 5546, 1.4). One somebody else wrote is attached by [`new`](Self::new):
    /// shown, it would speak for the app.
    pub fn invitation(calendar: impl Into<String>) -> Self {
        let calendar = calendar.into();
        let method = method(&calendar).unwrap_or_default();
        Self {
            name: "invite.ics".to_owned(),
            content_type: format!("text/calendar; method={method}; charset=utf-8"),
            content_id: None,
            held: Held::Calendar(calendar),
        }
    }

    fn held(name: String, held: Held) -> Self {
        Self {
            content_type: media_type(&name).to_owned(),
            name,
            content_id: None,
            held,
        }
    }

    /// This file, said to be of `content_type`, `image/webp`, whatever its name ends with.
    pub fn with_content_type(self, content_type: impl Into<String>) -> Self {
        Self {
            content_type: content_type.into(),
            ..self
        }
    }

    /// What its reader saves it as.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its media type, its parameters included.
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// What its mail's HTML names it by after `cid:`, where it shows it: the `Content-ID`
    /// a transport sends it under (RFC 2392).
    pub fn content_id(&self) -> Option<&str> {
        self.content_id.as_deref()
    }

    /// What it holds: `None` for a stored file, until its mail is handed to a transport.
    pub fn content(&self) -> Option<&[u8]> {
        match &self.held {
            Held::Content(content) => Some(content),
            Held::Calendar(calendar) => Some(calendar.as_bytes()),
            Held::Key(_) => None,
        }
    }

    /// Where it is stored, until it is read.
    pub fn key(&self) -> Option<&str> {
        match &self.held {
            Held::Content(_) | Held::Calendar(_) => None,
            Held::Key(key) => Some(key),
        }
    }

    /// The calendar it holds, where it is an invitation.
    pub(crate) fn calendar(&self) -> Option<&str> {
        match &self.held {
            Held::Calendar(calendar) => Some(calendar),
            Held::Content(_) | Held::Key(_) => None,
        }
    }

    /// The type of the image it is, or why no mail shows it: a stored one, not read yet, is
    /// what its name says.
    pub(crate) fn image_type(&self) -> Result<&str, &'static str> {
        match (self.content(), self.content_type()) {
            (Some(content), _) => image_type(content),
            (None, named @ ("image/png" | "image/jpeg" | "image/gif")) => Ok(named),
            (None, _) => Err(
                "leads to a stored file whose type is no PNG, JPEG or GIF, which every client \
                 shows",
            ),
        }
    }

    /// This file as an image of `content_type` its mail shows, named for good by what it
    /// holds, or by where it is stored (RFC 2392).
    pub(crate) fn shown(&self, content_type: &str) -> Self {
        let held = match &self.held {
            Held::Content(content) => content.as_slice(),
            Held::Key(text) | Held::Calendar(text) => text.as_bytes(),
        };
        let digest = digest(&SHA256, held);
        let named: String = digest.as_ref()[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Self {
            content_id: Some(format!("{named}@image")),
            content_type: content_type.to_owned(),
            ..self.clone()
        }
    }

    /// Hold `content`, read at its key.
    pub(crate) fn hold(&mut self, content: Vec<u8>) {
        self.held = Held::Content(Arc::new(content));
    }

    /// Refuse a name or a type no mail holds, or one a reader would be fooled by.
    pub(crate) fn check(&self) -> Result<(), MailError> {
        const PART: &str = "attachment";
        refuse_control(PART, &self.name)?;
        refuse_control(PART, self.content_id().unwrap_or_default())?;
        if self.name.len() > NAME_MAX
            || self.name.contains(['/', '\\'])
            || matches!(self.name.trim(), "" | "." | "..")
        {
            return Err(MailError::invalid(
                PART,
                "is not named as a file is: 1 to 255 bytes without a `/` or a `\\`, and neither \
                 blank, `.` nor `..`",
            ));
        }
        // Unicode's `Bidi_Control`: they show `gpj.exe` as `exe.jpg` (UAX #9, 2). And some
        // readers decode a file's name, though none should (RFC 2047, 5).
        let turns = |c| {
            matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        };
        if self.name.contains(turns) || looks_encoded(&self.name) {
            return Err(MailError::invalid(
                PART,
                "is named so that a reader sees another name: it holds an encoded word or a \
                 character turning text around",
            ));
        }
        if self.calendar().is_some_and(|it| method(it).is_none()) {
            return Err(MailError::invalid(
                PART,
                "is an invitation whose calendar says no `METHOD`",
            ));
        }
        let kind = self.content_type.to_ascii_lowercase();
        // A part of a mail, or a whole one, is no file: neither takes base64 (RFC 2046,
        // 5.1 and 5.2.1).
        let composite = kind.starts_with("multipart/") || kind.starts_with("message/");
        let writable = kind.len() <= WORD_MAX && kind.is_ascii() && !kind.contains('*');
        // Some readers save the file under it, and nothing checked it.
        let renames = kind.split(';').skip(1).any(|parameter| {
            let name = parameter.split('=').next().unwrap_or_default();
            matches!(name.trim(), "name" | "filename")
        });
        if composite || renames || !writable || ContentType::parse(&kind).is_err() {
            return Err(MailError::invalid(
                PART,
                "has no type a file is: write one as `application/pdf`",
            ));
        }
        Ok(())
    }
}

/// The type of the image `content` is, or why no mail shows it: every large client shows
/// three (caniemail.com), each told by the bytes it opens with.
fn image_type(content: &[u8]) -> Result<&'static str, &'static str> {
    match content {
        [0x89, b'P', b'N', b'G', ..] => Ok("image/png"),
        [0xff, 0xd8, 0xff, ..] => Ok("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Ok("image/gif"),
        [] => Err("leads to an empty file: every client shows a PNG, a JPEG or a GIF alone"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Err("leads to a WebP: every client shows a PNG, a JPEG or a GIF alone"),
        [b'<', ..] => {
            Err("leads to an SVG, or another text: every client shows a PNG, a JPEG or a GIF alone")
        }
        _ => Err("leads to no such image: every client shows a PNG, a JPEG or a GIF alone"),
    }
}

/// What `calendar` asks of its reader, `REQUEST` or `CANCEL` (RFC 5545, 3.7.2).
fn method(calendar: &str) -> Option<&str> {
    calendar.lines().find_map(|line| {
        let (property, method) = line.split_once(':')?;
        let is_a_token = !method.is_empty()
            && method
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        (property.eq_ignore_ascii_case("METHOD") && is_a_token).then_some(method)
    })
}

impl fmt::Debug for MailAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailAttachment").finish_non_exhaustive()
    }
}

/// What a field the mail writes nowhere holds: the files it carries.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no file a mail carries, and nothing the mail says writes this field",
    note = "write the field in the mail's template, or in a key, `text = \"{{field}}\"`, or make it \
            a `MailAttachment`, or an `Option` or a `Vec` of them"
)]
pub trait MailFiles {
    /// Each file, in order.
    fn files(&self) -> &[MailAttachment];
}

impl MailFiles for MailAttachment {
    fn files(&self) -> &[MailAttachment] {
        std::slice::from_ref(self)
    }
}

impl MailFiles for Option<MailAttachment> {
    fn files(&self) -> &[MailAttachment] {
        self.as_slice()
    }
}

impl MailFiles for Vec<MailAttachment> {
    fn files(&self) -> &[MailAttachment] {
        self
    }
}

/// The files `field` holds, once its type is known to hold files.
pub fn carried<T: MailFiles>(field: &T) -> &[MailAttachment] {
    field.files()
}

/// A field the mail's template reads, asked which files it holds: no value writes one, so
/// a template that names it has not sent it.
pub struct ReadField<'a, T>(pub &'a T);

impl<'a, T: MailFiles> ReadField<'a, T> {
    /// Each file, in order.
    pub fn carried(&self) -> &'a [MailAttachment] {
        self.0.files()
    }
}

/// What a [`ReadField`] of any other type is read as: a method its type does not hold to is
/// sought here, with no trait to import where the mail is declared.
impl<T> Deref for ReadField<'_, T> {
    type Target = NoFile;

    fn deref(&self) -> &NoFile {
        &NoFile
    }
}

/// A field holding no file.
pub struct NoFile;

impl NoFile {
    /// None.
    pub fn carried(&self) -> &'static [MailAttachment] {
        &[]
    }
}

/// Bytes as the text a stored mail holds.
mod base64 {
    use std::sync::Arc;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::de::Error as _;
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        content: &Arc<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(content.as_slice()))
    }

    #[expect(
        clippy::map_err_ignore,
        reason = "the decoder's error quotes a byte of what the file holds"
    )]
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<Vec<u8>>, D::Error> {
        let text = std::borrow::Cow::<str>::deserialize(deserializer)?;
        let content = STANDARD
            .decode(text.as_bytes())
            .map_err(|_| D::Error::custom("is no base64"))?;
        Ok(Arc::new(content))
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_testing::printed;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_file_s_type_is_its_name_s_unless_it_is_said() {
        let file = MailAttachment::new("Rapport d'\u{e9}t\u{e9}.PDF", "%PDF");
        assert_eq!(file.name(), "Rapport d'\u{e9}t\u{e9}.PDF");
        assert_eq!(file.content_type(), "application/pdf");
        assert_eq!(file.content(), Some(b"%PDF".as_slice()));
        file.check().expect("a file");
        let said = file.with_content_type("image/webp");
        assert_eq!(said.content_type(), "image/webp");
        assert_eq!(said.content(), Some(b"%PDF".as_slice()));
        said.check().expect("a file");
    }

    #[test]
    fn an_invitation_s_type_says_what_its_calendar_asks_and_a_file_never_is_one() {
        for (calendar, kind) in [
            (
                "BEGIN:VCALENDAR\r\nmethod:REQUEST\r\nBEGIN:VEVENT\r\n",
                "text/calendar; method=REQUEST; charset=utf-8",
            ),
            (
                "BEGIN:VCALENDAR\nMETHOD:CANCEL\n",
                "text/calendar; method=CANCEL; charset=utf-8",
            ),
        ] {
            let invitation = MailAttachment::invitation(calendar);
            invitation.check().expect("an invitation");
            assert_eq!(invitation.name(), "invite.ics");
            assert_eq!(invitation.content_type(), kind);
            assert_eq!(invitation.content(), Some(calendar.as_bytes()));
        }
        for calendar in [
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n",
            "METHOD:\r\n",
            "METHOD:marked; x=\u{e9}\r\n",
        ] {
            let refused = MailAttachment::invitation(calendar).check();
            assert_eq!(
                refused.expect_err(calendar).to_string(),
                "the mail's attachment is an invitation whose calendar says no `METHOD`"
            );
        }
        let file = MailAttachment::new("invite.ics", "METHOD:REQUEST");
        assert_eq!(file.content_type(), "text/calendar; charset=utf-8");
        assert_eq!(file.calendar(), None);
        let said = file.with_content_type("text/calendar; method=REQUEST");
        assert_eq!(said.calendar(), None, "an upload says its own type");
    }

    #[test]
    fn what_no_file_is_named_or_typed_is_refused_without_being_quoted() {
        const NAME: &str = "the mail's attachment is not named as a file is: 1 to 255 bytes \
                            without a `/` or a `\\`, and neither blank, `.` nor `..`";
        const TYPE: &str =
            "the mail's attachment has no type a file is: write one as `application/pdf`";
        const CONTROL: &str = "the mail's attachment holds a control character";
        const SHOWN: &str = "the mail's attachment is named so that a reader sees another name: \
                             it holds an encoded word or a character turning text around";
        let long = "marked".repeat(43);
        for (name, said) in [
            ("", NAME),
            (long.as_str(), NAME),
            (" \u{a0}", NAME),
            (".", NAME),
            ("..", NAME),
            ("../marked.pdf", NAME),
            ("C:\\marked.pdf", NAME),
            ("marked.pdf\r\nBcc: eve@evil.test", CONTROL),
            ("marked\0.pdf", CONTROL),
            ("marked\u{202e}fdp.exe", SHOWN),
            ("marked\u{2067}fdp.exe", SHOWN),
            ("\u{200f}gpj\u{200f}.marked", SHOWN),
            ("marked\u{200e}.exe", SHOWN),
            ("marked\u{61c}.exe", SHOWN),
            ("=?utf-8?q?marked=2Eexe?=", SHOWN),
        ] {
            let refused = MailAttachment::new(name, "").check().expect_err(name);
            assert_eq!(refused.to_string(), said, "{name:?}");
            assert!(!printed(&refused).contains("marked"), "{refused:?}");
        }
        let endless = format!("image/{}", "marked".repeat(150));
        for kind in [
            "",
            "marked",
            endless.as_str(),
            "marked/*",
            "*/*",
            "text/plain\r\nBcc: marked@evil.test",
            "text/plain; name=\"\u{e9}marked\"",
            "multipart/mixed; boundary=marked",
            "Message/RFC822",
            "application/pdf; name=\"=?utf-8?q?marked=E2=80=AE.exe?=\"",
            "application/pdf; charset=utf-8; NAME=marked.exe",
            "application/pdf; name =marked.exe",
            "application/pdf;name*=utf-8''marked.exe",
            "application/pdf; name*0=marked; name*1=.exe",
            "application/pdf; filename=marked.exe",
        ] {
            let file = MailAttachment::new("a.pdf", "").with_content_type(kind);
            let refused = file.check().expect_err(kind);
            assert_eq!(refused.to_string(), TYPE, "{kind:?}");
            assert!(!printed(&refused).contains("marked"), "{refused:?}");
        }
        MailAttachment::new("a".repeat(255), "")
            .check()
            .expect("as long as a file system takes");
        MailAttachment::new(".env", "")
            .with_content_type("text/plain; charset=utf-8; filenames=2")
            .check()
            .expect("neither a folder nor a second name");
    }

    #[test]
    fn a_queued_mail_s_file_is_read_back_byte_for_byte_or_by_its_key() {
        let content: Vec<u8> = (0..=255).collect();
        let file = MailAttachment::new("a.bin", content.clone());
        let stored = serde_json::to_value(&file).expect("written");
        assert_eq!(stored["name"], "a.bin");
        assert_eq!(stored["type"], "application/octet-stream");
        assert_eq!(stored["content"].as_str().map(str::len), Some(344));
        let read: MailAttachment = serde_json::from_value(stored).expect("read back");
        assert_eq!(read.content(), Some(content.as_slice()));
        assert_eq!(read.key(), None);

        let file = MailAttachment::stored("a.pdf", "invoices/42.pdf");
        let stored = serde_json::to_value(&file).expect("written");
        assert_eq!(
            stored,
            json!({ "name": "a.pdf", "type": "application/pdf", "key": "invoices/42.pdf" })
        );
        let read: MailAttachment = serde_json::from_value(stored).expect("read back");
        assert_eq!(
            (read.key(), read.content()),
            (Some("invoices/42.pdf"), None)
        );

        let invitation = MailAttachment::invitation("METHOD:REQUEST");
        let stored = serde_json::to_value(&invitation).expect("written");
        assert_eq!(stored["calendar"], "METHOD:REQUEST");
        let read: MailAttachment = serde_json::from_value(stored).expect("read back");
        assert_eq!(read.calendar(), Some("METHOD:REQUEST"));

        let broken = json!({ "name": "a.bin", "type": "text/plain", "content": "marked!" });
        let refused = serde_json::from_value::<MailAttachment>(broken).expect_err("no base64");
        assert_eq!(refused.to_string(), "is no base64");
    }

    #[test]
    fn debug_prints_neither_a_name_nor_a_type_nor_a_content() {
        let file = MailAttachment::new("marked.pdf", "marked");
        assert_eq!(format!("{file:?}"), "MailAttachment { .. }");
    }
}
