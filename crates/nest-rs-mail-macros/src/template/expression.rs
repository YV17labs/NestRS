//! What stands between a template's braces: a value, the rows a loop goes over, and what
//! an `{% if %}` asks.

use proc_macro2::Literal;
use syn::Ident;

use super::file::{At, Read};

/// `{{ total:.2 }}`, `{{ body|safe }}`.
#[derive(Clone)]
pub(crate) struct Value {
    pub(crate) path: Path,
    /// How `Display` writes it, `.2`.
    pub(crate) spec: String,
    /// Whether it is HTML already, written as it stands.
    pub(crate) is_safe: bool,
}

/// A field, and what is read of it: `post.author.name`.
#[derive(Clone)]
pub(crate) struct Path {
    pub(crate) at: At,
    pub(crate) names: Vec<String>,
}

/// What an `{% if %}` asks.
pub(crate) enum Asked {
    /// Whether a field holds something.
    Holds(Path),
    /// How two values compare, by a mark of Rust's.
    Compared(Side, &'static str, Side),
    /// How a number of any type compares with a whole one, by a method of `Ordering`.
    Counted(Path, &'static str, Literal),
    Not(Box<Self>),
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
}

/// One side of a comparison.
pub(crate) enum Side {
    Field(Path),
    /// A number or a text.
    Said(Literal),
}

/// Each mark, the method of `Ordering` it is, and the one it is read from the right.
const MARKS: [(&str, &str, &str); 6] = [
    ("==", "is_eq", "is_eq"),
    ("!=", "is_ne", "is_ne"),
    ("<=", "is_le", "is_ge"),
    (">=", "is_ge", "is_le"),
    ("<", "is_lt", "is_gt"),
    (">", "is_gt", "is_lt"),
];

const READS: &str = "a field is read here, by its name: what is worked out of one is another \
                     field of the mail";

const ASKS: &str = "an `{% if %}` asks a field, compared or not, `count > 1`, under `not`, `and` \
                    and `or`: what is worked out of one is another field of the mail";

pub(crate) fn value(at: &At) -> Read<Value> {
    let said = at.said();
    let (said, filter) = said.split_once('|').unwrap_or((said, "safe"));
    let (name, spec) = said.split_once(':').unwrap_or((said, ""));
    if filter.trim() != "safe" {
        return Err(at.refused(
            "`safe` is the one filter, for HTML the app made: any other value is worked out \
             before it is given to the mail",
        ));
    }
    let spec = spec.trim();
    let digits = spec.strip_prefix('.').unwrap_or(spec);
    if spec.len() > 3 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(at.refused(
            "a number is written with the digits after its point, `{{ total:.2 }}`, or its \
             width in zeros, `{{ number:05 }}`",
        ));
    }
    Ok(Value {
        path: path(&at.part(0, name.len()), READS)?,
        spec: spec.to_owned(),
        is_safe: at.said().contains('|'),
    })
}

/// The field `at` names, refused with `why` where it names none.
fn path(at: &At, why: &str) -> Read<Path> {
    let names = at.said().split('.').map(|name| name.trim().to_owned());
    let names: Vec<String> = names.collect();
    if !names.iter().all(|name| is_name(name)) {
        return Err(at.refused(why));
    }
    let at = at.clone();
    Ok(Path { at, names })
}

/// Whether a field is named so: a keyword is one, and a place in a tuple.
fn is_name(name: &str) -> bool {
    let named = format!("r#{name}");
    name.parse::<u32>().is_ok() || syn::parse_str::<Ident>(&named).is_ok_and(|it| it == named)
}

/// `post in posts`: the name of a row, and the list it is one of.
pub(crate) fn rows(at: &At) -> Read<(String, Path)> {
    let rows = at.said().split_once(" in ");
    let Some((row, rows)) = rows.filter(|(row, _)| is_name(row.trim())) else {
        return Err(at.refused("a loop is written `{% for post in posts %}`"));
    };
    let all = at.said().len();
    let rows = path(&at.part(all - rows.len(), all), READS)?;
    Ok((row.trim().to_owned(), rows))
}

/// What the `{% if %}` holding `at` asks.
pub(crate) fn asked(at: &At) -> Read<Asked> {
    let mut words = Words(at.clone());
    let asked = words.any()?;
    match words.next() {
        end if end.said().is_empty() => Ok(asked),
        more => Err(more.refused(ASKS)),
    }
}

/// What is left to read of what an `{% if %}` asks.
struct Words(At);

impl Words {
    /// The next word: a mark, a text between its quotes, or what stands up to either.
    fn next(&mut self) -> At {
        let left = self.0.part(0, self.0.said().len());
        let said = left.said();
        let length = match said.chars().next() {
            Some(quote @ ('"' | '\'')) => said[1..].find(quote).map_or(said.len(), |end| end + 2),
            Some('=' | '!' | '<' | '>') => 1 + usize::from(said[1..].starts_with('=')),
            Some('(' | ')') => 1,
            _ => said
                .find(|c: char| c.is_whitespace() || "()=!<>\"'".contains(c))
                .unwrap_or(said.len()),
        };
        self.0 = left.part(length, said.len());
        left.part(0, length)
    }

    fn takes(&mut self, word: &str) -> bool {
        let left = self.0.clone();
        let is_next = self.next().said() == word;
        if !is_next {
            self.0 = left;
        }
        is_next
    }

    fn any(&mut self) -> Read<Asked> {
        let mut asked = self.all()?;
        while self.takes("or") {
            asked = Asked::Or(Box::new(asked), Box::new(self.all()?));
        }
        Ok(asked)
    }

    fn all(&mut self) -> Read<Asked> {
        let mut asked = self.one()?;
        while self.takes("and") {
            asked = Asked::And(Box::new(asked), Box::new(self.one()?));
        }
        Ok(asked)
    }

    fn one(&mut self) -> Read<Asked> {
        if self.takes("not") {
            return Ok(Asked::Not(Box::new(self.one()?)));
        }
        if self.takes("(") {
            let asked = self.any()?;
            let end = self.next();
            return match end.said() {
                ")" => Ok(asked),
                _ => Err(end.refused(ASKS)),
            };
        }
        let left = self.side()?;
        let Some((mark, is, seen)) = MARKS.into_iter().find(|(mark, ..)| self.takes(mark)) else {
            return match left {
                Side::Field(path) => Ok(Asked::Holds(path)),
                Side::Said(_) => Err(self.0.refused(ASKS)),
            };
        };
        let is_whole = |said: &Literal| said.to_string().parse::<i128>().is_ok();
        Ok(match (left, self.side()?) {
            (Side::Field(path), Side::Said(said)) if is_whole(&said) => {
                Asked::Counted(path, is, said)
            }
            (Side::Said(said), Side::Field(path)) if is_whole(&said) => {
                Asked::Counted(path, seen, said)
            }
            (left, right) => Asked::Compared(left, mark, right),
        })
    }

    fn side(&mut self) -> Read<Side> {
        let at = self.next();
        let said = at.said();
        if let Some(quote) = said.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let text = said[1..].strip_suffix(quote);
            let text = text.ok_or_else(|| at.refused(ASKS))?;
            return Ok(Side::Said(Literal::string(text)));
        }
        let is_number = said.starts_with(|c: char| c.is_ascii_digit() || c == '-')
            && said.parse::<f64>().is_ok();
        match said.parse() {
            Ok(number) if is_number => Ok(Side::Said(number)),
            _ => Ok(Side::Field(path(&at, ASKS)?)),
        }
    }
}
