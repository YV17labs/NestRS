//! What the code of a template writes.

use std::fmt::{self, Display, Write as _};

use url::Url;

use crate::MailError;

/// A stretch of an address: what the template says, or a value it writes there.
#[expect(missing_docs, reason = "the sentence above says both")]
#[expect(clippy::exhaustive_enums, reason = "built by an expansion alone")]
pub enum Piece<'a> {
    Said(&'static str),
    Value(&'a dyn Display),
}

/// A mail's HTML, as its template writes it.
#[derive(Default)]
pub struct MailPage {
    html: String,
    /// The first value the mail cannot hold.
    refused: Option<MailError>,
}

impl MailPage {
    /// What the template says itself.
    pub fn raw(&mut self, html: &'static str) {
        self.html.push_str(html);
    }

    /// `value` as words, whatever it holds.
    pub fn text(&mut self, value: &dyn Display) {
        let written = write!(Escaped(&mut self.html), "{value}");
        self.kept(written);
    }

    /// `value` as the HTML its template says it is.
    pub fn safe(&mut self, value: &dyn Display) {
        let written = write!(self.html, "{value}");
        self.kept(written);
    }

    /// The address `pieces` make, `part` naming where it stands. The first is written as
    /// it is, and a value after it percent-encoded, so that it writes no other part of
    /// the address.
    pub fn address(&mut self, part: &'static str, pieces: &[Piece<'_>]) {
        let mut address = String::new();
        for piece in pieces {
            let written = match piece {
                Piece::Said(said) => address.write_str(said),
                Piece::Value(value) if address.is_empty() => write!(address, "{value}"),
                Piece::Value(value) => write!(Encoded(&mut address), "{value}"),
            };
            self.kept(written);
        }
        // Written as parsed: an address read one way here and another by the reader's
        // client would be checked for nothing.
        match Url::parse(&address) {
            Ok(url) if matches!(url.scheme(), "https" | "http" | "mailto" | "tel") => {
                self.text(&url);
            }
            _ => self.refuse(MailError::invalid(
                part,
                "is no `https`, `http`, `mailto` or `tel` one",
            )),
        }
    }

    /// The HTML, unless a value was refused.
    pub(crate) fn finish(self) -> Result<String, MailError> {
        match self.refused {
            Some(refused) => Err(refused),
            None => Ok(self.html),
        }
    }

    fn kept(&mut self, written: fmt::Result) {
        if written.is_err() {
            self.refuse(MailError::invalid(
                "html",
                "holds a value that could not be written",
            ));
        }
    }

    fn refuse(&mut self, refused: MailError) {
        self.refused.get_or_insert(refused);
    }
}

/// Writes words where HTML stands: no character of them is read as HTML, between two tags
/// or between two quotes.
struct Escaped<'a>(&'a mut String);

impl fmt::Write for Escaped<'_> {
    fn write_str(&mut self, words: &str) -> fmt::Result {
        for c in words.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&#39;"),
                c => self.0.push(c),
            }
        }
        Ok(())
    }
}

/// Writes a value as one part of an address: every byte but those RFC 3986 (2.3) leaves
/// to words is percent-encoded, and but the marks a `mailto:` and a `tel:` are written with.
struct Encoded<'a>(&'a mut String);

impl fmt::Write for Encoded<'_> {
    fn write_str(&mut self, words: &str) -> fmt::Result {
        let is_mark = |byte: u8| match self.0.split(':').next() {
            Some("mailto" | "tel") => b"-._~@+".contains(&byte),
            _ => b"-._~".contains(&byte),
        };
        let encoded =
            words
                .bytes()
                .map(|byte| match byte.is_ascii_alphanumeric() || is_mark(byte) {
                    true => char::from(byte).to_string(),
                    false => format!("%{byte:02X}"),
                });
        let encoded: String = encoded.collect();
        self.0.write_str(&encoded)
    }
}
