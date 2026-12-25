//! The code writing a template: what it says itself in as few texts as it can, and each
//! value read off the mail as its own type.

use std::rc::Rc;

use proc_macro2::{Ident, Literal, Span, TokenStream};
use quote::{ToTokens as _, format_ident, quote, quote_spanned};
use syn::Lifetime;

use super::expression::{Asked, Path, Side, Value};
use super::file::{At, File, Read, Refusals};
use super::html::{ADDRESSES, Attribute, Element, Image, Node, Piece, Rows, decoded, is_among};

/// A name a template may read, and the code borrowing it.
#[derive(Clone)]
pub(crate) struct Known {
    pub(crate) names: Vec<String>,
    pub(crate) read: TokenStream,
    /// The field of the mail it is, or is read of.
    pub(crate) field: Option<String>,
}

pub(crate) struct Writer<'a> {
    /// The word of the attribute an error is reported at.
    pub(crate) key: Span,
    /// The same place, in the macro's own code, of which no lint is told.
    pub(crate) span: Span,
    /// The fields the mail has, as a refusal lists them.
    pub(crate) fields: &'a str,
    pub(crate) known: Vec<Known>,
    /// The fields read, and those an `<img>` shows.
    pub(crate) read: Vec<String>,
    pub(crate) images: Vec<String>,
    /// Each template a value is read in, what its places are named by, and what is read
    /// there.
    pub(crate) files: Vec<(Rc<File>, Ident, Vec<Need>)>,
    /// HTML the next statement writes.
    pub(crate) raw: String,
    /// How many names the code gave out.
    pub(crate) named: usize,
    pub(crate) refusals: &'a Refusals,
}

impl Writer<'_> {
    /// The code of each of `nodes`, without the ones refused.
    pub(crate) fn nodes(&mut self, nodes: &[Node]) -> TokenStream {
        let mut code = TokenStream::new();
        for node in nodes {
            let known = self.known.len();
            let read = self.node(node);
            self.known.truncate(known);
            code.extend(self.refusals.kept(read));
        }
        code
    }

    fn node(&mut self, node: &Node) -> Read<TokenStream> {
        Ok(match node {
            Node::Raw(raw) => {
                self.raw += raw;
                TokenStream::new()
            }
            Node::Value(value) => {
                let method = format_ident!("{}", if value.is_safe { "safe" } else { "text" });
                let text = self.text(value)?;
                let raw = self.said();
                quote_spanned!(self.span=> #raw page.#method(&#text);)
            }
            Node::Attribute(attribute) => self.attribute(attribute)?,
            Node::Element(element) => self.element(element),
            Node::If(arms, otherwise) => {
                let raw = self.said();
                let shown = Lifetime::new(&format!("'{}", self.name("shown")), self.span);
                let mut either = TokenStream::new();
                for (asked, nodes) in arms {
                    let known = self.known.len();
                    let asked = self.asked(asked)?;
                    let nodes = self.block(nodes);
                    self.known.truncate(known);
                    let nodes = quote_spanned!(self.span=> #nodes break #shown;);
                    // One in another, where a crate of an older edition chains none.
                    either.extend(asked.iter().rfold(
                        nodes,
                        |inside, asked| quote_spanned!(self.span=> if #asked { #inside }),
                    ));
                }
                let otherwise = self.block(otherwise);
                quote_spanned!(self.span=> #raw #shown: { #either #otherwise })
            }
            Node::For(rows) => self.rows(rows)?,
        })
    }

    /// The statement writing the HTML said since the last one.
    pub(crate) fn said(&mut self) -> TokenStream {
        let raw = std::mem::take(&mut self.raw);
        if raw.is_empty() {
            return TokenStream::new();
        }
        quote_spanned!(self.span=> page.raw(#raw);)
    }

    /// The body of a branch: all it says, and nothing of what stands around it.
    fn block(&mut self, nodes: &[Node]) -> TokenStream {
        let code = self.nodes(nodes);
        let raw = self.said();
        quote!(#code #raw)
    }

    fn rows(&mut self, rows: &Rows) -> Read<TokenStream> {
        let list = self.reads(Need::List, &rows.rows)?;
        let (all, at, row) = (self.name("rows"), self.name("at"), self.name("row"));
        let raw = self.said();
        let (known, field) = (self.known.len(), self.of(&rows.rows));
        let own = [
            vec![rows.row.clone()],
            loop_name("first"),
            loop_name("last"),
            loop_name("index"),
        ];
        let read = [
            quote!(#row),
            quote!(&(#at == 0)),
            quote!(&(#at + 1 == #all.len())),
            quote!(&(#at + 1)),
        ];
        let own = own.into_iter().zip(read).zip([field, None, None, None]);
        self.known
            .extend(own.map(|((names, read), field)| Known { names, read, field }));
        let body = self.block(&rows.body);
        self.known.truncate(known);
        let otherwise = self.block(&rows.otherwise);
        Ok(quote_spanned!(self.span=>
            #raw
            match #list {
                #all => {
                    for (#at, #row) in #all.iter().enumerate() { #body }
                    if #all.is_empty() { #otherwise }
                }
            }
        ))
    }

    fn name(&mut self, word: &str) -> Ident {
        self.named += 1;
        format_ident!("{word}{}", self.named, span = self.span)
    }

    fn element(&mut self, element: &Element) -> TokenStream {
        let name = &element.name;
        let mut code = TokenStream::new();
        self.raw += &format!("<{name}");
        for attribute in &element.attributes {
            let read = self.attribute(attribute);
            code.extend(self.refusals.kept(read));
        }
        self.raw += &element.style.said();
        self.raw += ">";
        if let Some(children) = &element.children {
            code.extend(self.nodes(children));
            self.raw += &format!("</{name}>");
        }
        code
    }

    fn attribute(&mut self, attribute: &Attribute) -> Read<TokenStream> {
        self.raw += &format!(" {}=\"", attribute.name);
        let code = match &attribute.image {
            Some(image) => self.image(&attribute.at, image)?,
            None if is_among(ADDRESSES, &attribute.name) => {
                self.address(&attribute.at, &attribute.value)?
            }
            None => self.pieces(&attribute.value)?,
        };
        self.raw += "\"";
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

    /// What an `<img>` shows: a file, or what a field holds.
    fn image(&mut self, at: &At, image: &Image) -> Read<TokenStream> {
        let value = match image {
            Image::File(name, path) => {
                let (raw, path) = (self.said(), path.display().to_string());
                return Ok(quote_spanned!(self.span=>
                    #raw
                    page.embedded(#name, ::core::include_bytes!(#path));
                ));
            }
            Image::Field(value) => value,
        };
        let image = self.reads(Need::Image, &value.path)?;
        self.images.extend(self.of(&value.path));
        let (raw, part) = (self.said(), address_at(at));
        Ok(quote_spanned!(self.span=> #raw page.image(#part, #image);))
    }

    /// An address: checked here where the template writes it whole, and once it is written
    /// where a value stands in it.
    fn address(&mut self, at: &At, pieces: &[Piece]) -> Read<TokenStream> {
        let opens = pieces.first().is_some_and(|piece| match piece {
            Piece::Raw(raw) => ["https://", "http://", "mailto:", "tel:"]
                .into_iter()
                .any(|scheme| raw.starts_with(scheme) && !raw.starts_with(&format!("{scheme}/"))),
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
                    let raw = decoded(raw);
                    quote_spanned!(self.span=> ::nest_rs_mail::__private::Piece::Said(#raw))
                }
                Piece::Value(value) => {
                    let text = self.text(value)?;
                    quote_spanned!(self.span=> ::nest_rs_mail::__private::Piece::Value(&#text))
                }
            });
        }
        let (raw, part) = (self.said(), address_at(at));
        Ok(quote_spanned!(self.span=> #raw page.address(#part, &[#(#said),*]);))
    }

    /// `value` as `Display` writes it.
    fn text(&mut self, value: &Value) -> Read<TokenStream> {
        let read = self.reads(Need::Text, &value.path)?;
        if value.spec.is_empty() {
            return Ok(read);
        }
        let format = format!("{{:{}}}", value.spec);
        Ok(quote_spanned!(self.span=> ::core::format_args!(#format, #read)))
    }

    /// What an `if` asks, each condition it holds to at once, a field it knows to be given
    /// bound to what it holds.
    fn asked(&mut self, asked: &Asked) -> Read<Vec<TokenStream>> {
        Ok(match asked {
            Asked::And(one, other) => {
                let mut all = self.asked(one)?;
                all.extend(self.asked(other)?);
                all
            }
            Asked::Holds(path) => {
                let read = self.reads(Need::Condition, path)?;
                let given = self.name("given");
                self.known.push(Known {
                    names: path.names.clone(),
                    read: quote!(#given),
                    field: self.of(path),
                });
                vec![quote_spanned!(self.span=> let ::core::option::Option::Some(#given) = #read)]
            }
            asked => vec![self.holds(asked)?],
        })
    }

    /// Whether `asked` holds.
    fn holds(&mut self, asked: &Asked) -> Read<TokenStream> {
        Ok(match asked {
            Asked::Holds(path) => {
                let read = self.reads(Need::Condition, path)?;
                quote_spanned!(self.span=> #read.is_some())
            }
            Asked::Not(asked) => {
                let holds = self.holds(asked)?;
                quote_spanned!(self.span=> !(#holds))
            }
            Asked::And(one, other) => {
                let (one, other) = (self.holds(one)?, self.holds(other)?);
                quote_spanned!(self.span=> (#one) && (#other))
            }
            Asked::Or(one, other) => {
                let (one, other) = (self.holds(one)?, self.holds(other)?);
                quote_spanned!(self.span=> (#one) || (#other))
            }
            Asked::Counted(path, is, whole) => {
                let read = self.reads(Need::Number, path)?;
                let is = format_ident!("{is}");
                quote_spanned!(self.span=>
                    ::nest_rs_mail::__private::Numeric::against(#read, #whole)
                        .is_some_and(::core::cmp::Ordering::#is)
                )
            }
            Asked::Compared(left, mark, right) => {
                let (left, right) = (self.side(left)?, self.side(right)?);
                let mark: TokenStream = mark.parse().unwrap_or_default();
                quote_spanned!(self.span=> #left #mark #right)
            }
        })
    }

    fn side(&mut self, side: &Side) -> Read<TokenStream> {
        Ok(match side {
            Side::Said(said) => said.to_token_stream(),
            Side::Field(path) => {
                let read = self.field(path)?;
                quote_spanned!(self.span=> *#read)
            }
        })
    }

    /// `path` read as `need`, refused where its type is none.
    fn reads(&mut self, need: Need, path: &Path) -> Read<TokenStream> {
        let read = self.field(path)?;
        let (name, line, column) = self.place(&path.at);
        self.need(&name, need);
        let reads = format_ident!("{name}_{}", need.name(), span = self.key);
        Ok(quote_spanned!(self.key=> #reads::<#line, #column, _>(#read)))
    }

    /// Have the template named `file` read a value for `need`.
    fn need(&mut self, file: &Ident, need: Need) {
        let file = self.files.iter_mut().find(|(_, known, _)| known == file);
        if let Some((.., needs)) = file.filter(|(.., needs)| !needs.contains(&need)) {
            needs.push(need);
        }
    }

    /// The longest name known `path` opens with: of those as long, the innermost, which
    /// `max_by_key` keeps.
    fn opening(&self, path: &Path) -> Option<&Known> {
        let known = self.known.iter();
        let opening = known.filter(|known| path.names.starts_with(&known.names));
        opening.max_by_key(|known| known.names.len())
    }

    /// The field of the mail `path` is read of.
    fn of(&self, path: &Path) -> Option<String> {
        self.opening(path)?.field.clone()
    }

    /// The code borrowing `path`: the longest name known it opens with, then each field.
    fn field(&mut self, path: &Path) -> Read<TokenStream> {
        let Some(Known {
            names,
            mut read,
            field,
        }) = self.opening(path).cloned()
        else {
            let said = format!("`{}` is no field of {}", path.names[0], self.fields);
            return Err(path.at.refused(said));
        };
        self.read.extend(field);
        for name in &path.names[names.len()..] {
            let (place, line, column) = self.place(&path.at);
            let name: TokenStream = match name.parse::<usize>() {
                Ok(place) => Literal::usize_unsuffixed(place).into_token_stream(),
                Err(_) => Ident::new_raw(name, self.span).into_token_stream(),
            };
            read = quote_spanned!(self.span=>
                &#place::<#line, #column, _> { __nestrs_read: #read }.__nestrs_opened().#name
            );
            self.need(&place, Need::Field);
        }
        Ok(read)
    }

    /// What `at` is said by in the code: `digest_html`, for `digest.html`, its line and its
    /// column.
    fn place(&mut self, at: &At) -> (Ident, Literal, Literal) {
        let (line, column) = at.line_column();
        let (line, column) = (
            Literal::usize_unsuffixed(line),
            Literal::usize_unsuffixed(column),
        );
        if let Some((_, name, _)) = self
            .files
            .iter()
            .find(|(file, ..)| file.path == at.file.path)
        {
            return (name.clone(), line, column);
        }
        let name = at
            .file
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let mut name = name.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
        // Two templates of one name stand in two folders, and no name opens with a digit.
        while name.starts_with(|c: char| c.is_ascii_digit())
            || self.files.iter().any(|(_, known, _)| *known == name)
        {
            name.insert(0, '_');
        }
        let name = Ident::new(&name, self.span);
        self.files
            .push((Rc::clone(&at.file), name.clone(), Vec::new()));
        (name, line, column)
    }

    /// The items by which rustc says where a template reads what it cannot.
    pub(crate) fn places(&self) -> TokenStream {
        let places = self.files.iter().map(|(file, name, needs)| {
            let reads = needs.iter().map(|need| need.read(file, name, self.span));
            quote_spanned! {self.span=>
                struct #name<const LINE: u32, const COLUMN: u32, T> {
                    __nestrs_read: T,
                }

                impl<const LINE: u32, const COLUMN: u32, T: ::core::ops::Deref> ::core::ops::Deref
                    for #name<LINE, COLUMN, T>
                {
                    type Target = T::Target;

                    fn deref(&self) -> &T::Target {
                        &self.__nestrs_read
                    }
                }

                #(#reads)*
            }
        });
        places.collect()
    }
}

/// What a template reads a value for.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Need {
    Text,
    Condition,
    List,
    /// A field of it.
    Field,
    Number,
    Image,
}

impl Need {
    fn name(self) -> &'static str {
        match self {
            Self::Text => "writes",
            Self::Condition => "asks",
            Self::List => "goes_over",
            Self::Field => "reads_a_field_of",
            Self::Number => "compares",
            Self::Image => "shows",
        }
    }

    /// The function reading a value so in `file`, which its errors call `name`: what it
    /// refuses of a type, and where.
    fn read(self, file: &File, name: &Ident, span: Span) -> TokenStream {
        let (message, note) = match self {
            Self::Text => (
                "`{Self}` cannot be written in a mail",
                "a value is written as its `Display` says it: an `Option` inside an `{% if %}` \
                 of its own, and a `Secret` once `secrets(…)` names it. An image is shown by \
                 `<img src=\"{{ code }}\" alt=\"…\" width=\"…\">`, and a file nothing writes is \
                 attached",
            ),
            Self::Condition => (
                "`{Self}` is no condition of a mail",
                "an `{% if %}` asks a `bool`, or whether an `Option`, a text or a list holds \
                 something: a number is compared, `{% if count > 0 %}`",
            ),
            Self::List => (
                "`{Self}` is no list of a mail",
                "a `{% for %}` goes over a `Vec`, a slice or an array",
            ),
            Self::Number => (
                "`{Self}` is no number a mail compares",
                "an `{% if %}` compares a number with a number, `{% if count > 0 %}`, and a text \
                 with a text, `{% if plan == 'pro' %}`",
            ),
            Self::Image => (
                "`{Self}` is no image of a mail",
                "an `<img>` shows a `MailAttachment`, or the address of one: an `Option` inside \
                 an `{% if %}` of its own, and each of a `Vec` inside a `{% for %}`",
            ),
            Self::Field => (
                "`{Self}` may hold nothing, so no field of it is read here",
                "read its field inside an `{% if %}` of its own: `{% if author %}{{ author.name }}\
                 {% endif %}`",
            ),
        };
        let does = self.name().replace('_', " ");
        let label = format!("{}:{{LINE}}:{{COLUMN}} {does} it", file.path.display());
        let place = name;
        let name = format_ident!("{name}_{}", self.name(), span = span);
        let (bound, given, read) = match self {
            Self::Text => (
                quote_spanned!(span=> ::core::fmt::Display),
                quote_spanned!(span=> impl ::core::fmt::Display + '_),
                quote_spanned!(span=> value),
            ),
            Self::Condition => (
                quote_spanned!(span=> ::nest_rs_mail::__private::Condition),
                quote_spanned!(span=> ::core::option::Option<&T::Held>),
                quote_spanned!(span=> value.held()),
            ),
            Self::List => (
                quote_spanned!(span=> ::nest_rs_mail::__private::List),
                quote_spanned!(span=> &[T::Row]),
                quote_spanned!(span=> value.rows()),
            ),
            Self::Number => (
                quote_spanned!(span=> ::nest_rs_mail::__private::Numeric),
                quote_spanned!(span=> &T),
                quote_spanned!(span=> value),
            ),
            Self::Image => (
                quote_spanned!(span=> ::nest_rs_mail::__private::Image),
                quote_spanned!(span=> &T),
                quote_spanned!(span=> value),
            ),
            // Sought first on an `Option`, which holds to no such bound.
            Self::Field => {
                return quote_spanned! {span=>
                    #[diagnostic::on_unimplemented(message = #message, label = #label, note = #note)]
                    trait #name<const LINE: u32, const COLUMN: u32> {
                        fn __nestrs_opened(&self) -> &Self {
                            self
                        }
                    }

                    #[diagnostic::do_not_recommend]
                    impl<const LINE: u32, const COLUMN: u32, T> #name<LINE, COLUMN>
                        for #place<LINE, COLUMN, T>
                    {
                    }

                    impl<const LINE: u32, const COLUMN: u32, T>
                        #place<LINE, COLUMN, &::core::option::Option<T>>
                    {
                        fn __nestrs_opened(&self) -> &T
                        where
                            ::core::option::Option<T>: #name<LINE, COLUMN>,
                        {
                            ::core::unreachable!()
                        }
                    }
                };
            }
        };
        quote_spanned! {span=>
            #[diagnostic::on_unimplemented(message = #message, label = #label, note = #note)]
            trait #name<const LINE: u32, const COLUMN: u32>: #bound {}

            #[diagnostic::do_not_recommend]
            impl<const LINE: u32, const COLUMN: u32, T: #bound + ?::core::marker::Sized>
                #name<LINE, COLUMN> for T
            {
            }

            fn #name<const LINE: u32, const COLUMN: u32, T>(value: &T) -> #given
            where
                T: #name<LINE, COLUMN> + ?::core::marker::Sized,
            {
                #read
            }
        }
    }
}

/// Where the address `at` stands, as the refusal of what it holds says it.
fn address_at(at: &At) -> String {
    let name = at.file.path.file_name().unwrap_or_default().display();
    format!("address at {name}:{}", at.line_column().0)
}

fn loop_name(name: &str) -> Vec<String> {
    vec!["loop".to_owned(), name.to_owned()]
}
