//! The styles of a mail, written on the elements they name: Gmail's mobile page, GMX and
//! an app reading another provider's account drop a `<style>` whole (caniemail.com).

use std::collections::BTreeMap;
use std::rc::Rc;

use super::file::{At, File, Read, Refusals};
use super::html::{Attribute, Element, Node, Piece, is_among};

/// What a style sets: what every large client reads, or leaves readable where it does not
/// (caniemail.com). A mail is laid out by its blocks and its tables, which nothing drops.
const PROPERTIES: &str = "background background-color background-image background-position \
     background-repeat background-size border border-bottom border-collapse border-color border-left \
     border-radius border-right border-spacing border-style border-top border-width box-shadow color \
     direction display font font-family font-size font-style font-weight height letter-spacing \
     line-height list-style list-style-type margin margin-bottom margin-left margin-right margin-top \
     max-height max-width min-width opacity overflow overflow-wrap padding padding-bottom \
     padding-left padding-right padding-top table-layout text-align text-decoration text-indent \
     text-transform vertical-align -webkit-text-size-adjust white-space width word-break";

/// What no style on an element can say, and stays in the mail's head.
const STATES: [&str; 5] = [":active", ":focus", ":hover", ":link", ":visited"];

pub(crate) struct Sheet<'a> {
    rules: Vec<Rule>,
    variables: BTreeMap<String, String>,
    refusals: &'a Refusals,
}

struct Rule {
    /// What each element from the outermost is named by: `td`, `.total`, `#sum`.
    names: Vec<Vec<String>>,
    says: Vec<Declaration>,
    /// The rule as the head writes it, `@media` first, where no element can say it.
    kept: Option<(String, String)>,
}

#[derive(Clone)]
struct Declaration {
    at: At,
    property: String,
    value: String,
    is_important: bool,
}

impl<'a> Sheet<'a> {
    pub(crate) fn new(refusals: &'a Refusals) -> Self {
        Self {
            rules: Vec::new(),
            variables: BTreeMap::new(),
            refusals,
        }
    }

    /// Read the rules `css` holds, which win over the ones before them.
    pub(crate) fn read(&mut self, css: &At, media: &str) {
        let mut read = 0;
        while let Some((named, block, end)) = self.refusals.kept(rule(css, read)).flatten() {
            read = end;
            let names = named.said();
            if names.starts_with("@media") && media.is_empty() {
                self.read(&block, names);
                continue;
            }
            // Worked out as the mail is compiled, so for no screen apart.
            let is_root = names == ":root" && media.is_empty();
            let says = declarations(&block, is_root, self.refusals);
            if is_root {
                let set = says.into_iter().map(|it| (it.property, it.value));
                self.variables.extend(set);
                continue;
            }
            for one in names.split(',').map(str::trim) {
                let states = STATES.iter().filter(|state| one.contains(**state));
                let plain = states
                    .clone()
                    .fold(one.to_owned(), |one, state| one.replace(state, ""));
                let stays = !media.is_empty() || states.count() > 0;
                self.rules.push(Rule {
                    names: selector(&named, &plain, self.refusals),
                    says: says.clone(),
                    kept: stays.then(|| (media.to_owned(), one.to_owned())),
                });
            }
        }
    }

    /// The rules no element can say, each over the styles written on them.
    pub(crate) fn head(&self) -> String {
        let mut head = String::new();
        for rule in &self.rules {
            let Some((media, names)) = &rule.kept else {
                continue;
            };
            let mut says = String::new();
            for it in &rule.says {
                says += &format!("{}:{} !important;", it.property, self.value(it));
            }
            head += &match media.as_str() {
                "" => format!("{names}{{{says}}}\n"),
                media => format!("{media}{{{names}{{{says}}}}}\n"),
            };
        }
        head
    }

    /// Write on each element of `nodes`, which stand in `around`, what the rules say of it.
    pub(crate) fn dress(&self, nodes: &mut [Node], around: &mut Vec<Vec<String>>) {
        for node in nodes {
            let depth = around.len();
            if let Node::Element(element) = node {
                around.push(self.named(element));
                self.style(element, around);
            }
            for run in node.runs() {
                self.dress(run, around);
            }
            around.truncate(depth);
        }
    }

    /// What `element` is named by, its classes left on it where the head names them.
    fn named(&self, element: &mut Element) -> Vec<String> {
        let mut names = vec![element.name.clone()];
        let id = element.attributes.iter().find(|it| it.name == "id");
        names.extend(id.map(|id| format!("#{}", id.at.said())));
        let Some(class) = element.take("class") else {
            return names;
        };
        let mut kept = Vec::new();
        for name in class.at.said().split_whitespace() {
            let mark = format!(".{name}");
            let says = |rule: &&Rule| rule.names.iter().flatten().any(|known| *known == mark);
            if !self.rules.iter().any(|rule| says(&rule)) {
                let said = format!("no style is written for the class `{name}`");
                self.refusals.say(&class.at.refused(said));
            }
            if self
                .rules
                .iter()
                .filter(says)
                .any(|rule| rule.kept.is_some())
            {
                kept.push(name);
            }
            names.push(mark);
        }
        if !kept.is_empty() {
            let value = vec![Piece::Raw(kept.join(" "))];
            element.attributes.push(Attribute { value, ..class });
        }
        names
    }

    /// Say in the `style` of `element`, the last of `around`, what the rules and itself do.
    fn style(&self, element: &mut Element, around: &[Vec<String>]) {
        let applied = self.rules.iter().filter(|rule| rule.kept.is_none());
        let mut says: Vec<(bool, [usize; 3], &Declaration)> = applied
            .filter(|rule| is_named(&rule.names, around))
            .flat_map(|rule| {
                rule.says
                    .iter()
                    .map(|it| (it.is_important, weight(&rule.names), it))
            })
            .collect();
        // Said as a style too, or one of the sheet's would win over it.
        let is_cell = matches!(element.name.as_str(), "td" | "th");
        let align = element
            .attributes
            .iter()
            .find(|it| is_cell && it.name == "align");
        let align = align.map(|align| Declaration {
            property: "text-align".to_owned(),
            value: align.at.said().to_owned(),
            is_important: false,
            at: align.at.clone(),
        });
        let own = element.take("style");
        let own = own.map(|own| declarations(&own.at, false, self.refusals));
        let own = align.iter().chain(own.iter().flatten());
        says.extend(own.map(|it| (it.is_important, [usize::MAX; 3], it)));
        says.sort_by_key(|(is_important, weight, _)| (*is_important, *weight));
        for (_, _, it) in says {
            element.style.set(&it.property, self.value(it));
        }
    }

    /// What `it` says, each `var(--brand)` read.
    fn value(&self, it: &Declaration) -> String {
        match self.resolved(&it.value, &[]) {
            Ok(value) => value,
            Err(name) => {
                let said = format!("no `:root` gives `{name}` a value");
                self.refusals.say(&it.at.refused(said));
                String::new()
            }
        }
    }

    /// `said`, each variable read, and none inside itself; else the name of one no `:root`
    /// gives a value, where `var(--brand, red)` says none in its place.
    fn resolved(&self, said: &str, inside: &[&str]) -> Result<String, String> {
        let Some((before, after)) = said.split_once("var(") else {
            return Ok(said.to_owned());
        };
        let mut depth = 1;
        let end = after.find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        let (asked, after) = after.split_at(end.unwrap_or(after.len()));
        let (name, other) = match asked.split_once(',') {
            Some((name, other)) => (name.trim(), Some(other.trim())),
            None => (asked.trim(), None),
        };
        let set = self.variables.get(name).filter(|_| !inside.contains(&name));
        let set = set.map(|set| self.resolved(set, &[inside, &[name]].concat()));
        let set = match (set, other) {
            (Some(Ok(set)), _) => set,
            (_, Some(other)) => self.resolved(other, inside)?,
            (Some(refused), None) => refused?,
            (None, None) => return Err(name.to_owned()),
        };
        let after = after.strip_prefix(')').unwrap_or_default();
        Ok(format!("{before}{set}{}", self.resolved(after, inside)?))
    }
}

/// What an element's `style` says, a property once.
#[derive(Default)]
pub(crate) struct Style(Vec<(String, String)>);

impl Style {
    /// Set `property`, whatever set it before.
    pub(crate) fn set(&mut self, property: &str, value: impl Into<String>) {
        self.0.retain(|(known, _)| known != property);
        self.0.push((property.to_owned(), value.into()));
    }

    /// What `is_taken` says yes to, taken out.
    pub(crate) fn split(&mut self, is_taken: impl Fn(&str) -> bool) -> Self {
        let set = std::mem::take(&mut self.0).into_iter();
        let (taken, left) = set.partition(|(property, _)| is_taken(property));
        self.0 = left;
        Self(taken)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(property, value)| (property.as_str(), value.as_str()))
    }

    /// The attribute saying it, or nothing where nothing is set.
    pub(crate) fn said(&self) -> String {
        let set = self
            .iter()
            .map(|(property, value)| format!("{property}:{value}"));
        let set = set.collect::<Vec<_>>().join(";");
        match set.replace('"', "'").replace('&', "&amp;") {
            nothing if nothing.is_empty() => nothing,
            set => format!(" style=\"{set}\""),
        }
    }
}

/// `style`, its comments blank, and so each value, tag and note a template writes in it,
/// refused.
pub(crate) fn plain(style: &At, refusals: &Refusals) -> At {
    let mut file = File::clone(&style.file);
    for (open, close) in [("/*", "*/"), ("{{", "}}"), ("{%", "%}"), ("{#", "#}")] {
        let mut read = style.start;
        while let Some(start) = file.text[read..style.end].find(open) {
            let start = read + start;
            let end = file.text[start..style.end].find(close);
            // A comment never ended holds all that follows, and `{#` opens a rule too.
            let end = match end {
                None if open != "/*" => break,
                end => end.map_or(style.end, |end| start + end + close.len()),
            };
            if open != "/*" {
                let at = style.part(start - style.start, end - style.start);
                let said = "a style holds no value: it is written as the mail is compiled";
                refusals.say(&at.refused(said));
            }
            let blank = file.text[start..end].bytes();
            let blank = blank.map(|byte| if byte == b'\n' { '\n' } else { ' ' });
            let blank: String = blank.collect();
            file.text.replace_range(start..end, &blank);
            read = end;
        }
    }
    let file = Rc::new(file);
    At { file, ..*style }
}

/// The rule `css` holds from `start` on: what it names, what it says, and where it ends.
fn rule(css: &At, start: usize) -> Read<Option<(At, At, usize)>> {
    let said = css.said();
    let left = css.part(start, said.len());
    if left.said().is_empty() {
        return Ok(None);
    }
    let refuse = || left.refused("a rule says what it sets between braces, `p { color: #333 }`");
    let open = start + said[start..].find('{').ok_or_else(refuse)?;
    let mut depth = 0;
    let close = said[open..].bytes().position(|byte| {
        depth += i32::from(byte == b'{') - i32::from(byte == b'}');
        depth == 0
    });
    let close = open + close.ok_or_else(refuse)?;
    Ok(Some((
        css.part(start, open),
        css.part(open + 1, close),
        close + 1,
    )))
}

/// What `block` sets, properties or variables, without what is refused of it.
fn declarations(block: &At, are_variables: bool, refusals: &Refusals) -> Vec<Declaration> {
    let mut start = 0;
    let mut says = Vec::new();
    let said = block.said();
    while start < said.len() {
        // A character a `style` between quotes writes as an entity ends none.
        let ends = said[start..].match_indices(';').map(|(end, _)| start + end);
        let end = ends.into_iter().find(|end| {
            !ENTITIES
                .iter()
                .any(|(entity, _)| said[..=*end].ends_with(entity))
        });
        let end = end.unwrap_or(said.len());
        let at = block.part(start, end);
        start = end + 1;
        if !at.said().is_empty() {
            says.extend(refusals.kept(declaration(at, are_variables)));
        }
    }
    says
}

/// What a `style` between quotes writes otherwise.
const ENTITIES: [(&str, &str); 4] = [
    ("&quot;", "\""),
    ("&#39;", "'"),
    ("&apos;", "'"),
    ("&amp;", "&"),
];

fn declaration(at: At, is_variable: bool) -> Read<Declaration> {
    let Some((property, value)) = at.said().split_once(':') else {
        return Err(at.refused("a style is written `property: value;`"));
    };
    let property = property.trim().to_ascii_lowercase();
    let decode = |value: String, (entity, said): &(&str, &str)| value.replace(entity, said);
    let value = ENTITIES.iter().fold(value.trim().to_owned(), decode);
    let plain = value.strip_suffix("!important").unwrap_or(&value).trim();
    let is_read = match is_variable {
        true => property.starts_with("--"),
        false => property.starts_with("mso-") || is_among(PROPERTIES, &property),
    };
    let is_grid = property == "display" && (plain.ends_with("flex") || plain.ends_with("grid"));
    if !is_read || is_grid {
        return Err(at.refused(format!(
            "Gmail, Outlook or Yahoo reads no `{}`: a mail is laid out by its blocks and its \
             tables",
            if is_grid { at.said() } else { &property }
        )));
    }
    let mut addresses = plain.split("url(").skip(1);
    if addresses.any(|it| {
        !it.trim_start_matches([' ', '"', '\''])
            .starts_with("https://")
    }) {
        return Err(
            at.refused("a mail stands on no site: an address is written whole, `https://` first")
        );
    }
    Ok(Declaration {
        value: plain.to_owned(),
        is_important: plain != value,
        property,
        at,
    })
}

/// What `one` names, from the outermost element on: `.total td` is `.total`, then `td`;
/// where more is written, refused, what of it can be named.
fn selector(at: &At, one: &str, refusals: &Refusals) -> Vec<Vec<String>> {
    let is_name = |name: &String| {
        let name = name.strip_prefix(['.', '#']).unwrap_or(name);
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    };
    if one.is_empty() {
        refusals.say(&at.refused("a rule names what it styles, `p { color: #333 }`"));
    }
    let mut names = Vec::new();
    for word in one.split_whitespace() {
        let marks = word.replace('.', " .").replace('#', " #");
        let marks = marks.split_whitespace().map(str::to_owned);
        let (known, more): (Vec<String>, Vec<String>) = marks.partition(is_name);
        if !more.is_empty() {
            refusals.say(&at.refused(format!(
                "`{word}` is more than a style of a mail names: an element, a class, an id, and \
                 what stands in them, `.total td`"
            )));
        }
        names.push(known);
    }
    names
}

/// Whether `names` name the last of `around`, each standing somewhere in the one before.
fn is_named(names: &[Vec<String>], around: &[Vec<String>]) -> bool {
    let is_one = |asked: &[String], element: &[String]| asked.iter().all(|it| element.contains(it));
    let (Some((last, before)), Some((element, above))) = (names.split_last(), around.split_last())
    else {
        return false;
    };
    let mut above = above.iter().rev();
    let mut before = before.iter().rev();
    is_one(last, element) && before.all(|asked| above.any(|element| is_one(asked, element)))
}

/// How many ids, classes and elements `names` hold: what wins over what.
fn weight(names: &[Vec<String>]) -> [usize; 3] {
    let count = |is_kind: fn(&str) -> bool| names.iter().flatten().filter(|it| is_kind(it)).count();
    let (ids, classes) = (
        count(|it| it.starts_with('#')),
        count(|it| it.starts_with('.')),
    );
    [ids, classes, count(|_| true) - ids - classes]
}
