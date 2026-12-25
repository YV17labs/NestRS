//! A mail's HTML in plain words, for a reader shown none of it: its text as a browser hands
//! it over (`innerText`, WHATWG HTML 3.2.8), with where each link goes, the words an image
//! stands for, and the mark of each item and of each line quoted.

use html5gum::{DefaultEmitter, HtmlString, StartTag, Token, Tokenizer};

type Tag = StartTag<()>;

/// The elements a line stands between and the words around them, then those a blank one
/// does.
const BLOCKS: [&str; 2] = [
    "address article aside body caption center dd div dt figcaption figure footer header li main \
     nav section tr",
    "blockquote dl h1 h2 h3 h4 h5 h6 hr ol p pre table ul",
];

/// The elements HTML never closes.
const VOID: &str = "area base br col embed hr img input link meta source track wbr";

/// The elements whose words are for no reader.
const UNSAID: &str = "script style template title";

/// The elements an author may leave open, which the next one of a kind closes (WHATWG HTML
/// 13.1.2.4).
const LEFT_OPEN: [&str; 5] = ["dd dt", "li", "p", "td th", "tr"];

/// Those holding lists, rows or lines of their own.
const NESTS: &str = "blockquote dl ol table ul";

/// How many elements deep a page is followed, as in browsers, and how many marks a line
/// opens with, so a page nobody closed is said in no more than a multiple of its length.
const DEPTH: usize = 512;
const MARKS: usize = 16;

/// What `html` says.
pub(crate) fn text(html: &str) -> String {
    let mut plain = Plain::default();
    let mut tokens = tokens(html);
    while let Some(token) = tokens.next() {
        match token {
            Token::String(words) => plain.words(&words),
            Token::EndTag(tag) => plain.close(&said(&tag.name)),
            Token::StartTag(tag) if !is_unsaid(&tag) => plain.open(&tag),
            Token::StartTag(tag) => {
                let mut depth = usize::from(!is_among(VOID, &said(&tag.name)));
                while depth > 0
                    && let Some(token) = tokens.next()
                {
                    match token {
                        Token::StartTag(inner) if inner.name == tag.name => depth += 1,
                        Token::EndTag(inner) if inner.name == tag.name => depth -= 1,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    plain.text
}

/// Where the first link of `html` saying `words` goes, however they are spaced.
pub(crate) fn link(html: &str, words: &str) -> Option<String> {
    let mut tokens = tokens(html);
    while let Some(token) = tokens.next() {
        let Token::StartTag(tag) = token else {
            continue;
        };
        let address = attribute(&tag, "href").filter(|_| *tag.name == b"a");
        let Some(address) = address else { continue };
        let mut plain = Plain::default();
        for token in tokens.by_ref() {
            match token {
                Token::String(words) => plain.words(&words),
                Token::StartTag(tag) => plain.open(&tag),
                Token::EndTag(tag) if *tag.name == b"a" => break,
                Token::EndTag(tag) => plain.close(&said(&tag.name)),
                _ => {}
            }
        }
        if plain.text.split_whitespace().eq(words.split_whitespace()) {
            return Some(address);
        }
    }
    None
}

/// The language the page `html` says it is in, where it is written as a tag is (RFC 5646).
pub(crate) fn language(html: &str) -> Option<String> {
    let page = tokens(html).find_map(|token| match token {
        Token::StartTag(tag) if *tag.name == b"html" => Some(tag),
        _ => None,
    });
    let is_written = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    let tag = attribute(&page?, "lang")?;
    (!tag.is_empty() && tag.bytes().all(is_written)).then_some(tag)
}

fn tokens(html: &str) -> impl Iterator<Item = Token> {
    let mut emitter = DefaultEmitter::default();
    // What a style holds is no tag.
    emitter.naively_switch_states(true);
    Tokenizer::new_with_emitter(html, emitter).flatten()
}

fn said(bytes: &HtmlString) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// What the attribute `name` of `tag` says.
fn attribute(tag: &Tag, name: &str) -> Option<String> {
    tag.attributes.get(name.as_bytes()).map(|value| said(value))
}

fn is_unsaid(tag: &Tag) -> bool {
    let style = attribute(tag, "style").unwrap_or_default();
    let style = style.replace(' ', "").to_lowercase();
    let is_hidden = attribute(tag, "hidden").is_some()
        || style.contains("display:none")
        || style.contains("visibility:hidden");
    is_hidden || is_among(UNSAID, &said(&tag.name))
}

fn is_among(names: &str, name: &str) -> bool {
    names.split_whitespace().any(|known| known == name)
}

/// A page being said.
#[derive(Default)]
struct Plain {
    text: String,
    open: Vec<Open>,
    /// How many lines below the last words the next ones stand.
    lines: usize,
    /// What keeps them apart on one line.
    between: &'static str,
}

/// An element not closed yet, and what is said for it.
#[derive(Default)]
struct Open {
    name: String,
    /// Where what it holds starts.
    start: usize,
    /// The mark of an item nothing was said of yet.
    mark: Option<String>,
    /// What each line in it starts with, the marked one aside.
    each: String,
    /// The number of its next item, or cell, where they count.
    number: Option<usize>,
    /// Where it goes.
    address: Option<String>,
    /// Whether it holds lists, rows or lines of its own.
    is_nest: bool,
}

impl Plain {
    fn open(&mut self, tag: &Tag) {
        let name = said(&tag.name);
        let kind = LEFT_OPEN.into_iter().find(|kind| is_among(kind, &name));
        if let Some(at) = kind.and_then(|kind| self.nearest(kind)) {
            self.close_from(at);
        }
        self.apart(&name);
        let start = self.text.len();
        let mut open = Open {
            start,
            is_nest: is_among(NESTS, &name),
            ..Open::default()
        };
        match name.as_str() {
            "br" => self.lines += 1,
            "table" => {
                let is_layout =
                    attribute(tag, "role").is_some_and(|role| is_among("none presentation", &role));
                open.number = (!is_layout).then_some(0);
            }
            "tr" => {
                let table = self.open.iter().rfind(|open| open.name == "table");
                open.number = table.and_then(|table| table.number);
            }
            "td" | "th" => self.cell(),
            "img" => self.words(attribute(tag, "alt").unwrap_or_default().as_bytes()),
            "hr" => {
                self.words(b"---");
                self.apart("hr");
            }
            "a" => open.address = attribute(tag, "href"),
            "blockquote" => open.each = "> ".to_owned(),
            "ol" => {
                let start = attribute(tag, "start").and_then(|start| start.parse().ok());
                open.number = Some(start.unwrap_or(1));
            }
            "li" => {
                let list = self
                    .open
                    .iter_mut()
                    .rfind(|open| is_among("ol ul", &open.name));
                let number = list.and_then(|list| list.number.as_mut());
                let mark = number.map_or("- ".to_owned(), |number| {
                    *number += 1;
                    format!("{}. ", *number - 1)
                });
                open.each = " ".repeat(mark.len());
                open.mark = Some(mark);
            }
            _ => {}
        }
        if !is_among(VOID, &name) && self.open.len() < DEPTH {
            self.open.push(Open { name, ..open });
        }
    }

    /// Start a cell: a tab stands before each but the first of its row, an empty one's too,
    /// and between the words alone in a table that only lays out.
    fn cell(&mut self) {
        let row = self.nearest("tr").map(|at| &mut self.open[at]);
        let Some(number) = row.and_then(|row| row.number.as_mut()) else {
            self.between = "\t";
            return;
        };
        *number += 1;
        if *number > 1 {
            self.between = "";
            self.say('\t');
        }
    }

    /// The innermost open element among `names`, in the innermost list, table or quote.
    fn nearest(&self, names: &str) -> Option<usize> {
        let stops = |open: &Open| open.is_nest || is_among(names, &open.name);
        let at = self.open.iter().rposition(stops)?;
        (!self.open[at].is_nest).then_some(at)
    }

    fn close(&mut self, name: &str) {
        if let Some(at) = self.open.iter().rposition(|open| open.name == name) {
            self.close_from(at);
        }
        self.apart(name);
    }

    /// Close the element at `at` and what it holds, saying where each link goes.
    fn close_from(&mut self, at: usize) {
        while self.open.len() > at {
            let Some(open) = self.open.pop() else { return };
            let Some((scheme, bare)) = open.address.as_deref().and_then(|it| it.split_once(':'))
            else {
                continue;
            };
            let words = self.text[open.start..].trim_end_matches('/');
            if words.trim().is_empty() {
                // An image without words, or none.
                self.words(format!("{scheme}:{bare}").as_bytes());
            } else if !words.ends_with(bare.trim_matches('/')) {
                // Between the marks a client reads an address in (RFC 3986, appendix C).
                self.text += &format!(" <{scheme}:{bare}>");
            }
        }
    }

    /// Keep what the element `name` holds below what stands before it, and above what
    /// stands after.
    fn apart(&mut self, name: &str) {
        let lines = BLOCKS.iter().position(|blocks| is_among(blocks, name));
        // A list in another is no paragraph of it.
        let is_in_list = is_among("ol ul", name) && self.open.iter().any(|open| open.name == "li");
        let lines = if is_in_list {
            1
        } else {
            lines.map_or(0, |at| at + 1)
        };
        self.lines = self.lines.max(lines);
    }

    fn words(&mut self, words: &[u8]) {
        // Its spaces are kept, but the lines it opens with.
        let pre = self
            .open
            .iter()
            .find(|open| open.name == "pre")
            .map(|open| open.start);
        for c in String::from_utf8_lossy(words).chars() {
            match (c, pre) {
                ('\n', Some(start)) => self.lines += usize::from(self.text.len() > start),
                (' ' | '\t' | '\n' | '\r' | '\x0c', None) if self.between.is_empty() => {
                    self.between = " ";
                }
                (' ' | '\t' | '\n' | '\r' | '\x0c', None) => {}
                _ => self.say(c),
            }
        }
    }

    fn say(&mut self, c: char) {
        if self.lines > 0 || self.text.is_empty() {
            let lines = if self.text.is_empty() { 0 } else { self.lines };
            self.text.extend(std::iter::repeat_n('\n', lines));
            let marked = self.open.iter_mut().filter(|open| !open.each.is_empty());
            for open in marked.take(MARKS) {
                self.text += open.mark.take().as_ref().unwrap_or(&open.each);
            }
        } else {
            self.text += self.between;
        }
        (self.lines, self.between) = (0, "");
        self.text.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_said_as_it_reads() {
        for (html, said) in [
            // Its blocks, and its lines.
            (
                "<h1>One</h1><p>Two</p><div>Three</div><div>Four</div>",
                "One\n\nTwo\n\nThree\nFour",
            ),
            ("  <p> One\n  two <b> three</b></p>\n\n", "One two three"),
            ("<p>One<br>two<br><br>three</p>", "One\ntwo\n\nthree"),
            (
                "One<!-- two --> three<style>p > b { }</style><title>four</title>",
                "One three",
            ),
            // What its author typed for the page alone.
            (
                "<div style=\"display: none\">Peek<div>a</div></div><i hidden>boo</i>Hello",
                "Hello",
            ),
            ("<img src=x style=\"display:none\" alt=pixel>Hello", "Hello"),
            (
                "<b style=\"DISPLAY: None\">boo</b><b style=\"visibility:hidden\">boo</b>Hello",
                "Hello",
            ),
            // Characters.
            (
                "caf&eacute; &amp; cr&egrave;me &mdash; 5&nbsp;&euro; &#128640;",
                "café & crème — 5\u{a0}€ 🚀",
            ),
            (
                "&amp;lt;b&amp;gt; 1 < 2 && 3 > 2 &nope;",
                "&lt;b&gt; 1 < 2 && 3 > 2 &nope;",
            ),
            // A `<pre>` keeps its lines and its spaces.
            (
                "<p>So:</p><pre>\nfn main() {\n    run();\n\n}\n</pre><p>Done</p>",
                "So:\n\nfn main() {\n    run();\n\n}\n\nDone",
            ),
            // Lists.
            (
                "<ul><li>One</li><li><p>Two</p><p>More</p></li></ul>",
                "- One\n\n- Two\n\n  More",
            ),
            (
                "<ol start=9><li>One</li><li>Two<ul><li>In</li></ul></li></ol>end",
                "9. One\n10. Two\n    - In\n\nend",
            ),
            (
                "<ul>\n  <li></li>\n  <li>\n    One\n  </li>\n</ul>",
                "- One",
            ),
            (
                "<p>It said:</p><blockquote><p>One</p><p>two<br>three</p></blockquote>",
                "It said:\n\n> One\n\n> two\n> three",
            ),
            // Tables: a cell stands on its row's line.
            (
                "<table><tr><th>Item</th><th>Price</th></tr>\n<tr> <td>Tea</td> <td>3 €</td> </tr></table>",
                "Item\tPrice\nTea\t3 €",
            ),
            // One tab a cell, an empty one too, but in a table that only lays out.
            (
                "<table><tr><td></td><td>b</td><td></td><td>d</td></tr><tr><td>a</td><td></td></tr></table>x",
                "\tb\t\td\na\t\n\nx",
            ),
            (
                "<table role=\"presentation\"><tr><td></td><td>b</td><td></td><td>d</td></tr></table>",
                "b\td",
            ),
            // What HTML lets its author leave open.
            (
                "<ul><li>One<li>Two<ul><li>In<li>there</ul><li>Three</ul>end",
                "- One\n- Two\n  - In\n  - there\n- Three\n\nend",
            ),
            (
                "<blockquote><p>One<p>two</blockquote><dl><dt>a<dd>b<dt>c<dd>d</dl>",
                "> One\n\n> two\n\na\nb\nc\nd",
            ),
            (
                "<table><tr><td>a<td>b<tr><td><ul><li>c</ul><td>d</table>",
                "a\tb\n\n- c\n\n\td",
            ),
            // Links and images.
            (
                "<a href=\"https://acme.test/a?b=1&amp;c=2\">Read<br>it</a>.",
                "Read\nit <https://acme.test/a?b=1&c=2>.",
            ),
            (
                "<a href=\"https://acme.test/\">https://acme.test</a> <a href=\"https://acme.test/\">acme.test</a>",
                "https://acme.test acme.test",
            ),
            (
                "Write to <a href=\"mailto:ada@acme.test\">ada@acme.test</a> or <a href=\"tel:+33\">us</a>",
                "Write to ada@acme.test or us <tel:+33>",
            ),
            (
                "<a href=\"https://acme.test/\"><img src=x alt=\"Acme\"></a> <img src=y alt=\"\"><a href=\"https://acme.test/\"><img src=z></a> end",
                "Acme <https://acme.test/> https://acme.test/ end",
            ),
            ("<a href=\"#top\">Top</a> <a>none</a>", "Top none"),
            ("One<hr>two", "One\n\n---\n\ntwo"),
            // What nothing closes, and what nothing opened.
            (
                "<p>One<p>Two</b></i></p></div>three<a href=\"https://x",
                "One\n\nTwo\n\nthree",
            ),
            ("One<!-- never ended", "One"),
            ("", ""),
        ] {
            assert_eq!(text(html), said, "{html}");
        }
    }

    /// `{{ body|safe }}` may hold a page somebody else wrote.
    #[test]
    fn a_page_is_said_in_no_more_than_it_holds() {
        for (opens, repeated) in [
            ("<ul>", "<li>word"),
            ("<ol>", "<li>word"),
            ("<blockquote>", "<p>word"),
            ("<table>", "<tr><td>word<td>word"),
            ("<dl>", "<dt>word<dd>word"),
            ("", "<ul><li>word"),
            ("", "<blockquote>word"),
            ("", "<b><i><u>word<br>"),
            ("<p>", "<a href=\"https://acme.test/\">word<p>"),
        ] {
            let link = "<a href=\"https://acme.test/last\">Last</a>";
            let html = format!("{opens}{}{link}", repeated.repeat(5_000));
            let said = text(&html);
            // One left open for good is followed no deeper, and says no address there.
            let is_followed = said.ends_with("Last <https://acme.test/last>");
            assert_eq!(is_followed, !opens.is_empty(), "{repeated}");
            assert!(said.matches("word").count() >= 5_000, "{repeated}");
            assert!(said.len() < 4 * html.len(), "{repeated}: {}", said.len());
        }
    }

    #[test]
    fn a_page_says_its_language_by_a_tag_and_by_nothing_else() {
        for (html, said) in [
            (
                "<!doctype html>\n<html class=\"a\" lang='pt-BR'>",
                Some("pt-BR"),
            ),
            ("<html lang=\"\"><p lang=\"fr\">x</p>", None),
            ("<html lang=\"../../fr\">", None),
            ("<p>x</p>", None),
        ] {
            assert_eq!(language(html).as_deref(), said, "{html}");
        }
    }

    #[test]
    fn a_link_is_found_by_its_words() {
        let html = "<a>Read it</a><a href=\"https://acme.test/?a=1&amp;b=2\">\n  Read\n  <b>it</b></a>\
                    <a href=\"https://acme.test/2\">Read it</a><a href=\"https://acme.test/3\"><img alt=\"Acme\"></a>";
        assert_eq!(
            link(html, "Read  it").as_deref(),
            Some("https://acme.test/?a=1&b=2")
        );
        assert_eq!(link(html, "Acme").as_deref(), Some("https://acme.test/3"));
        assert_eq!(link(html, "Read"), None);
    }
}
