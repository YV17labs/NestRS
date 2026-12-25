//! The code writing a template: what it says itself in as few texts as it can, and each
//! value read off the mail as its own type.

use proc_macro2::{Ident, Literal, Span, TokenStream};
use quote::{ToTokens as _, format_ident, quote_spanned};

use super::expression::Value;
use super::file::{At, Read};
use super::html::{Element, Node, Piece};

/// A name a template may read, and the code borrowing it.
pub(crate) struct Known {
    pub(crate) name: String,
    pub(crate) read: TokenStream,
}

pub(crate) struct Writer {
    /// The word of the attribute an error is reported at.
    pub(crate) key: Span,
    /// The same place, in the macro's own code, of which no lint is told.
    pub(crate) span: Span,
    /// The fields the mail has, as a refusal lists them.
    pub(crate) fields: String,
    pub(crate) known: Vec<Known>,
    /// The fields read.
    pub(crate) read: Vec<String>,
    /// HTML the next statement writes.
    pub(crate) raw: String,
}

impl Writer {
    pub(crate) fn nodes(&mut self, nodes: &[Node]) -> Read<TokenStream> {
        let mut code = TokenStream::new();
        for node in nodes {
            match node {
                Node::Raw(raw) => self.raw += raw,
                Node::Value(value) => {
                    let method = format_ident!("{}", if value.is_safe { "safe" } else { "text" });
                    let text = self.text(value)?;
                    let raw = self.said();
                    code.extend(quote_spanned!(self.span=> #raw page.#method(&#text);));
                }
                Node::Element(element) => code.extend(self.element(element)?),
            }
        }
        Ok(code)
    }

    /// The statement writing the HTML said since the last one.
    pub(crate) fn said(&mut self) -> TokenStream {
        let raw = std::mem::take(&mut self.raw);
        if raw.is_empty() {
            return TokenStream::new();
        }
        quote_spanned!(self.span=> page.raw(#raw);)
    }

    fn element(&mut self, element: &Element) -> Read<TokenStream> {
        let name = &element.name;
        let mut code = TokenStream::new();
        self.raw += &format!("<{name}");
        for attribute in &element.attributes {
            self.raw += &format!(" {}=\"", attribute.name);
            let is_address = matches!(attribute.name.as_str(), "background" | "href" | "src");
            code.extend(match is_address {
                true => self.address(&attribute.at, &attribute.value)?,
                false => self.pieces(&attribute.value)?,
            });
            self.raw += "\"";
        }
        self.raw += &element.style.said();
        self.raw += ">";
        if let Some(children) = &element.children {
            code.extend(self.nodes(children)?);
            self.raw += &format!("</{name}>");
        }
        Ok(code)
    }

    fn pieces(&mut self, pieces: &[Piece]) -> Read<TokenStream> {
        let mut code = TokenStream::new();
        for piece in pieces {
            match piece {
                Piece::Raw(raw) => self.raw += &raw.replace('"', "&quot;"),
                Piece::Value(value) => {
                    let text = self.text(value)?;
                    let raw = self.said();
                    code.extend(quote_spanned!(self.span=> #raw page.text(&#text);));
                }
            }
        }
        Ok(code)
    }

    /// An address: checked here where the template writes it whole, and once it is written
    /// where a value stands in it.
    fn address(&mut self, at: &At, pieces: &[Piece]) -> Read<TokenStream> {
        let opens = pieces.first().is_some_and(|piece| match piece {
            Piece::Raw(raw) => ["https://", "http://", "mailto:", "tel:"]
                .into_iter()
                .any(|scheme| raw.starts_with(scheme)),
            Piece::Value(_) => true,
        });
        if !opens {
            return Err(at.refused(
                "a mail stands on no site: an address is written whole, `https://`, `http://`, \
                 `mailto:` or `tel:` first",
            ));
        }
        if let [Piece::Raw(_)] = pieces {
            return self.pieces(pieces);
        }
        let mut said = Vec::new();
        for piece in pieces {
            said.push(match piece {
                Piece::Raw(raw) => {
                    let raw = raw.replace("&amp;", "&");
                    quote_spanned!(self.span=> ::nest_rs_mail::__private::Piece::Said(#raw))
                }
                Piece::Value(value) => {
                    let text = self.text(value)?;
                    quote_spanned!(self.span=> ::nest_rs_mail::__private::Piece::Value(&#text))
                }
            });
        }
        let name = at.file.path.file_name().unwrap_or_default().display();
        let part = format!("address at {name}:{}", at.line_column().0);
        let raw = self.said();
        Ok(quote_spanned!(self.span=> #raw page.address(#part, &[#(#said),*]);))
    }

    /// `value` as `Display` writes it.
    fn text(&mut self, value: &Value) -> Read<TokenStream> {
        let name = &value.names[0];
        let known = self.known.iter().rfind(|known| known.name == *name);
        let Some(mut read) = known.map(|known| known.read.clone()) else {
            let said = format!("`{name}` is no field of {}", self.fields);
            return Err(value.at.refused(said));
        };
        self.read.push(name.clone());
        for name in &value.names[1..] {
            let name: TokenStream = match name.parse::<usize>() {
                Ok(place) => Literal::usize_unsuffixed(place).into_token_stream(),
                Err(_) => Ident::new_raw(name, self.span).into_token_stream(),
            };
            read = quote_spanned!(self.span=> &(#read).#name);
        }
        let read = quote_spanned!(self.key=> ::nest_rs_mail::__private::shown(#read));
        if value.spec.is_empty() {
            return Ok(read);
        }
        let format = format!("{{:{}}}", value.spec);
        Ok(quote_spanned!(self.span=> ::core::format_args!(#format, #read)))
    }
}
