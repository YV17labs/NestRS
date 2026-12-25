//! What the code of a template writes, and what it asks of each value it reads.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt::{self, Display, Write as _};
use std::sync::Arc;

use url::Url;

use crate::{MailAttachment, MailError};

/// What `{% if value %}` asks.
pub trait Condition {
    /// What it holds.
    type Held: ?Sized;

    /// What it holds, where there is something to say of it.
    fn held(&self) -> Option<&Self::Held>;
}

impl Condition for bool {
    type Held = Self;

    fn held(&self) -> Option<&Self> {
        self.then_some(self)
    }
}

impl<T> Condition for Option<T> {
    type Held = T;

    fn held(&self) -> Option<&T> {
        self.as_ref()
    }
}

/// `$type` holds something unless it is empty.
macro_rules! held_unless_empty {
    ($([$($generic:tt)*] $type:ty),* $(,)?) => {$(
        impl<$($generic)*> Condition for $type {
            type Held = Self;

            fn held(&self) -> Option<&Self> {
                (!self.is_empty()).then_some(self)
            }
        }
    )*};
}

held_unless_empty!([] str, [] String, ['c] Cow<'c, str>, [T] [T], [T] Vec<T>);

/// What `{% if value > 0 %}` compares with a whole number.
pub trait Numeric {
    /// How it compares with `whole`.
    fn against(&self, whole: i128) -> Option<Ordering>;
}

/// Each type, by the one of two that holds it and a whole number.
macro_rules! numeric {
    ($($wide:ty: $($type:ty)*;)*) => {$($(
        impl Numeric for $type {
            fn against(&self, whole: i128) -> Option<Ordering> {
                (*self as $wide).partial_cmp(&(whole as $wide))
            }
        }
    )*)*};
}

numeric! {
    i128: i8 i16 i32 i64 i128 isize u8 u16 u32 u64 usize;
    f64: f32 f64 u128;
}

/// What `{% for row in value %}` goes over.
pub trait List {
    /// One row of it.
    type Row;

    /// Each row, in its order.
    fn rows(&self) -> &[Self::Row];
}

impl<T> List for [T] {
    type Row = T;

    fn rows(&self) -> &[T] {
        self
    }
}

impl<T> List for Vec<T> {
    type Row = T;

    fn rows(&self) -> &[T] {
        self
    }
}

impl<T, const N: usize> List for [T; N] {
    type Row = T;

    fn rows(&self) -> &[T] {
        self
    }
}

/// `$type` is read as what it borrows, or shares.
macro_rules! read_through {
    ($($type:ty),*) => {$(
        impl<T: Condition + ?Sized> Condition for $type {
            type Held = T::Held;

            fn held(&self) -> Option<&T::Held> {
                (**self).held()
            }
        }

        impl<T: Numeric + ?Sized> Numeric for $type {
            fn against(&self, whole: i128) -> Option<Ordering> {
                (**self).against(whole)
            }
        }

        impl<T: List + ?Sized> List for $type {
            type Row = T::Row;

            fn rows(&self) -> &[T::Row] {
                (**self).rows()
            }
        }
    )*};
}

read_through!(&T, Box<T>, Arc<T>);

/// A stretch of an address: what the template says, or a value it writes there.
#[expect(missing_docs, reason = "the sentence above says both")]
#[expect(clippy::exhaustive_enums, reason = "built by an expansion alone")]
pub enum Piece<'a> {
    Said(&'static str),
    Value(&'a dyn Display),
}

/// What an `<img>` shows.
pub trait Image {
    /// Write in `page` where it is, `part` naming the place.
    fn show(&self, page: &mut MailPage, part: &'static str);
}

/// The address of one.
impl<T: Display + ?Sized> Image for T {
    fn show(&self, page: &mut MailPage, part: &'static str) {
        page.address(part, &[Piece::Value(&self)]);
    }
}

/// One the mail carries.
impl Image for MailAttachment {
    fn show(&self, page: &mut MailPage, part: &'static str) {
        let kind = self.content_type().to_ascii_lowercase();
        if !matches!(kind.as_str(), "image/png" | "image/jpeg" | "image/gif") {
            page.refuse(MailError::invalid(
                part,
                "is an image's, and its file is no PNG, JPEG or GIF, which every client shows",
            ));
        }
        let image = self.shown();
        let named = image.content_id().unwrap_or_default();
        page.html += &format!("cid:{named}");
        if page
            .images
            .iter()
            .all(|held| held.content_id() != Some(named))
        {
            page.images.push(image);
        }
    }
}

/// A mail's HTML, as its template writes it.
#[derive(Default)]
pub struct MailPage {
    html: String,
    /// Each image it shows that the mail carries, once.
    images: Vec<MailAttachment>,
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
        // A host left out would be read in what follows it.
        let site = address.split(':').nth(1).unwrap_or_default();
        let is_whole = !site.starts_with("///");
        match Url::parse(&address) {
            Ok(url) if is_whole && matches!(url.scheme(), "https" | "http" | "mailto" | "tel") => {
                self.text(&url);
            }
            _ => self.refuse(MailError::invalid(
                part,
                "is no `https`, `http`, `mailto` or `tel` one",
            )),
        }
    }

    /// `image`, which an `<img>` standing at `part` shows.
    pub fn image(&mut self, part: &'static str, image: &(impl Image + ?Sized)) {
        image.show(self, part);
    }

    /// The image `name` beside the template, holding `content`.
    pub fn embedded(&mut self, name: &'static str, content: &'static [u8]) {
        self.image(name, &MailAttachment::new(name, content));
    }

    /// The HTML and the images it shows, unless a value was refused.
    pub(crate) fn finish(self) -> Result<(String, Vec<MailAttachment>), MailError> {
        match self.refused {
            Some(refused) => Err(refused),
            None => Ok((self.html, self.images)),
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
        escape(words, self.0);
        Ok(())
    }
}

/// Write `words` in `html`, where they are words.
pub(crate) fn escape(words: &str, html: &mut String) {
    for c in words.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\'' => html.push_str("&#39;"),
            c => html.push(c),
        }
    }
}

/// Writes a value as one part of an address: every byte but those RFC 3986 (2.3) leaves
/// to words is percent-encoded, and but the marks a `mailto:` and a `tel:` are written with.
struct Encoded<'a>(&'a mut String);

impl fmt::Write for Encoded<'_> {
    fn write_str(&mut self, words: &str) -> fmt::Result {
        let marks: &[u8] = match self.0.split(':').next() {
            Some("mailto" | "tel") => b"-._~@+",
            _ => b"-._~",
        };
        for byte in words.bytes() {
            match byte.is_ascii_alphanumeric() || marks.contains(&byte) {
                true => self.0.push(char::from(byte)),
                false => write!(self.0, "%{byte:02X}")?,
            }
        }
        Ok(())
    }
}
