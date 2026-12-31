//! `condition!("…")` and `expression!("…" as T)` — SQL written in place, held at compile
//! time to reading no table and leaving no parenthesis.

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::parse::{ParseStream, Parser};
use syn::{Expr, LitStr, Token, Type};

use crate::entity::RESERVED;

/// The words that open a query, outside quotes.
const QUERIES: [&str; 4] = ["select", "table", "values", "with"];

/// The functions of Postgres and its extensions that run a query, or read a table, given
/// as a text, by what their names start with. One an app creates is not here.
const QUERYING: [&str; 7] = [
    "query_to_xml",
    "cursor_to_xml",
    "table_to_xml",
    "schema_to_xml",
    "database_to_xml",
    "dblink",
    "crosstab",
];

/// The same, by their whole names.
const QUERYING_NAMES: [&str; 4] = ["ts_stat", "ts_rewrite", "connectby", "xpath_table"];

pub(crate) fn condition(input: TokenStream) -> TokenStream {
    let read = |input: ParseStream<'_>| {
        let text = literal(input, CONDITION)?;
        if !input.is_empty() {
            return Err(refusal(CONDITION, input.span(), IN_PLACE));
        }
        written(&text, CONDITION)
    };
    let written = read
        .parse2(input)
        .map(|literal| quote!(#literal.condition()));
    written.unwrap_or_else(|refusal| refusal.to_compile_error())
}

pub(crate) fn expression(input: TokenStream) -> TokenStream {
    let read = |input: ParseStream<'_>| {
        let text = literal(input, EXPRESSION)?;
        let answers = input
            .parse::<Token![as]>()
            .and_then(|_| input.parse::<Type>());
        let Some(answers) = answers.ok().filter(|_| input.is_empty()) else {
            let why = "say what it answers: `expression!(\"...\" as i64)`";
            return Err(refusal(EXPRESSION, text.span(), why));
        };
        // Postgres reads it as one through its parentheses.
        if is_a_number(&text.value()) {
            let why = "a number is a column's place in an order: give it to Rust, `{2_i64}`";
            return Err(refusal(EXPRESSION, text.span(), why));
        }
        Ok((written(&text, EXPRESSION)?, answers))
    };
    let written = read.parse2(input);
    let written = written.map(|(literal, answers)| quote!(#literal.expression::<#answers>()));
    written.unwrap_or_else(|refusal| refusal.to_compile_error())
}

const CONDITION: &str = "condition";
const EXPRESSION: &str = "expression";
const IN_PLACE: &str = "takes a text written in place";

fn refusal(by: &str, at: Span, why: impl std::fmt::Display) -> syn::Error {
    syn::Error::new(at, format!("`{by}!`: {why}"))
}

fn literal(input: ParseStream<'_>, by: &str) -> syn::Result<LitStr> {
    let at = input.span();
    let text = input.parse().ok();
    text.ok_or_else(|| refusal(by, at, IN_PLACE))
}

/// The texts of `literal` and what stands between them, or why it is refused.
fn written(literal: &LitStr, by: &str) -> syn::Result<TokenStream> {
    let (texts, slots) = cut(&literal.value()).map_err(|refused| match refused {
        Refused::Text(why) => refusal(by, literal.span(), why),
        Refused::Query(word) => syn::Error::new(
            literal.span(),
            format!(
                "`{by}!` holds no `{}` — a table is read by a select of the ORM alone, which \
                 carries its rows' filter: ask it with `.is_in(…)`, or put the one value it \
                 answers in a slot, `{{largest}}`",
                word.to_uppercase()
            ),
        ),
    })?;
    let slots = slots.iter().map(|slot| {
        let held = LitStr::new(slot, literal.span()).parse::<Expr>().ok();
        held.ok_or_else(|| {
            let why = "a slot holds a column, `{User::name}`, or a value, `{typed}`";
            refusal(by, literal.span(), why)
        })
    });
    let slots = slots.collect::<syn::Result<Vec<_>>>()?;
    Ok(quote! {
        ::nest_rs_database::__private::Literal::new(&[#(#texts),*])
            #(.slot(::core::clone::Clone::clone(&(#slots))))*
    })
}

/// Why a text is refused.
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    Text(&'static str),
    /// The word that would read a table.
    Query(String),
}

/// `text` around its slots, and each slot's own text.
///
/// It reads what Postgres would: a quote to its next like, a doubled one opening the
/// text again, and a word as Postgres cuts one, every character past ASCII being a
/// letter of it.
fn cut(text: &str) -> Result<(Vec<String>, Vec<String>), Refused> {
    let refused = |why| Err(Refused::Text(why));
    if text.contains('\\') {
        return refused("a backslash in a text reads differently per server: bind it, `{value}`");
    }
    if text.contains('\0') {
        return refused("a NUL character, which no server reads");
    }
    let (mut texts, mut slots) = (Vec::new(), Vec::new());
    let (mut before, mut rest, mut open) = (String::new(), text, 0_u32);
    while let Some(first) = rest.chars().next() {
        let taken = match first {
            '{' => {
                let Some(close) = rest.find('}') else {
                    return refused("a `{` is left open");
                };
                let after = &rest[close + 1..];
                let follows_a_slot = before.is_empty() && !slots.is_empty();
                if follows_a_slot || before.ends_with(in_a_word) || after.starts_with(in_a_word) {
                    return refused(
                        "a slot touches a word or another slot: put a space between them",
                    );
                }
                texts.push(std::mem::take(&mut before));
                slots.push(rest[1..close].to_owned());
                rest = after;
                continue;
            }
            '}' => return refused("a `}` closes nothing"),
            '\'' | '"' => {
                let Some(length) = rest[1..].find(first) else {
                    return refused("a quote is left open");
                };
                let quoted = &rest[1..=length];
                if quoted.contains('{') {
                    return refused(
                        "a slot stands inside quotes: write `{value}` alone, it is bound as it is",
                    );
                }
                if before.ends_with("U&") || before.ends_with("u&") {
                    return refused("a text or a name spelled `U&`: write its letters");
                }
                if first == '"' {
                    named(quoted)?;
                }
                length + 2
            }
            '(' => {
                open += 1;
                1
            }
            ')' if open == 0 => return refused("a parenthesis closes the condition it sits in"),
            ')' => {
                open -= 1;
                1
            }
            '#' => return refused("a comment on MySQL: `#>>` is `jsonb_extract_path_text`"),
            ';' => return refused("a second statement"),
            '$' => return refused("a placeholder or a dollar quote: write `{value}`"),
            '?' => return refused("a placeholder: write `{value}`, or `jsonb_exists` for `?`"),
            _ if rest.starts_with("--") || rest.starts_with("/*") => return refused("a comment"),
            _ if in_a_word(first) && !first.is_ascii_digit() => {
                let length = rest.find(|letter| !in_a_word(letter));
                let word = &rest[..length.unwrap_or(rest.len())];
                let queries = QUERIES.iter().any(|query| word.eq_ignore_ascii_case(query));
                if queries {
                    return Err(Refused::Query(word.to_owned()));
                }
                named(word)?;
                word.len()
            }
            _ => first.len_utf8(),
        };
        before.push_str(&rest[..taken]);
        rest = &rest[taken..];
    }
    if open > 0 {
        return refused("a parenthesis is left open");
    }
    texts.push(before);
    Ok((texts, slots))
}

fn in_a_word(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '_' || !letter.is_ascii()
}

/// Refuse `name`, written bare or between quotes, where it runs a query or is an alias of
/// the select's own: a table it joins would be read past its rows' filter.
fn named(name: &str) -> Result<(), Refused> {
    let lower = name.to_ascii_lowercase();
    let place = lower.strip_prefix('t').unwrap_or_default();
    if !place.is_empty() && place.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Refused::Text(
            "`t1` is the select's own name of a table: write a column in a slot, `{User::name}`",
        ));
    }
    if lower.starts_with(RESERVED) {
        return Err(Refused::Text(
            "a name starting with `nestrs_` is the statement's own, of what it puts beside a row",
        ));
    }
    if QUERYING.iter().any(|start| lower.starts_with(start)) || QUERYING_NAMES.contains(&&*lower) {
        return Err(Refused::Query(name.to_owned()));
    }
    Ok(())
}

/// Whether `text` is a number and nothing else, its sign and its parentheses aside.
fn is_a_number(text: &str) -> bool {
    let around = |letter: char| letter.is_whitespace() || "()+-".contains(letter);
    let held = text.trim_matches(around);
    held.starts_with(|first: char| first.is_ascii_digit())
        && held
            .chars()
            .all(|letter| letter == '.' || in_a_word(letter))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_that_would_read_a_table_or_leave_its_place_is_refused() {
        for text in [
            "id IN (SELECT id FROM post)",
            "id IN (sElEcT id FROM post)",
            "id IN (/**/SELECT id FROM post)",
            "EXISTS (TABLE post)",
            "id IN (VALUES (1))",
            "id = (WITH a AS (DELETE FROM post RETURNING id) TABLE a)",
            "id IN (1select id FROM post)",
            "query_to_xml('x', true, false, '') IS NULL",
            "pg_catalog . \"query_to_xml\" ('x', true, false, '') IS NULL",
            "QUERY_TO_XML_AND_XMLSCHEMA('x', true, false, '') IS NULL",
            "U&\"\\0071uery_to_xml\"('x', true, false, '') IS NULL",
            "u&\"!0071uery_to_xml\" UESCAPE '!' ('x', true, false, '') IS NULL",
            "table_to_xml('post', true, false, '') IS NULL",
            "dblink_open('c', 'x') = 'OK'",
            "crosstab4('x') IS NULL",
            "name @@ ts_rewrite(q, 'x')",
            "true) OR (true",
            "(true",
            "true OR true -- ",
            "true /* ",
            "true # ",
            "true; DELETE FROM post",
            "name = 'it",
            "\"name = 1",
            "E'\\'' || (SELECT 1) || E'\\'' = ''",
            "$$a$$ = 'a'",
            "id = $1",
            "tags ? 'a'",
            "name LIKE '%{typed}%'",
            "\"{name}\" = 1",
            "x{a} = 1",
            "{a}1 = 1",
            "{a}{b} = 1",
            "{a = 1",
            "a} = 1",
            "t1.hidden = 'h'",
            "T1.hidden = 'h'",
            "\"t1\".hidden = 'h'",
            "t1.* IS NOT NULL",
            "id = t12 . id",
            "nestrs_v = 1",
            "\"nestrs_v\" = 1",
            "NESTRS_MET.id = 1",
            "name = 'a\0b'",
        ] {
            assert!(cut(text).is_err(), "{text}");
        }
    }

    #[test]
    fn an_honest_text_passes() {
        for text in [
            "name = 'select a table with values'",
            "\"values\" > 3 AND \"table\" = 'x'",
            "EXTRACT(year FROM created_at) = 2026",
            "a IS DISTINCT FROM b",
            "name = 'it''s'",
            "name = 'a \" b' AND \"it's\" = 1",
            "selected AND with_tax AND tables > 2",
            "\u{e9}select\u{a0}table > 1",
            "created_at::timestamptz AT TIME ZONE 'UTC' > now()",
            "similarity(name, 'x') > 0.3",
            "CASE WHEN votes > 3 THEN 'hot' ELSE 'cold' END = 'hot'",
            "name = 't1'",
            "name = 'nestrs_v' AND nestrs > 1 AND my_nestrs_v = 1",
            "\"t1\u{e9}\" = t AND t1_id = st1",
        ] {
            assert_eq!(cut(text), Ok((vec![text.to_owned()], vec![])), "{text}");
        }
    }

    #[test]
    fn a_text_that_is_only_a_number_is_told_from_one_that_computes() {
        for text in ["2", " (( 2 ))", "-2", "0x2", "1_000", "2.5", "1e3"] {
            assert!(is_a_number(text), "{text}");
        }
        for text in [
            "2 + 1",
            "(2) * (3)",
            "2::bigint",
            "pow(2, 3)",
            "'2'",
            "",
            " ",
        ] {
            assert!(!is_a_number(text), "{text}");
        }
    }

    #[test]
    fn a_text_is_cut_around_its_slots() {
        let (texts, slots) = cut("lower({User::name}) = ANY({typed})").expect("an honest one");
        assert_eq!(texts, ["lower(", ") = ANY(", ")"]);
        assert_eq!(slots, ["User::name", "typed"]);
        let (texts, _) = cut("{a} {b}").expect("a space stands between them");
        assert_eq!(texts, ["", " ", ""]);
    }
}
