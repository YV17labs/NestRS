//! The styles of a mail, written on the elements they name: Gmail's mobile page, GMX and
//! an app reading another provider's account drop a `<style>` whole (caniemail.com).

use std::collections::BTreeMap;
use std::rc::Rc;

use super::file::{At, File, Read};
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

#[derive(Default)]
pub(crate) struct Sheet {
    rules: Vec<Rule>,
    variables: BTreeMap<String, String>,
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

impl Sheet {
    /// Read the rules `css` holds, which win over the ones before them.
    pub(crate) fn read(&mut self, css: &At, media: &str) -> Read<()> {
        let mut read = 0;
        while let Some((named, block, end)) = rule(css, read)? {
            read = end;
            let names = named.said();
            if names.starts_with("@media") && media.is_empty() {
                self.read(&block, names)?;
                continue;
            }
            // Worked out as the mail is compiled, so for no screen apart.
            let is_root = names == ":root" && media.is_empty();
            let says = declarations(&block, is_root)?;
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
                    names: selector(&named, &plain)?,
                    says: says.clone(),
                    kept: stays.then(|| (media.to_owned(), one.to_owned())),
                });
            }
        }
        Ok(())
    }

    /// The rules no element can say, each over the styles written on them.
    pub(crate) fn head(&self) -> Read<String> {
        let mut head = String::new();
        for rule in &self.rules {
            let Some((media, names)) = &rule.kept else {
                continue;
            };
            let mut says = String::new();
            for it in &rule.says {
                let value = self.value(it, &it.value, &[])?;
                says += &format!("{}:{value} !important;", it.property);
            }
            head += &match media.as_str() {
                "" => format!("{names}{{{says}}}\n"),
                media => format!("{media}{{{names}{{{says}}}}}\n"),
            };
        }
        Ok(head)
    }

    /// Write on each element of `nodes`, which stand in `around`, what the rules say of it.
    pub(crate) fn dress(&self, nodes: &mut [Node], around: &mut Vec<Vec<String>>) -> Read<()> {
        for node in nodes {
            let depth = around.len();
            if let Node::Element(element) = node {
                around.push(self.named(element)?);
                self.style(element, around)?;
            }
            for run in node.runs() {
                self.dress(run, around)?;
            }
            around.truncate(depth);
        }
        Ok(())
    }

    /// What `element` is named by, its classes left on it where the head names them.
    fn named(&self, element: &mut Element) -> Read<Vec<String>> {
        let mut names = vec![element.name.clone()];
        let id = element.attributes.iter().find(|it| it.name == "id");
        names.extend(id.map(|id| format!("#{}", id.at.said())));
        let Some(class) = element.take("class") else {
            return Ok(names);
        };
        let mut kept = Vec::new();
        for name in class.at.said().split_whitespace() {
            let mark = format!(".{name}");
            let says = |rule: &&Rule| rule.names.iter().flatten().any(|known| *known == mark);
            if !self.rules.iter().any(|rule| says(&rule)) {
                return Err(class
                    .at
                    .refused(format!("no style is written for the class `{name}`")));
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
        Ok(names)
    }

    /// Say in the `style` of `element`, the last of `around`, what the rules and itself do.
    fn style(&self, element: &mut Element, around: &[Vec<String>]) -> Read<()> {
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
        let own = own.map(|own| declarations(&own.at, false)).transpose()?;
        let own = align.iter().chain(own.iter().flatten());
        says.extend(own.map(|it| (it.is_important, [usize::MAX; 3], it)));
        says.sort_by_key(|(is_important, weight, _)| (*is_important, *weight));
        let mut style = Style::default();
        for (_, _, it) in says {
            style.set(&it.property, self.value(it, &it.value, &[])?);
        }
        element.style = style;
        Ok(())
    }

    /// What `it` says, `said`, each `var(--brand)` read, and none inside itself.
    fn value(&self, it: &Declaration, said: &str, inside: &[&str]) -> Read<String> {
        let Some((before, after)) = said.split_once("var(") else {
            return Ok(said.to_owned());
        };
        let (name, after) = after.split_once(')').unwrap_or((after, ""));
        let name = name.trim();
        let set = self.variables.get(name);
        let Some(set) = set.filter(|_| !inside.contains(&name)) else {
            return Err(it.at.refused(format!("no `:root` gives `{name}` a value")));
        };
        let set = self.value(it, set, &[inside, &[name]].concat())?;
        Ok(format!("{before}{set}{}", self.value(it, after, inside)?))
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

/// `style`, each comment of it blank.
pub(crate) fn without_comments(style: &At) -> At {
    let mut file = File::clone(&style.file);
    while let Some(open) = file.text[style.start..style.end].find("/*") {
        let open = style.start + open;
        let close = file.text[open..style.end].find("*/");
        let close = close.map_or(style.end, |close| open + close + 2);
        let blank = file.text[open..close].bytes();
        let blank = blank.map(|byte| if byte == b'\n' { '\n' } else { ' ' });
        let blank: String = blank.collect();
        file.text.replace_range(open..close, &blank);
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

/// What `block` sets, properties or variables.
fn declarations(block: &At, are_variables: bool) -> Read<Vec<Declaration>> {
    let mut says = Vec::new();
    let mut start = 0;
    for one in block.said().split(';') {
        let at = block.part(start, start + one.len());
        start += one.len() + 1;
        if at.said().is_empty() {
            continue;
        }
        let Some((property, value)) = at.said().split_once(':') else {
            return Err(at.refused("a style is written `property: value;`"));
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value.trim();
        let plain = value.strip_suffix("!important").unwrap_or(value).trim();
        let is_read = match are_variables {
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
            return Err(at.refused(
                "a mail stands on no site: an address is written whole, `https://` first",
            ));
        }
        says.push(Declaration {
            value: plain.to_owned(),
            is_important: plain != value,
            property,
            at,
        });
    }
    Ok(says)
}

/// What `one` names, from the outermost element on: `.total td` is `.total`, then `td`.
fn selector(at: &At, one: &str) -> Read<Vec<Vec<String>>> {
    let is_name = |name: &str| {
        let name = name.strip_prefix(['.', '#']).unwrap_or(name);
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    };
    let mut names = Vec::new();
    for word in one.split_whitespace() {
        let marks = word.replace('.', " .").replace('#', " #");
        let marks: Vec<String> = marks.split_whitespace().map(str::to_owned).collect();
        if !marks.iter().all(|mark| is_name(mark)) {
            return Err(at.refused(format!(
                "`{word}` is more than a style of a mail names: an element, a class, an id, and \
                 what stands in them, `.total td`"
            )));
        }
        names.push(marks);
    }
    if names.is_empty() {
        return Err(at.refused("a rule names what it styles, `p { color: #333 }`"));
    }
    Ok(names)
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
