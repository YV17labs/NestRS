//! What stands between a template's braces.

use syn::Ident;

use super::file::{At, Read};

/// `{{ total:.2 }}`, `{{ body|safe }}`.
pub(crate) struct Value {
    pub(crate) at: At,
    /// A field, and what is read of it: `post.author.name`.
    pub(crate) names: Vec<String>,
    /// How `Display` writes it, `.2`.
    pub(crate) spec: String,
    /// Whether it is HTML already, written as it stands.
    pub(crate) is_safe: bool,
}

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
    let names = name.split('.').map(|name| name.trim().to_owned());
    let names: Vec<String> = names.collect();
    let name = at.part(0, name.len());
    if !names.iter().all(|name| is_name(name)) {
        return Err(name.refused(
            "a field is read here, by its name: what is worked out of one is another field of \
             the mail",
        ));
    }
    Ok(Value {
        at: name,
        names,
        spec: spec.to_owned(),
        is_safe: at.said().contains('|'),
    })
}

/// Whether a field is named so: a keyword is one, and a place in a tuple.
fn is_name(name: &str) -> bool {
    let named = format!("r#{name}");
    name.parse::<u32>().is_ok() || syn::parse_str::<Ident>(&named).is_ok_and(|it| it == named)
}
