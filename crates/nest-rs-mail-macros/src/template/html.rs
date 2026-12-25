//! A template read as a tree: each element closed where it was opened, each branch ending
//! where it began, and a value standing only where it can write nothing but itself.

use std::rc::Rc;

use super::css::{self, Style};
use super::expression::{self, Asked, Path, Value};
use super::file::{At, File, Read, Refused};

pub(crate) enum Node {
    /// HTML as the template writes it.
    Raw(String),
    Value(Value),
    Element(Element),
    /// Each condition and what it shows, then what none of them does.
    If(Vec<(Asked, Vec<Self>)>, Vec<Self>),
    For(Rows),
}

/// `{% for row in rows %}`: what each row shows, then what none does.
pub(crate) struct Rows {
    pub(crate) row: String,
    pub(crate) rows: Path,
    pub(crate) body: Vec<Node>,
    pub(crate) otherwise: Vec<Node>,
}

pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attributes: Vec<Attribute>,
    /// What the mail's styles say of it.
    pub(crate) style: Style,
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
                        style sub sup table tbody td tfoot th thead time tr u ul var wbr";

/// What a page of its own holds no more than a mail does: no client runs it, and a server
/// may refuse a mail for it.
const REFUSED: &str = "applet audio base button embed form frame frameset iframe input math object \
                       script select svg template textarea video";

/// The attributes a value may stand in: those saying one thing, and the addresses.
const VALUED: &str = "alt aria-label bgcolor colspan datetime dir height href lang rowspan src \
                      start title width";

const FRAMED: &str = "the framework writes it around every mail: a page of its own opens with \
                      `<!doctype html>`, before anything else";

pub(crate) fn is_among(names: &str, name: &str) -> bool {
    names.split_whitespace().any(|known| known == name)
}

/// Reads a template and the ones inside it.
pub(crate) struct Reader<'a> {
    /// The template of a name, sought from the one including it.
    pub(crate) find: &'a dyn Fn(&File, &str) -> std::io::Result<Rc<File>>,
    /// The templates inside the one read, the next one last: each `{{ content }}` is one.
    pub(crate) inner: Vec<Rc<File>>,
    /// What each `<style>` holds, and how deep its template stands in others.
    pub(crate) styles: Vec<(usize, At)>,
    /// The templates being read, the innermost last.
    pub(crate) files: Vec<Rc<File>>,
    pub(crate) at: usize,
    /// Whether what is read stands in a branch or a loop of its file.
    pub(crate) is_branch: bool,
}

impl Reader<'_> {
    /// Every node of `file`.
    pub(crate) fn read(&mut self, file: Rc<File>) -> Read<Vec<Node>> {
        self.files.push(file);
        let (at, is_branch) = (self.at, self.is_branch);
        (self.at, self.is_branch) = (0, false);
        let (nodes, stop) = self.nodes()?;
        self.files.pop();
        (self.at, self.is_branch) = (at, is_branch);
        if stop.said().is_empty() {
            return Ok(nodes);
        }
        Err(stop.refused(format!(
            "`{}` closes nothing here: a mail's tags are `if`, `elif`, `else`, `endif`, `for`, \
             `endfor` and `include`",
            stop.said()
        )))
    }

    fn file(&self) -> &Rc<File> {
        &self.files[self.files.len() - 1]
    }

    fn rest(&self) -> &str {
        &self.file().text[self.at..]
    }

    /// The next `length` bytes, read past.
    fn take(&mut self, length: usize) -> At {
        let (file, start) = (Rc::clone(self.file()), self.at);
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
                    let is_content = value.said() == "content";
                    match self.inner.pop_if(|_| is_content) {
                        Some(content) => nodes.extend(self.read(content)?),
                        None => nodes.push(Node::Value(expression::value(&value)?)),
                    }
                }
                [b'{', b'%', ..] => {
                    let tag = self.until("{%", "%}")?;
                    match word(&tag) {
                        "if" => nodes.push(self.branch(&tag)?),
                        "for" => nodes.push(self.rows(&tag)?),
                        "include" => nodes.extend(self.included(&tag)?),
                        _ => return Ok((nodes, tag)),
                    }
                }
                [b'<', b'/', ..] => return Ok((nodes, self.until("</", ">")?)),
                [b'<', b'!', ..] => nodes.extend(self.comment()?),
                [b'<', ..] => nodes.extend(self.element()?.map(Node::Element)),
                [_, words @ ..] => {
                    let end = words.iter().position(|byte| matches!(byte, b'<' | b'{'));
                    let words = self.take(1 + end.unwrap_or(words.len()));
                    nodes.push(Node::Raw(words.said().to_owned()));
                }
            }
        }
    }

    /// A comment, dropped with what it holds unless Outlook reads it; a page's doctype.
    fn comment(&mut self) -> Read<Option<Node>> {
        if !self.rest().starts_with("<!--") {
            let declared = self.until("<!", ">")?;
            return match self.file().is_free {
                true => Ok(Some(Node::Raw(declared.said().to_owned()))),
                false => Err(declared.refused(FRAMED)),
            };
        }
        let comment = self.until("<!--", "-->")?;
        let said = comment.said();
        if !said.starts_with("<!--[if") && !said.starts_with("<!--<![endif]") {
            return Ok(None);
        }
        if said.contains("{{") || said.contains("{%") {
            return Err(comment.refused("a comment Outlook reads holds no value and no tag"));
        }
        Ok(Some(Node::Raw(said.to_owned())))
    }

    /// The nodes of a branch, as [`nodes`](Self::nodes) reads them.
    fn inner(&mut self) -> Read<(Vec<Node>, At)> {
        let is_branch = std::mem::replace(&mut self.is_branch, true);
        let nodes = self.nodes()?;
        self.is_branch = is_branch;
        Ok(nodes)
    }

    fn branch(&mut self, opened: &At) -> Read<Node> {
        let (mut arms, mut otherwise) = (Vec::new(), None);
        let mut asked = Some(after(opened));
        loop {
            let (nodes, stop) = self.inner()?;
            match asked.take() {
                Some(at) => arms.push((expression::asked(&at)?, nodes)),
                None => otherwise = Some(nodes),
            }
            match (word(&stop), &otherwise) {
                ("endif", _) => return Ok(Node::If(arms, otherwise.unwrap_or_default())),
                ("elif", None) => asked = Some(after(&stop)),
                ("else", None) => {}
                _ => return Err(unclosed(opened, &stop)),
            }
        }
    }

    fn rows(&mut self, opened: &At) -> Read<Node> {
        let (row, rows) = expression::rows(&after(opened))?;
        let (body, mut stop) = self.inner()?;
        let mut otherwise = Vec::new();
        if word(&stop) == "else" {
            (otherwise, stop) = self.inner()?;
        }
        if word(&stop) != "endfor" {
            return Err(unclosed(opened, &stop));
        }
        Ok(Node::For(Rows {
            row,
            rows,
            body,
            otherwise,
        }))
    }

    fn included(&mut self, tag: &At) -> Read<Vec<Node>> {
        let name = after(tag);
        let named = name.said().trim_matches(['"', '\'']);
        let said = "a template beside this one, or in `src/mails`, is named here";
        if named.contains(['/', '\\']) {
            return Err(name.refused(said));
        }
        let file = (self.find)(self.file(), named)
            .map_err(|error| name.refused(format!("{said}: {error}")))?;
        if self.files.iter().any(|open| open.path == file.path) {
            return Err(name.refused("this template would include itself"));
        }
        self.read(file)
    }

    fn element(&mut self) -> Read<Option<Element>> {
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
        if !self.file().is_free && is_among("body head html title", &name) {
            return Err(opened.refused(FRAMED));
        }
        if !self.file().is_free && !is_among(ELEMENTS, &name) {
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
        if name == "style" {
            let is_free = self.file().is_free;
            let says = attributes.iter().find(|it| it.name != "type");
            if let Some(says) = says.filter(|_| !is_free) {
                return Err(says
                    .at
                    .refused("a `<style>` says all it does between its tags, `@media` included"));
            }
            if self.is_branch && !is_free {
                return Err(whole.refused(
                    "a `<style>` holds for the whole mail: a class is chosen by an `{% if %}` \
                     around the element",
                ));
            }
            self.at = start;
            let mut style = self.until(whole.said(), "</style>")?;
            (style.start, style.end) = (whole.end, style.end - "</style>".len());
            if let Some(at) = style.said().find("{{").or_else(|| style.said().find("{%")) {
                let value = style.part(at, at + 2);
                return Err(
                    value.refused("a style holds no value: it is written as the mail is compiled")
                );
            }
            if !is_free {
                self.styles
                    .push((self.files.len(), css::without_comments(&style)));
                return Ok(None);
            }
            let children = Some(vec![Node::Raw(style.said().to_owned())]);
            let style = Style::default();
            return Ok(Some(Element {
                name,
                attributes,
                style,
                children,
            }));
        }
        let mut children = None;
        if !is_among(VOID, &name) {
            let (nodes, stop) = self.nodes()?;
            if !word(&stop).eq_ignore_ascii_case(&format!("/{name}")) {
                return Err(unclosed(&whole, &stop));
            }
            children = Some(nodes);
        }
        let style = Style::default();
        Ok(Some(Element {
            name,
            attributes,
            style,
            children,
        }))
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
                "`{name}` holds no value: a style or a class is chosen by an `{{% if %}}` around \
                 the element"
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
        return Err(at.refused("a tag stands around an element, never inside one"));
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

/// What follows the word `tag` opens with.
fn after(tag: &At) -> At {
    let inside = inside(tag);
    let length = word(tag).len();
    inside.part(length, inside.said().len())
}

fn unclosed(opened: &At, stop: &At) -> Refused {
    let before = match stop.said() {
        "" => "the end of the file".to_owned(),
        said => format!("`{said}`, line {}", stop.line_column().0),
    };
    opened.refused(format!("`{}` is not closed before {before}", opened.said()))
}

impl Node {
    /// Each run of nodes it holds.
    pub(crate) fn runs(&mut self) -> Vec<&mut Vec<Self>> {
        match self {
            Self::Raw(_) | Self::Value(_) => Vec::new(),
            Self::Element(element) => element.children.iter_mut().collect(),
            Self::If(arms, otherwise) => {
                let arms = arms.iter_mut().map(|(_, nodes)| nodes);
                arms.chain([otherwise]).collect()
            }
            Self::For(rows) => vec![&mut rows.body, &mut rows.otherwise],
        }
    }
}

impl Element {
    /// The attribute `name`, taken out.
    pub(crate) fn take(&mut self, name: &str) -> Option<Attribute> {
        let at = self.attributes.iter().position(|it| it.name == name)?;
        Some(self.attributes.remove(at))
    }
}
