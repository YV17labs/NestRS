//! A template read as a tree: each element closed where it was opened, each branch ending
//! where it began, and a value standing only where it can write nothing but itself.

use std::path::PathBuf;
use std::rc::Rc;

use nest_rs_codegen::__private::mail_image;

use super::css::{self, Style};
use super::expression::{self, Asked, Path, Value};
use super::file::{At, File, Read, Refusals, Refused};

pub(crate) enum Node {
    /// HTML as the template writes it.
    Raw(String),
    Value(Value),
    /// One of an element the framework writes beside the template's.
    Attribute(Attribute),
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

#[derive(Clone)]
pub(crate) struct Attribute {
    pub(crate) name: String,
    /// What stands between its quotes.
    pub(crate) at: At,
    pub(crate) value: Vec<Piece>,
    /// What stands there in place of `value`, in an image's `src`.
    pub(crate) image: Option<Image>,
}

#[derive(Clone)]
pub(crate) enum Piece {
    /// As the template writes it.
    Raw(String),
    Value(Value),
}

/// What an `<img>` shows and the mail carries, or the whole address a field holds of one.
#[derive(Clone)]
pub(crate) enum Image {
    /// The name of a file, and where it is.
    File(String, PathBuf),
    Field(Value),
}

/// What HTML never closes.
const VOID: &str = "br col hr img link meta wbr";

/// What a mail is written with: what every large client shows (caniemail.com).
const ELEMENTS: &str = "a abbr address b blockquote br caption cite code col colgroup dd del div dl dt em \
                        h1 h2 h3 h4 h5 h6 hr i img ins kbd li mark ol p pre q s small span strong \
                        style sub sup table tbody td tfoot th thead time tr u ul var wbr";

/// What a page of its own holds no more than a mail does: no client runs it, and a server
/// may refuse a mail for it.
const REFUSED: &str = "applet audio base button embed form frame frameset iframe input math object \
                       script select svg template textarea video";

/// What an image says, and why.
const UNSAID: [(&str, &str); 3] = [
    (
        "src",
        "names it, `logo.png` beside this template, or is its whole address",
    ),
    (
        "alt",
        "says what it shows, to a reader shown no image and in the mail's text",
    ),
    (
        "width",
        "holds it to its size, or Outlook shows every pixel of it",
    ),
];

/// The attributes a value may stand in: those saying one thing, and the addresses.
const VALUED: &str = "alt aria-label bgcolor colspan datetime dir height href lang rowspan src \
                      start title width";

/// The attributes holding an address.
pub(crate) const ADDRESSES: &str = "background href src";

/// What is written otherwise between quotes, the entity of the others last.
pub(crate) const ENTITIES: [(&str, &str); 4] = [
    ("&quot;", "\""),
    ("&#39;", "'"),
    ("&apos;", "'"),
    ("&amp;", "&"),
];

const FRAMED: &str = "the framework writes it around every mail: a page of its own opens with \
                      `<!doctype html>`, before anything else";

const HTML: &str = "HTML the app made is written `{{ body|safe }}`";
const LOOP: &str = "a loop is written `{% for post in posts %}…{% endfor %}`";
const CONDITION: &str = "a condition is written `{% if note %}…{% endif %}`";
const ELIF: &str = "another condition is written `{% elif count > 1 %}`";
const LAYOUT: &str = "a mail stands in the layout, `src/mails/layout.html`, where it writes \
                      `{{ content }}`";

const LANGUAGE: &str = "a mail is written whole in each language, `welcome.en.html` and \
                        `welcome.fr.html`, where its `subject` is a `t!(…)`";

const IMAGE: &str = "an image beside the template is shown by its name, `<img src=\"logo.png\" \
                     alt=\"Acme\" width=\"120\">`";

/// What other engines write, its spaces left out, and what is written here.
const ELSEWHERE: [(&str, &str); 24] = [
    ("{{{", HTML),
    ("{!!", HTML),
    ("{{#each", LOOP),
    ("@foreach(", LOOP),
    ("{{#", CONDITION),
    ("@if(", CONDITION),
    (
        "{{/",
        "a condition ends with `{% endif %}`, and a loop with `{% endfor %}`",
    ),
    (
        "{{>",
        "another template is written `{% include \"footer.html\" %}`",
    ),
    ("{{!", "a note is written `{# a note #}`"),
    ("{{asset(", IMAGE),
    ("{{message.embed(", IMAGE),
    ("{{$message->embed(", IMAGE),
    ("{{email.image(", IMAGE),
    // But a bare `{% else %}`.
    ("{%else", ELIF),
    ("{%elsif", ELIF),
    ("{%extends", LAYOUT),
    ("{%blocktrans", LANGUAGE),
    ("{%endblocktrans", LANGUAGE),
    ("{%block", LAYOUT),
    ("{%endblock", LAYOUT),
    ("{%trans", LANGUAGE),
    ("{%endtrans", LANGUAGE),
    ("@lang(", LANGUAGE),
    (
        "{%set",
        "what is worked out is another field of the mail, set in Rust",
    ),
];

pub(crate) const WHOLE: &str = "a whole page, `<!doctype html>` first, stands in no other: the \
                                framework writes the doctype, the `<html>` and the `<body>` \
                                around it";

pub(crate) fn is_among(names: &str, name: &str) -> bool {
    names.split_whitespace().any(|known| known == name)
}

/// What `said`, between quotes, says.
pub(crate) fn decoded(said: &str) -> String {
    let decode = |said: String, (entity, is): &(&str, &str)| said.replace(entity, is);
    ENTITIES.iter().fold(said.to_owned(), decode)
}

/// Reads a template and the ones inside it.
pub(crate) struct Reader<'a> {
    /// The template of a name, sought from the one including it.
    pub(crate) find: &'a dyn Fn(&File, &str) -> std::io::Result<Rc<File>>,
    /// Where the image of a name is, sought from the template showing it.
    pub(crate) image: &'a dyn Fn(&File, &str) -> std::io::Result<PathBuf>,
    /// The templates inside the one read, the next one last: each `{{ content }}` is one.
    pub(crate) inner: Vec<Rc<File>>,
    /// What each `<style>` holds, and how deep its template stands in others.
    pub(crate) styles: Vec<(usize, At)>,
    /// The templates being read, the innermost last.
    pub(crate) files: Vec<Rc<File>>,
    pub(crate) at: usize,
    /// Whether what is read stands in a branch or a loop of its file.
    pub(crate) is_branch: bool,
    /// The fields of the mail.
    pub(crate) fields: &'a [String],
    /// What is refused and read past.
    pub(crate) refusals: &'a Refusals,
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

    /// The tag or the value `open`, which stands next, opens and `close` ends, or nothing
    /// where it is another engine's.
    fn tag(&mut self, open: &str, close: &str) -> Read<Option<At>> {
        let tag = self.until(open, close)?;
        Ok(self.is_ours(&tag).then_some(tag))
    }

    /// Whether `tag` is no other engine's, then refused; so is the dash one writes in ours.
    fn is_ours(&self, tag: &At) -> bool {
        let is_ours = !self.is_elsewhere(tag);
        if is_ours && inside(tag).said() != tag.part(2, tag.said().len() - 2).said() {
            let said = "a tag is written without a dash: HTML reads any spaces as one";
            self.refusals.say(tag.refused(said));
        }
        is_ours
    }

    /// Whether `at` opens with what another engine writes, then refused.
    fn is_elsewhere(&self, at: &At) -> bool {
        let said: String = at.said().split_whitespace().collect();
        let mut known = ELSEWHERE.iter();
        let known = known.find(|(mark, _)| said.starts_with(mark));
        let known = known.filter(|_| !matches!(said.as_str(), "{%else%}" | "{%else-%}"));
        if let Some((_, here)) = known {
            self.refusals.say(at.refused(*here));
        }
        known.is_some()
    }

    /// Refuse what `words` writes as itself and was meant to write a value.
    fn check(&self, words: &At) {
        let said = words.said();
        for (open, _) in said.match_indices(['{', '@']) {
            let left = &said[open..];
            let named = left.strip_prefix('{').and_then(|it| it.split_once('}'));
            let named = named.map(|(named, _)| (named, named.split(':').next().unwrap_or(named)));
            match named {
                Some((all, name)) if self.fields.iter().any(|field| field == name.trim()) => {
                    let at = words.part(open, open + all.len() + 2);
                    self.refusals.say(at.refused(format!(
                        "`{}` is sent as these words: a field is written `{{{{ {} }}}}`",
                        at.said(),
                        name.trim()
                    )));
                }
                _ => {
                    self.is_elsewhere(&words.part(open, said.len()));
                }
            }
        }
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
                    let Some(value) = self.tag("{{", "}}")? else {
                        continue;
                    };
                    let value = inside(&value);
                    let is_content = value.said() == "content";
                    match self.inner.pop_if(|_| is_content) {
                        Some(content) => nodes.extend(self.read(content)?),
                        None => {
                            let value = self.refusals.kept(expression::value(&value));
                            nodes.extend(value.map(Node::Value));
                        }
                    }
                }
                [b'{', b'%', ..] => {
                    let Some(tag) = self.tag("{%", "%}")? else {
                        continue;
                    };
                    match word(&tag) {
                        "if" => nodes.push(self.branch(&tag)?),
                        "for" => nodes.extend(self.rows(&tag)?),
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
                    self.check(&words);
                    nodes.push(Node::Raw(words.said().to_owned()));
                }
            }
        }
    }

    /// A comment, dropped with what it holds unless Outlook reads it; a page's doctype.
    fn comment(&mut self) -> Read<Option<Node>> {
        if !self.rest().starts_with("<!--") {
            let declared = self.until("<!", ">")?;
            if !self.file().is_free {
                self.refusals.say(declared.refused(FRAMED));
            }
            return Ok(Some(Node::Raw(declared.said().to_owned())));
        }
        let comment = self.until("<!--", "-->")?;
        let said = comment.said();
        if !said.starts_with("<!--[if") && !said.starts_with("<!--<![endif]") {
            return Ok(None);
        }
        if ["{{", "{%", "{#"].iter().any(|open| said.contains(open)) {
            let said = "a comment Outlook reads holds no value, no tag and no note";
            self.refusals.say(comment.refused(said));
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
        let mut asked = Some(self.asked(opened));
        loop {
            let (nodes, stop) = self.inner()?;
            match asked.take() {
                Some(asked) => arms.extend(asked.map(|asked| (asked, nodes))),
                None => otherwise = Some(nodes),
            }
            match (word(&stop), &otherwise) {
                ("endif", _) => return Ok(Node::If(arms, otherwise.unwrap_or_default())),
                ("elif", None) => asked = Some(self.asked(&stop)),
                ("else", None) => {}
                _ => return Err(unclosed(opened, &stop)),
            }
        }
    }

    fn asked(&self, tag: &At) -> Option<Asked> {
        self.refusals.kept(expression::asked(&after(tag)))
    }

    fn rows(&mut self, opened: &At) -> Read<Option<Node>> {
        let rows = self.refusals.kept(expression::rows(&after(opened)));
        let (body, mut stop) = self.inner()?;
        let mut otherwise = Vec::new();
        if word(&stop) == "else" {
            (otherwise, stop) = self.inner()?;
        }
        if word(&stop) != "endfor" {
            return Err(unclosed(opened, &stop));
        }
        Ok(rows.map(|(row, rows)| {
            Node::For(Rows {
                row,
                rows,
                body,
                otherwise,
            })
        }))
    }

    /// The nodes of the template `tag` includes, none where it is refused.
    fn included(&mut self, tag: &At) -> Read<Vec<Node>> {
        let file = self.refusals.kept(self.sought(&after(tag)));
        file.map_or(Ok(Vec::new()), |file| self.read(file))
    }

    fn sought(&self, name: &At) -> Read<Rc<File>> {
        let named = name.said().trim_matches(['"', '\'']);
        let said = "a template beside this one, or in `src/mails`, is named here, `footer.html`";
        if named.contains(['/', '\\']) || !named.ends_with(".html") {
            return Err(name.refused(said));
        }
        let mut file = (self.find)(self.file(), named)
            .map_err(|error| name.refused(format!("{said}: {error}")))?;
        if self.files.iter().any(|open| open.path == file.path) {
            return Err(name.refused("this template would include itself"));
        }
        if file.is_free {
            return Err(name.refused(WHOLE));
        }
        // Read as what it stands in is.
        Rc::make_mut(&mut file).is_free = self.file().is_free;
        Ok(file)
    }

    fn element(&mut self) -> Read<Option<Element>> {
        let start = self.at;
        let rest = &self.rest()[1..];
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | ':'));
        let length = end.unwrap_or(rest.len());
        let opened = self.take(1 + length);
        let name = opened.said()[1..].to_ascii_lowercase();
        if name.is_empty() {
            self.refusals.say(opened.refused(
                "`<` opens an element, whose name follows it and is no value's: the character is \
                 written `&lt;`",
            ));
            return Ok(None);
        }
        let (is_free, is_refused) = (self.file().is_free, is_among(REFUSED, &name));
        let refused = match name.as_str() {
            _ if is_refused => Some(format!(
                "a mail holds no `<{name}>`: no client runs one, and a server may refuse a mail \
                 for it"
            )),
            _ if is_free || is_among(ELEMENTS, &name) => None,
            "body" | "head" | "html" | "title" => Some(FRAMED.to_owned()),
            _ => Some(format!(
                "a mail holds no `<{name}>`, which Gmail, Outlook or Yahoo drops, its style \
                 with it: a `<div>` holds a block, and a `<span>` some words"
            )),
        };
        if let Some(said) = refused {
            self.refusals.say(opened.refused(said));
        }
        let (mut attributes, mut refused): (Vec<Attribute>, _) = (Vec::new(), Vec::new());
        self.space();
        while !self.takes(">") {
            if self.takes("/") {
                continue;
            }
            let attribute = self.attribute(&opened)?;
            self.space();
            let attribute = match attribute {
                Ok(attribute) => attribute,
                Err(name) => {
                    refused.push(name);
                    continue;
                }
            };
            if attributes.iter().any(|it| it.name == attribute.name) {
                let said = format!("`{}` says `{}` twice", opened.said(), attribute.name);
                self.refusals.say(attribute.at.refused(said));
                continue;
            }
            attributes.push(attribute);
        }
        if is_refused {
            // What it holds is no HTML of a mail, a script's last of all.
            let close = format!("</{name}>");
            let end = self.rest().to_ascii_lowercase().find(&close);
            self.at += end.map_or(0, |end| end + close.len());
            return Ok(None);
        }
        let whole = At {
            start,
            end: self.at,
            ..opened
        };
        if name == "img" && !is_free {
            let names = attributes.iter().map(|it| &it.name).chain(&refused);
            for (missing, why) in UNSAID {
                if names.clone().all(|name| name != missing) {
                    let said = format!("this image has no `{missing}`, which {why}");
                    self.refusals.say(whole.refused(said));
                }
            }
        }
        if name == "style" {
            self.at = start;
            let mut style = self.until(whole.said(), "</style>")?;
            (style.start, style.end) = (whole.end, style.end - "</style>".len());
            let plain = css::plain(&style, self.refusals);
            if is_free {
                return Ok(Some(Element {
                    name,
                    attributes,
                    style: Style::default(),
                    children: Some(vec![Node::Raw(style.said().to_owned())]),
                }));
            }
            if let Some(says) = attributes.iter().find(|it| it.name != "type") {
                self.refusals.say(
                    says.at.refused(
                        "a `<style>` says all it does between its tags, `@media` included",
                    ),
                );
            }
            if self.is_branch {
                self.refusals.say(whole.refused(
                    "a `<style>` holds for the whole mail: a class is chosen by an `{% if %}` \
                     around the element",
                ));
            }
            self.styles.push((self.files.len(), plain));
            return Ok(None);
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

    /// The image `name`, shown at `at` by its file, which is sent with the mail.
    fn file_shown(&self, at: &At, name: &str) -> Read<Image> {
        let said = "an image beside this template, or in `src/mails`, is named here";
        if name.contains(['/', '\\', ':']) {
            return Err(at.refused(format!(
                "{said}, a PNG, a JPEG or a GIF, or its whole address, `https://` first"
            )));
        }
        let found = (self.image)(self.file(), name);
        let read = found.and_then(|path| Ok((std::fs::read(&path)?, path)));
        let (content, path) = read.map_err(|error| at.refused(format!("{said}: {error}")))?;
        mail_image(&content).map_err(|why| at.refused(format!("`{name}` {why}")))?;
        Ok(Image::File(name.to_owned(), path))
    }

    /// The attribute standing next, or its name where it is refused and read past.
    fn attribute(&mut self, element: &At) -> Read<Result<Attribute, String>> {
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
        let refused = match name.as_str() {
            "classname" => Some("HTML's own word is `class`".to_owned()),
            "srcset" => Some(
                "no mail client reads `srcset`: one image is twice as wide as its `width` says"
                    .to_owned(),
            ),
            _ if name.starts_with("on") => Some(format!(
                "`{name}` holds a script, which no mail client runs"
            )),
            _ => None,
        };
        let is_refused = refused.is_some();
        if let Some(said) = refused {
            self.refusals.say(named.refused(said));
        }
        self.space();
        if !self.takes("=") {
            return Ok(match is_refused {
                true => Err(name),
                false => Ok(Attribute {
                    name,
                    at: named,
                    value: Vec::new(),
                    image: None,
                }),
            });
        }
        self.space();
        let quote = match self.rest().as_bytes().first() {
            Some(b'"') => "\"",
            Some(b'\'') => "'",
            _ => {
                if !is_refused {
                    self.refusals.say(named.refused(format!(
                        "`{name}` is written between quotes, `{name}=\"…\"`"
                    )));
                }
                if self.rest().starts_with("{{") {
                    self.until("{{", "}}")?;
                }
                let end = self.rest().find(|c: char| c.is_whitespace() || c == '>');
                self.at += end.unwrap_or_default();
                return Ok(Err(name));
            }
        };
        let whole = self.until(quote, quote)?;
        let at = At {
            start: whole.start + 1,
            end: whole.end - 1,
            ..whole
        };
        if is_refused {
            return Ok(Err(name));
        }
        let Some(value) = self.refusals.kept(self.pieces(&name, &at)).flatten() else {
            return Ok(Err(name));
        };
        let is_image = name == "src" && element.said().eq_ignore_ascii_case("<img");
        let image = match value.as_slice() {
            [Piece::Value(value)] if is_image && value.spec.is_empty() => {
                Some(Image::Field(value.clone()))
            }
            [Piece::Raw(file)] if is_image && !is_on_web(file) => {
                match self.refusals.kept(self.file_shown(&at, file)) {
                    None => return Ok(Err(name)),
                    file => file,
                }
            }
            [Piece::Raw(opens), _, ..] if is_image && !is_on_web(opens) => {
                self.refusals.say(at.refused(
                    "no value names an image beside this template: a `MailAttachment` is shown by \
                     `src=\"{{ map }}\"`, and one of several files by an `{% if %}` around each \
                     `<img>`",
                ));
                return Ok(Err(name));
            }
            _ => None,
        };
        Ok(Ok(Attribute {
            name,
            at,
            value,
            image,
        }))
    }

    /// What the attribute `name` says at `at`, its values apart, or nothing where one is
    /// another engine's.
    fn pieces(&self, name: &str, at: &At) -> Read<Option<Vec<Piece>>> {
        let (said, mut is_ours) = (at.said(), true);
        let (mut pieces, mut read) = (Vec::new(), 0);
        while let Some(open) = said[read..].find("{{").map(|open| read + open) {
            let Some(close) = said[open..].find("}}").map(|close| open + close) else {
                let opened = at.part(open, open + 2);
                return Err(opened.refused("`}}` never ends what is opened here"));
            };
            let whole = at.part(open, close + 2);
            pieces.extend(self.words(at, read, open));
            if !is_among(VALUED, name) {
                return Err(whole.refused(format!(
                    "`{name}` holds no value: a style or a class is chosen by an `{{% if %}}` \
                     around the element"
                )));
            }
            read = close + 2;
            if !self.is_ours(&whole) {
                is_ours = false;
                continue;
            }
            let value = expression::value(&inside(&whole))?;
            if value.is_safe {
                return Err(whole.refused("`safe` writes HTML, which no attribute holds"));
            }
            pieces.push(Piece::Value(value));
        }
        pieces.extend(self.words(at, read, said.len()));
        if said.contains("{%") || said.contains("{#") {
            return Err(at.refused("a tag or a note stands around an element, never inside one"));
        }
        if is_among(ADDRESSES, name) && adds_to_host(&pieces) {
            return Err(at.refused(
                "a value stands against the host here, which it could make another site's: it is \
                 written after a `/`, or before a `.`",
            ));
        }
        Ok(is_ours.then_some(pieces))
    }

    /// What an attribute writes itself from `start` to `end`.
    fn words(&self, at: &At, start: usize, end: usize) -> Option<Piece> {
        self.check(&at.part(start, end));
        let said = &at.said()[start..end];
        (!said.is_empty()).then(|| Piece::Raw(said.to_owned()))
    }
}

/// Whether a value adds to the host the template names: `https://acme.test{{ path }}` leads to
/// `acme.test.evil.test` where it says so.
fn adds_to_host(pieces: &[Piece]) -> bool {
    const VALUE: char = '\0';
    let mut address = String::new();
    for piece in pieces {
        match piece {
            Piece::Raw(raw) => address += &decoded(raw),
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

fn is_on_web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

/// What stands between the braces of `whole`, without the dash another engine writes there.
fn inside(whole: &At) -> At {
    let said = &whole.said()[2..whole.said().len() - 2];
    let start = 2 + usize::from(said.starts_with('-'));
    let end = 2 + said.len() - usize::from(said.ends_with('-'));
    whole.part(start, end.max(start))
}

/// The word a tag opens with, `if`, `/p` for `</p>`, and nothing at the end of a file.
fn word(tag: &At) -> &str {
    let said = tag.said();
    let said = said.strip_prefix("{%").or(said.strip_prefix('<'));
    let said = said.unwrap_or_default();
    let said = said.strip_suffix("%}").or(said.strip_suffix('>'));
    said.unwrap_or_default()
        .trim_start_matches('-')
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
            Self::Raw(_) | Self::Value(_) | Self::Attribute(_) => Vec::new(),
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
    pub(crate) fn attribute(&self, name: &str) -> Option<&Attribute> {
        self.attributes.iter().find(|it| it.name == name)
    }

    /// The attribute `name`, taken out.
    pub(crate) fn take(&mut self, name: &str) -> Option<Attribute> {
        let at = self.attributes.iter().position(|it| it.name == name)?;
        Some(self.attributes.remove(at))
    }
}
