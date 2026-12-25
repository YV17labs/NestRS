//! What the code of a template writes, and what it asks of each value it reads.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt::{self, Display, Write as _};
use std::sync::Arc;

use url::Url;

use crate::MailError;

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
    /// Its number.
    fn number(&self) -> Number;
}

/// A number of any type, as the one of two that holds it.
#[expect(missing_docs, reason = "the sentence above says both")]
#[expect(clippy::exhaustive_enums, reason = "read by an expansion alone")]
pub enum Number {
    Whole(i128),
    Real(f64),
}

impl Number {
    /// How it compares with `whole`.
    pub fn against(self, whole: i128) -> Option<Ordering> {
        match self {
            Self::Whole(number) => Some(number.cmp(&whole)),
            Self::Real(number) => number.partial_cmp(&(whole as f64)),
        }
    }
}

macro_rules! numeric {
    ($($kind:ident($wide:ty): $($type:ty)*;)*) => {$($(
        impl Numeric for $type {
            fn number(&self) -> Number {
                Number::$kind(*self as $wide)
            }
        }
    )*)*};
}

numeric! {
    Whole(i128): i8 i16 i32 i64 i128 isize u8 u16 u32 u64 usize;
    Real(f64): f32 f64 u128;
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
            fn number(&self) -> Number {
                (**self).number()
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
