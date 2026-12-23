//! A path climbs one level at most: `super::` names a sibling of the same folder,
//! and anything further is written from the crate's root.
//!
//! Read off the tokens, since a path stands where syn parses nothing: in a macro's
//! and an attribute's arguments, and in the strings SeaORM takes one in.

use proc_macro2::{Delimiter, Group, Ident, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::parse::{Nothing, Parse, ParseStream, Parser};
use syn::{Arm, Expr, Field, FieldValue, FnArg, GenericParam, Lit, Meta, Stmt, Token};

use super::evidence::gates_on_test;
use super::finding::Breach;
use crate::naming::path_segment;

/// Every path of `file`, the source of `module`, climbing two levels or more, in
/// source order.
pub(super) fn climbs(file: &syn::File, module: Vec<String>) -> Vec<Breach> {
    let mut reader = Reader {
        module,
        opening: Vec::new(),
        found: Vec::new(),
    };
    reader.read(file.to_token_stream(), false);
    reader.found
}

struct Reader {
    /// The module the tokens stand in, from the crate's root.
    module: Vec<String>,
    /// The `self` and `super` opening the `{…}` group the tokens stand in, in order; none
    /// outside one.
    opening: Vec<&'static str>,
    found: Vec<Breach>,
}

impl Reader {
    /// Reads `tokens`, `in_attribute` where a string may spell a path.
    fn read(&mut self, tokens: TokenStream, in_attribute: bool) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let mut left = trees.as_slice();
        while let [tree, after @ ..] = left {
            left = match tree {
                TokenTree::Punct(hash) if hash.as_char() == '#' => self.attribute(after),
                TokenTree::Ident(word) if word == "mod" => self.inline_module(after),
                TokenTree::Ident(word) if word == "self" || word == "super" => {
                    self.path(word, after)
                }
                TokenTree::Group(group) => {
                    self.read(group.stream(), in_attribute);
                    after
                }
                TokenTree::Literal(literal) if in_attribute => {
                    if let Lit::Str(text) = Lit::new(literal.clone())
                        && let Ok(tokens) = text.parse::<TokenStream>()
                    {
                        self.read(tokens, false);
                    }
                    after
                }
                _ => after,
            };
        }
    }

    /// Reads the attribute a `#` opens, and hands back what follows it: past what it
    /// stands over where that is gated on a test, by this attribute or by one below it.
    fn attribute<'a>(&mut self, after: &'a [TokenTree]) -> &'a [TokenTree] {
        let Some((inner, group, rest)) = attribute(after) else {
            return after;
        };
        if let Some(gated) = past_attributes_gating(after) {
            return if inner { &[] } else { past_gated(gated) };
        }
        let meta = syn::parse2::<Meta>(group.stream());
        // A doc comment's text is no path.
        if !matches!(meta, Ok(Meta::NameValue(pair)) if pair.path.is_ident("doc")) {
            self.read(group.stream(), true);
        }
        rest
    }

    fn inline_module<'a>(&mut self, after: &'a [TokenTree]) -> &'a [TokenTree] {
        let [TokenTree::Ident(name), TokenTree::Group(body), rest @ ..] = after else {
            return after;
        };
        self.module.push(name.unraw().to_string());
        self.read(body.stream(), false);
        self.module.pop();
        rest
    }

    /// Reads the path `first` opens, and hands back what follows it. One opening an
    /// element of a `self::{…}` or `super::{…}` group climbs on from what opens the group.
    fn path<'a>(&mut self, first: &Ident, after: &'a [TokenTree]) -> &'a [TokenTree] {
        let mut opening = self.opening.clone();
        opening.push(if first == "super" { "super" } else { "self" });
        let (mut named, mut left, mut opened) = (String::new(), after, None);
        while let [
            TokenTree::Punct(one),
            TokenTree::Punct(two),
            next,
            rest @ ..,
        ] = left
            && one.as_char() == ':'
            && two.as_char() == ':'
        {
            match next {
                TokenTree::Ident(word) if word == "super" && named.is_empty() => {
                    opening.push("super");
                }
                TokenTree::Ident(word) => {
                    named.push_str("::");
                    named.push_str(&word.to_string());
                }
                TokenTree::Group(group) => {
                    named.push_str("::{…}");
                    opened = Some(group);
                    left = rest;
                    break;
                }
                TokenTree::Punct(star) if star.as_char() == '*' => {
                    named.push_str("::*");
                    break;
                }
                _ => break,
            }
            left = rest;
        }
        let levels = opening.iter().filter(|word| **word == "super").count();
        // `super::super::{self, X}`: a `self` in a group names what opens it, counted there.
        let climbs = levels > 1 && opening.last() == Some(&"super");
        if climbs && let Some(root) = from_root(&self.module, levels) {
            self.found.push(Breach::Climb {
                line: first.span().start().line,
                levels,
                written: format!("{}{named}", opening.join("::")),
                rooted: format!("{root}{named}"),
                grouped: !self.opening.is_empty(),
            });
        }
        if let Some(group) = opened {
            let outer = std::mem::replace(&mut self.opening, opening);
            self.read(group.stream(), false);
            self.opening = outer;
        }
        left
    }
}

/// The module `levels` above `module`, from the crate's root; `None` above the root.
fn from_root(module: &[String], levels: usize) -> Option<String> {
    let depth = module.len().checked_sub(levels)?;
    let above = module[..depth].iter().map(|name| path_segment(name));
    Some(
        std::iter::once("crate".to_owned())
            .chain(above)
            .collect::<Vec<_>>()
            .join("::"),
    )
}

/// `path`, an import's in the file of `module`, as that file may write it in full: from the
/// crate's root where it climbs two levels or more.
pub(super) fn in_full(path: &[String], module: &[String]) -> String {
    let levels = path.iter().take_while(|word| *word == "super").count();
    let root = if levels > 1 {
        from_root(module, levels)
    } else {
        None
    };
    let named = if root.is_some() {
        &path[levels..]
    } else {
        path
    };
    root.into_iter()
        .chain(named.iter().map(|name| path_segment(name)))
        .collect::<Vec<_>>()
        .join("::")
}

/// The attribute a `#` opens before `after`: whether it is an inner one, its brackets and
/// what follows them.
fn attribute(after: &[TokenTree]) -> Option<(bool, &Group, &[TokenTree])> {
    let (inner, group, rest) = match after {
        [TokenTree::Group(group), rest @ ..] => (false, group, rest),
        [TokenTree::Punct(bang), TokenTree::Group(group), rest @ ..] if bang.as_char() == '!' => {
            (true, group, rest)
        }
        _ => return None,
    };
    (group.delimiter() == Delimiter::Bracket).then_some((inner, group, rest))
}

/// What follows the attributes standing over one thing, the first opened before `after`,
/// where any of them gates it on a test.
fn past_attributes_gating(mut after: &[TokenTree]) -> Option<&[TokenTree]> {
    let (style, ..) = attribute(after)?;
    let (mut gated, mut left) = (false, after);
    while let Some((inner, group, rest)) = attribute(left)
        && inner == style
    {
        gated |= syn::parse2(group.stream()).is_ok_and(|meta| gates_on_test(&meta));
        after = rest;
        left = match rest {
            [TokenTree::Punct(hash), next @ ..] if hash.as_char() == '#' => next,
            _ => &[],
        };
    }
    gated.then_some(after)
}

/// Each reading of what a gate stands over, handing back how many tokens it leaves.
const GATED: [fn(ParseStream<'_>) -> syn::Result<usize>; 8] = [
    whole::<Arm>,
    whole::<Stmt>,
    |input| element(input, Field::parse_named),
    |input| element(input, FnArg::parse),
    |input| element(input, FieldValue::parse),
    |input| element(input, Field::parse_unnamed),
    |input| element(input, GenericParam::parse),
    |input| element(input, Expr::parse),
];

/// What follows what a gate stands over, which opens `tokens`: an item, a statement, a
/// match arm, or an element of a list with its comma.
fn past_gated(tokens: &[TokenTree]) -> &[TokenTree] {
    let stream: TokenStream = tokens.iter().cloned().collect();
    let left = GATED
        .iter()
        .find_map(|left| left.parse2(stream.clone()).ok());
    if let Some(left) = left {
        return &tokens[tokens.len() - left..];
    }
    // A macro's own grammar.
    let end = tokens.iter().position(|tree| match tree {
        TokenTree::Punct(punct) => matches!(punct.as_char(), ';' | ','),
        TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
        _ => false,
    });
    &tokens[end.map_or(tokens.len(), |end| end + 1)..]
}

/// How many tokens a `T`, which says its own end, leaves of `input`.
fn whole<T: Parse>(input: ParseStream<'_>) -> syn::Result<usize> {
    input.parse::<T>()?;
    Ok(input.parse::<TokenStream>()?.into_iter().count())
}

/// How many tokens an element `read` reads leaves of `input`, a list's: it ends with its
/// comma, or where the list does.
fn element<T>(
    input: ParseStream<'_>,
    read: fn(ParseStream<'_>) -> syn::Result<T>,
) -> syn::Result<usize> {
    read(input)?;
    if !input.is_empty() && !input.peek(Token![>]) {
        input.parse::<Token![,]>()?;
    }
    whole::<Nothing>(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::Finding;

    /// What is refused of `source`, the file of `posts::entities::post`.
    fn breaches(source: &str) -> Vec<Breach> {
        let file = syn::parse_file(source).unwrap_or_else(|e| panic!("{e}: {source}"));
        let module = ["posts", "entities", "post"].map(str::to_owned).to_vec();
        climbs(&file, module)
    }

    /// Each path refused in `source`: its line, as written, and as it is to be written.
    fn refused(source: &str) -> Vec<(usize, String, String)> {
        breaches(source)
            .into_iter()
            .map(|breach| match breach {
                Breach::Climb {
                    line,
                    written,
                    rooted,
                    ..
                } => (line, written, rooted),
                other => panic!("a climb: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_path_climbing_two_levels_is_refused_wherever_it_stands() {
        for (source, line, written, rooted) in [
            (
                "use super::super::service::PostsService;",
                1,
                "super::super::service::PostsService",
                "crate::posts::service::PostsService",
            ),
            (
                "use self::super::super::service::PostsService;",
                1,
                "self::super::super::service::PostsService",
                "crate::posts::service::PostsService",
            ),
            (
                "pub(in self::super::super) fn f() {}",
                1,
                "self::super::super",
                "crate::posts",
            ),
            (
                "use super::super::{PostsService, service};",
                1,
                "super::super::{…}",
                "crate::posts::{…}",
            ),
            (
                "use super::super::*;",
                1,
                "super::super::*",
                "crate::posts::*",
            ),
            (
                "use super::super::super::orgs::Entity;",
                1,
                "super::super::super::orgs::Entity",
                "crate::orgs::Entity",
            ),
            (
                "fn read(model: &super::super::Model) {}",
                1,
                "super::super::Model",
                "crate::posts::Model",
            ),
            (
                "fn read() {\n    super::super::load::<u8>();\n}",
                2,
                "super::super::load",
                "crate::posts::load",
            ),
            (
                "pub(in super::super) fn f() {}",
                1,
                "super::super",
                "crate::posts",
            ),
            (
                "#[expose(\n    service = super::super::service::PostsService,\n)]\nstruct Model;",
                2,
                "super::super::service::PostsService",
                "crate::posts::service::PostsService",
            ),
            (
                "struct Model {\n    #[sea_orm(belongs_to = \"super::super::author::Entity\")]\n    \
                 author: u8,\n}",
                2,
                "super::super::author::Entity",
                "crate::posts::author::Entity",
            ),
            (
                "fn read() {\n    tracing::info!(target: super::super::TARGET, \"read\");\n}",
                2,
                "super::super::TARGET",
                "crate::posts::TARGET",
            ),
            (
                "mod inner {\n    use super::super::Model;\n}",
                2,
                "super::super::Model",
                "crate::posts::entities::Model",
            ),
            (
                "mod r#type {\n    mod a {\n        mod b {\n            \
                 use super::super::Model;\n        }\n    }\n}",
                4,
                "super::super::Model",
                "crate::posts::entities::post::r#type::Model",
            ),
            (
                "#[cfg(test)]\nuse super::One;\nuse super::super::Model;",
                3,
                "super::super::Model",
                "crate::posts::Model",
            ),
        ] {
            assert_eq!(
                refused(source),
                [(line, written.to_owned(), rooted.to_owned())],
                "{source}"
            );
        }
    }

    #[test]
    fn a_path_climbing_one_level_a_comment_and_a_test_are_not() {
        for source in [
            "use super::author::Entity;",
            "use self::super::author::Entity;",
            "use self::{super::author::Entity, inner::X};",
            "impl A {\n    fn f(&self) {\n        self.load();\n        self::inner::load();\n    }\n}",
            "pub(super) fn f() {}",
            "// super::super::Model\nstruct A;",
            "/// super::super::Model\nstruct A;",
            "//! super::super::Model\nstruct A;",
            "const TEXT: &str = \"super::super::Model\";",
            "#[cfg(test)]\nuse super::super::Model;",
            "#[cfg(all(test, feature = \"probes\"))]\nuse super::super::Model;",
            "#[cfg(test)]\nmod inner {\n    use super::super::Model;\n}",
            "impl A {\n    #[cfg(test)]\n    fn f() -> super::super::Model {\n        super::super::load()\n    }\n}",
            "#![cfg(test)]\nuse super::super::Model;",
            "#![expose(service = super::super::Kept)]\n#![cfg(test)]\nstruct A;",
            "#[expose(service = super::super::Kept)]\n#[cfg(test)]\nstruct Probe;",
            "#[a(super::super::b)]\n#[cfg(test)]\n#[c(super::super::d)]\nstruct Probe;",
            "use super::super::super::super::Above;",
            "use super::{self, author::Entity};",
            "use super::{super::super::super::Above};",
            "use super::{author, comment};\nuse super::service::PostsService;",
        ] {
            assert_eq!(refused(source), [], "{source}");
        }
    }

    #[test]
    fn a_path_in_a_group_counts_from_what_opens_it() {
        let service = "super::super::service::PostsService";
        let self_service = "self::super::super::service::PostsService";
        let rooted_service = "crate::posts::service::PostsService";
        let orgs = "super::super::super::orgs::Entity";
        for (source, expected) in [
            (
                "use super::{super::service::PostsService, author};",
                &[(1, service, rooted_service)][..],
            ),
            (
                "use super::{\n    author,\n    super::service::{PostsService, Cached},\n};",
                &[(
                    3,
                    "super::super::service::{…}",
                    "crate::posts::service::{…}",
                )],
            ),
            (
                "use super::{super::super::orgs::Entity, author};",
                &[(1, orgs, "crate::orgs::Entity")],
            ),
            (
                "use super::{super::{super::orgs::Entity, service}, author};",
                &[
                    (1, "super::super::{…}", "crate::posts::{…}"),
                    (1, orgs, "crate::orgs::Entity"),
                ],
            ),
            (
                "use super::super::{super::orgs::Entity, service};",
                &[
                    (1, "super::super::{…}", "crate::posts::{…}"),
                    (1, orgs, "crate::orgs::Entity"),
                ],
            ),
            (
                "use super::{{super::service::PostsService, author}, comment};",
                &[(1, service, rooted_service)],
            ),
            (
                "use self::{super::super::service::PostsService, inner::X};",
                &[(1, self_service, rooted_service)],
            ),
            (
                "use self::super::{super::service::PostsService, author};",
                &[(1, self_service, rooted_service)],
            ),
            (
                "use super::super::{self, service};",
                &[(1, "super::super::{…}", "crate::posts::{…}")],
            ),
            (
                "use super::{author, comment};\nuse super::super::Model;",
                &[(2, "super::super::Model", "crate::posts::Model")],
            ),
            (
                "fn f() { if on == super::ON { super::super::load() } }",
                &[(1, "super::super::load", "crate::posts::load")],
            ),
        ] {
            let expected: Vec<(usize, String, String)> = expected
                .iter()
                .map(|(line, written, rooted)| (*line, (*written).to_owned(), (*rooted).to_owned()))
                .collect();
            assert_eq!(refused(source), expected, "{source}");
        }
    }

    #[test]
    fn a_path_in_a_group_is_told_to_leave_it() {
        let apart = " in a `use` of its own";
        for (source, written, apart) in [
            (
                "use super::{super::service::PostsService, author};",
                "super::super::service::PostsService",
                apart,
            ),
            (
                "use self::{super::super::service::PostsService, inner::X};",
                "self::super::super::service::PostsService",
                apart,
            ),
            (
                "use self::super::super::service::PostsService;",
                "self::super::super::service::PostsService",
                "",
            ),
        ] {
            let printed: Vec<String> = breaches(source)
                .into_iter()
                .map(|breach| {
                    let path = "post.rs".into();
                    Finding { path, breach }.to_string()
                })
                .collect();
            assert_eq!(
                printed,
                [format!(
                    "post.rs:1\n    `{written}` climbs 2 levels\n    \
                     write `crate::posts::service::PostsService`{apart} — a path climbs one \
                     level at most"
                )],
                "{source}"
            );
        }
    }

    /// A gate covers what it stands over and nothing after it, whatever that is.
    #[test]
    fn a_gate_on_a_test_ends_with_what_it_stands_over() {
        for (before, gated, after) in [
            (
                "fn f() {",
                "let Probe { seen, .. } = super::super::probe();",
                "}",
            ),
            (
                "fn f() {",
                "let x = if a { b() } else { super::super::c() };",
                "}",
            ),
            (
                "fn f() {",
                "let x = Probe { n: 1 }.with(super::super::d());",
                "}",
            ),
            ("fn f() {", "let x: Map<u8, u8> = super::super::map();", "}"),
            ("fn f() {", "if a { b() } else { super::super::c() }", "}"),
            ("fn f() {", "Probe { n: 1 }.with(super::super::d());", "}"),
            ("", "use super::super::{A, B};", ""),
            ("", "struct A<B, C>(super::super::D);", ""),
            ("", "fn f<A, B>() where A: C, B: super::super::D {}", ""),
            ("trait T {", "const A: Map<u8, super::super::B>;", "}"),
            (
                "struct S {",
                "pub a: Map<u8, super::super::B>,",
                "b: super::super::Kept }",
            ),
            (
                "struct S(",
                "pub Map<u8, super::super::B>,",
                "super::super::Kept);",
            ),
            (
                "struct S { #[serde(with = \"super::super::codec\")]",
                "probe: u8,",
                "b: super::super::Kept }",
            ),
            ("enum E {", "A,", "B(super::super::Kept) }"),
            (
                "enum E {",
                "A { b: super::super::B },",
                "C(super::super::Kept) }",
            ),
            (
                "fn f() { match x {",
                "A => 1,",
                "B => super::super::Kept } }",
            ),
            (
                "fn f() { match x {",
                "A { .. } if b => super::super::c(),",
                "B => super::super::Kept } }",
            ),
            (
                "fn f() { match x {",
                "A => { super::super::b() }",
                "B => super::super::Kept } }",
            ),
            (
                "fn f(",
                "(a, b): Map<u8, super::super::B>,",
                "c: super::super::Kept) {}",
            ),
            ("struct S<", "const N: usize", ">(super::super::Kept);"),
            (
                "fn f() { S {",
                "a: B { c }.d(super::super::e()),",
                "f: super::super::Kept } }",
            ),
            (
                "fn f() { g(",
                "A { n: 1 }.b(super::super::B),",
                "super::super::Kept) }",
            ),
            (
                "fn f() { dsl!(",
                "a b: super::super::C,",
                "super::super::Kept) }",
            ),
        ] {
            let source = format!("{before}\n#[cfg(test)]\n{gated}\n{after}");
            let kept = after.contains("Kept").then(|| {
                let (written, rooted) = ("super::super::Kept", "crate::posts::Kept");
                (4, written.to_owned(), rooted.to_owned())
            });
            assert_eq!(refused(&source), Vec::from_iter(kept), "{source}");
        }
    }
}
