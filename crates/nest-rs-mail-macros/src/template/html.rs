//! A template read as a tree: each element closed where it was opened, and a value
//! standing only where it can write nothing but itself.

use std::rc::Rc;

use super::expression::{self, Value};
use super::file::{At, File, Read, Refused};

pub(crate) enum Node {
    /// HTML as the template writes it.
    Raw(String),
    Value(Value),
    Element(Element),
}

pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attributes: Vec<Attribute>,
    /// `None` where HTML closes it by itself, `<br>`.
    pub(crate) children: Option<Vec<Node>>,
}

pub(crate) struct Attribute {
    pub(crate) name: String,
    /// What stands between its quotes.
    pub(crate) at: At,
    pub(crate) value: Vec<Piece>,
}

pub(crate) enum Piece {
    /// As the template writes it.
    Raw(String),
    Value(Value),
}

/// What HTML never closes.
const VOID: &str = "br col hr img link meta wbr";

/// What a mail is written with: what every large client shows (caniemail.com).
const ELEMENTS: &str = "a abbr b blockquote br caption cite code col colgroup dd del div dl dt em \
                        h1 h2 h3 h4 h5 h6 hr i img ins kbd li mark ol p pre q s small span strong \
                        sub sup table tbody td tfoot th thead time tr u ul var wbr";

/// What no client runs, and a server may refuse a mail for.
const REFUSED: &str = "applet audio base button embed form frame frameset iframe input math object \
                       script select svg template textarea video";

/// The attributes a value may stand in: those saying one thing, and the addresses.
const VALUED: &str = "alt aria-label bgcolor colspan datetime dir height href lang rowspan src \
                      start title width";

const FRAMED: &str = "the framework writes it around every mail";

const TAG: &str = "a template writes the mail's fields, `{{ name }}`, and asks nothing of them";

pub(crate) fn is_among(names: &str, name: &str) -> bool {
    names.split_whitespace().any(|known| known == name)
}

/// Reads a template.
pub(crate) struct Reader {
    pub(crate) file: Rc<File>,
    pub(crate) at: usize,
}

impl Reader {
    /// Every node of the file.
    pub(crate) fn read(&mut self) -> Read<Vec<Node>> {
        let (nodes, stop) = self.nodes()?;
        if stop.said().is_empty() {
            return Ok(nodes);
        }
        Err(stop.refused(format!("`{}` closes nothing here", stop.said())))
    }

    fn rest(&self) -> &str {
        &self.file.text[self.at..]
    }

    /// The next `length` bytes, read past.
    fn take(&mut self, length: usize) -> At {
        let (file, start) = (Rc::clone(&self.file), self.at);
        self.at += length;
        let end = self.at;
        At { file, start, end }
    }

    fn takes(&mut self, symbol: &str) -> bool {
        let is_next = self.rest().starts_with(symbol);
        self.at += if is_next { symbol.len() } else { 0 };
        is_next
    }

    fn space(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    /// All of what `open`, which stands next, opens and `close` ends.
    fn until(&mut self, open: &str, close: &str) -> Read<At> {
        let end = self.rest()[open.len()..].find(close);
        let Some(end) = end else {
            let opened = self.take(open.len());
            return Err(opened.refused(format!("`{close}` never ends what is opened here")));
        };
        Ok(self.take(open.len() + end + close.len()))
    }

    /// The nodes up to what ends them, itself read: a closing tag, or the end of the file.
    fn nodes(&mut self) -> Read<(Vec<Node>, At)> {
        let mut nodes = Vec::new();
        loop {
            match self.rest().as_bytes() {
                [] => return Ok((nodes, self.take(0))),
                [b'{', b'#', ..] => drop(self.until("{#", "#}")?),
                [b'{', b'{', ..] => {
                    let value = inside(&self.until("{{", "}}")?);
                    nodes.push(Node::Value(expression::value(&value)?));
                }
                [b'{', b'%', ..] => return Err(self.until("{%", "%}")?.refused(TAG)),
                [b'<', b'/', ..] => return Ok((nodes, self.until("</", ">")?)),
                [b'<', b'!', ..] => nodes.extend(self.comment()?),
                [b'<', ..] => nodes.push(Node::Element(self.element()?)),
                [_, words @ ..] => {
                    let end = words.iter().position(|byte| matches!(byte, b'<' | b'{'));
                    let words = self.take(1 + end.unwrap_or(words.len()));
                    nodes.push(Node::Raw(words.said().to_owned()));
                }
            }
        }
    }

    /// A comment, dropped with what it holds unless Outlook reads it.
    fn comment(&mut self) -> Read<Option<Node>> {
        if !self.rest().starts_with("<!--") {
            let declared = self.until("<!", ">")?;
            return Err(declared.refused(FRAMED));
        }
        let comment = self.until("<!--", "-->")?;
        let said = comment.said();
        if !said.starts_with("<!--[if") && !said.starts_with("<!--<![endif]") {
            return Ok(None);
        }
        if said.contains("{{") || said.contains("{%") {
            return Err(comment.refused("a comment Outlook reads holds no value"));
        }
        Ok(Some(Node::Raw(said.to_owned())))
    }

    fn element(&mut self) -> Read<Element> {
        let start = self.at;
        let rest = &self.rest()[1..];
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | ':'));
        let length = end.unwrap_or(rest.len());
        let opened = self.take(1 + length);
        let name = opened.said()[1..].to_ascii_lowercase();
        if name.is_empty() {
            return Err(opened.refused(
                "`<` opens an element, whose name follows it and is no value's: the character is \
                 written `&lt;`",
            ));
        }
        if is_among(REFUSED, &name) {
            return Err(opened.refused(format!(
                "a mail holds no `<{name}>`: no client runs one, and a server may refuse a mail \
                 for it"
            )));
        }
        if is_among("body head html title", &name) {
            return Err(opened.refused(FRAMED));
        }
        if !is_among(ELEMENTS, &name) {
            return Err(opened.refused(format!(
                "a mail holds no `<{name}>`, which Gmail, Outlook or Yahoo drops, its style \
                 with it: a `<div>` holds a block, and a `<span>` some words"
            )));
        }
        let mut attributes: Vec<Attribute> = Vec::new();
        self.space();
        while !self.takes(">") {
            if self.takes("/") {
                continue;
            }
            let attribute = self.attribute(&opened)?;
            if attributes.iter().any(|it| it.name == attribute.name) {
                let said = format!("`{}` says `{}` twice", opened.said(), attribute.name);
                return Err(attribute.at.refused(said));
            }
            attributes.push(attribute);
            self.space();
        }
        let whole = At {
            start,
            end: self.at,
            ..opened
        };
        let mut children = None;
        if !is_among(VOID, &name) {
            let (nodes, stop) = self.nodes()?;
            if !word(&stop).eq_ignore_ascii_case(&format!("/{name}")) {
                return Err(unclosed(&whole, &stop));
            }
            children = Some(nodes);
        }
        Ok(Element {
            name,
            attributes,
            children,
        })
    }

    fn attribute(&mut self, element: &At) -> Read<Attribute> {
        let rest = self.rest();
        let end = rest.find(|c: char| c.is_whitespace() || "=>/\"'<{".contains(c));
        let named = self.take(end.unwrap_or(rest.len()));
        let name = named.said().to_ascii_lowercase();
        if name.is_empty() {
            return Err(named.refused(format!(
                "`{}` is still open here, where its attributes are named: no value names one, \
                 and no tag stands among them",
                element.said()
            )));
        }
        if name.starts_with("on") {
            return Err(named.refused(format!(
                "`{name}` holds a script, which no mail client runs"
            )));
        }
        self.space();
        if !self.takes("=") {
            let value = Vec::new();
            return Ok(Attribute {
                name,
                at: named,
                value,
            });
        }
        self.space();
        let Some(quote) = ["\"", "'"]
            .into_iter()
            .find(|quote| self.rest().starts_with(quote))
        else {
            return Err(named.refused(format!(
                "`{name}` is written between quotes, `{name}=\"…\"`"
            )));
        };
        let whole = self.until(quote, quote)?;
        let at = At {
            start: whole.start + 1,
            end: whole.end - 1,
            ..whole
        };
        let value = pieces(&name, &at)?;
        Ok(Attribute { name, at, value })
    }
}

/// What the attribute `name` says at `at`, its values apart.
fn pieces(name: &str, at: &At) -> Read<Vec<Piece>> {
    let said = at.said();
    let (mut pieces, mut read) = (Vec::new(), 0);
    while let Some(open) = said[read..].find("{{").map(|open| read + open) {
        let Some(close) = said[open..].find("}}").map(|close| open + close) else {
            let opened = at.part(open, open + 2);
            return Err(opened.refused("`}}` never ends what is opened here"));
        };
        let whole = at.part(open, close + 2);
        if !is_among(VALUED, name) {
            return Err(whole.refused(format!(
                "`{name}` holds no value: what it says is written as the mail is compiled"
            )));
        }
        let value = expression::value(&inside(&whole))?;
        if value.is_safe {
            return Err(whole.refused("`safe` writes HTML, which no attribute holds"));
        }
        if open > read {
            pieces.push(Piece::Raw(said[read..open].to_owned()));
        }
        pieces.push(Piece::Value(value));
        read = close + 2;
    }
    if said[read..].contains("{%") {
        return Err(at.refused(TAG));
    }
    if read < said.len() {
        pieces.push(Piece::Raw(said[read..].to_owned()));
    }
    if is_among("href src", name) && adds_to_host(&pieces) {
        return Err(at.refused(
            "a value stands against the host here, which it could make another site's: it is \
             written after a `/`, or before a `.`",
        ));
    }
    Ok(pieces)
}

/// Whether a value adds to the host the template names: `https://acme.test{{ path }}` leads to
/// `acme.test.evil.test` where it says so.
fn adds_to_host(pieces: &[Piece]) -> bool {
    const VALUE: char = '\0';
    let mut address = String::new();
    for piece in pieces {
        match piece {
            Piece::Raw(raw) => address += raw,
            // The address of a site, its last `/` left out.
            _ if address.is_empty() => address += "https://site",
            _ => address.push(VALUE),
        }
    }
    let (_, site) = address.split_once("//").unwrap_or_default();
    let site = site.trim_start_matches('/').split(['/', '?', '#']).next();
    let host = site.and_then(|site| site.rsplit('@').next()?.split(':').next());
    let host = host.unwrap_or_default();
    // A `.` alone parts two names: a `%`, or the end of a line, goes on with the one before it.
    let goes_on = |c: char| c != '.';
    let named = host.trim_end_matches(VALUE);
    let mut after = host.split(VALUE).skip(1);
    after.any(|after| after.starts_with(goes_on)) || named != host && named.ends_with(goes_on)
}

/// What stands between the braces of `whole`.
fn inside(whole: &At) -> At {
    whole.part(2, whole.said().len() - 2)
}

/// The word a tag opens with, `if`, `/p` for `</p>`, and nothing at the end of a file.
fn word(tag: &At) -> &str {
    let said = tag.said();
    let said = said.strip_prefix("{%").or(said.strip_prefix('<'));
    let said = said.unwrap_or_default();
    let said = said.strip_suffix("%}").or(said.strip_suffix('>'));
    said.unwrap_or_default()
        .split_whitespace()
        .next()
        .unwrap_or_default()
}

fn unclosed(opened: &At, stop: &At) -> Refused {
    let before = match stop.said() {
        "" => "the end of the file".to_owned(),
        said => format!("`{said}`, line {}", stop.line_column().0),
    };
    opened.refused(format!("`{}` is not closed before {before}", opened.said()))
}
