//! The fields a mail's literal writes, read off its placeholders.

use nest_rs_codegen::__private::site;
use syn::LitStr;

/// The names `literal`, the value of `key`, writes, in order, each once; a
/// placeholder that names no field is handed to `refuse`.
///
/// Only what `format_args!` would accept and a mail cannot is refused: a brace
/// left open is its own error, at the literal.
pub(crate) fn written(
    key: &str,
    literal: &LitStr,
    mut refuse: impl FnMut(syn::Error),
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for placeholder in parts(&literal.value()).1 {
        let (name, spec) = placeholder.split_once(':').unwrap_or((placeholder, ""));
        let name = name.trim();
        let site = site("mail", Some(key));
        if name.chars().all(|c| c.is_ascii_digit()) {
            refuse(syn::Error::new(
                literal.span(),
                format!(
                    "{site} writes `{{{name}}}`, which names no field: a mail writes its \
                     struct's fields by name, as `{{author}}`"
                ),
            ));
        } else if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
        if takes_an_argument(spec) {
            refuse(syn::Error::new(
                literal.span(),
                format!(
                    "{site} takes a width or a precision from an argument, which a mail has \
                     none of: write it in place, as `{{title:10}}`"
                ),
            ));
        }
    }
    names
}

/// The words `literal` writes itself, whatever its fields hold.
pub(crate) fn words(literal: &LitStr) -> String {
    parts(&literal.value()).0
}

/// What stands between two braces of `literal`, `{{ name }}`, which it writes as its words.
pub(crate) fn doubled(literal: &LitStr) -> Vec<String> {
    let words = words(literal);
    let doubled = words.split('{').filter_map(|it| it.split_once("}}"));
    doubled.map(|(name, _)| name.trim().to_owned()).collect()
}

/// The words `format` writes outside its placeholders, and what stands between the
/// braces of each; `{{` is a brace of its words, and `}}` is left as written.
fn parts(format: &str) -> (String, Vec<&str>) {
    let (mut words, mut found) = (String::new(), Vec::new());
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        words.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(escaped) = after.strip_prefix('{') {
            words.push('{');
            rest = escaped;
            continue;
        }
        let Some(close) = after.find('}') else {
            // The field it names is written, whatever `format_args!` refuses of it.
            let end = after.find(|c: char| c != '_' && !c.is_alphanumeric());
            let name = &after[..end.unwrap_or(after.len())];
            found.extend((!name.is_empty()).then_some(name));
            return (words, found);
        };
        found.push(&after[..close]);
        rest = &after[close + 1..];
    }
    words.push_str(rest);
    (words, found)
}

/// Whether a format spec reads its width or its precision off an argument,
/// `width$` or `.*`; a `$` or a `*` that fills is neither.
fn takes_an_argument(spec: &str) -> bool {
    let mut chars = spec.chars();
    let filled = chars.next().is_some() && matches!(chars.next(), Some('<' | '^' | '>'));
    let sized = if filled { chars.as_str() } else { spec };
    sized.contains(['$', '*'])
}

#[cfg(test)]
mod tests {
    use proc_macro2::Span;

    use super::*;

    fn read(format: &str) -> (Vec<String>, Vec<String>) {
        let mut refused = Vec::new();
        let names = written("text", &LitStr::new(format, Span::call_site()), |refusal| {
            refused.push(refusal.to_string());
        });
        (names, refused)
    }

    #[test]
    fn each_field_written_is_read_once_in_order() {
        for (format, names) in [
            ("", &[][..]),
            ("no field", &[]),
            ("{{author}} }}{{", &[]),
            ("{title} by {author}, {title:>10}", &["title", "author"]),
            ("{{{title}}}", &["title"]),
            ("{ title :?}", &["title"]),
            ("{title:$>8}{author:*^8}", &["title", "author"]),
            ("{title} {author", &["title", "author"]),
            ("{author:>8, {title}", &["author"]),
            ("{title} {", &["title"]),
        ] {
            assert_eq!(
                read(format),
                (names.iter().map(|n| (*n).to_owned()).collect(), vec![]),
                "{format}"
            );
        }
    }

    #[test]
    fn the_words_are_what_stands_outside_the_placeholders() {
        for (format, kept) in [
            ("a\nb", "a\nb"),
            ("Hi {name}\0", "Hi \0"),
            ("{title:\n>8}!", "!"),
            ("{{a\n}}", "{a\n}}"),
            ("a{title", "a"),
        ] {
            assert_eq!(
                words(&LitStr::new(format, Span::call_site())),
                kept,
                "{format:?}"
            );
        }
    }

    #[test]
    fn what_a_literal_writes_between_two_braces_is_told_from_its_fields() {
        for (format, names) in [
            ("Hi {{ name }}, {{x}} {title}", &["name", "x"][..]),
            ("{{{name}}} {a} }} {{ {b}", &[""]),
        ] {
            let literal = LitStr::new(format, Span::call_site());
            assert_eq!(doubled(&literal), names, "{format}");
        }
    }

    #[test]
    fn a_placeholder_reading_an_argument_is_refused() {
        for (format, said) in [
            ("{}", "writes `{}`, which names no field"),
            ("{:>8}", "writes `{}`, which names no field"),
            ("{12}", "writes `{12}`, which names no field"),
            (
                "{title:width$}",
                "takes a width or a precision from an argument",
            ),
            (
                "{title:.prec$}",
                "takes a width or a precision from an argument",
            ),
            (
                "{title:.*}",
                "takes a width or a precision from an argument",
            ),
            (
                "{title:->width$}",
                "takes a width or a precision from an argument",
            ),
        ] {
            let (_, refused) = read(format);
            assert_eq!(refused.len(), 1, "{format}: {refused:?}");
            assert!(
                refused[0].starts_with(&format!("#[mail] `text` {said}")),
                "{format}: {refused:?}"
            );
        }
    }
}
