//! A path climbs one level at most: `super::` names a sibling of the same folder,
//! and anything further is written from the crate's root.
//!
//! Read off the tokens, since a path stands where syn parses nothing: in a macro's
//! and an attribute's arguments, and in the strings SeaORM takes one in.

use proc_macro2::{Delimiter, Ident, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::{Lit, Meta};

use super::evidence::gates_on_test;
use super::finding::Breach;

/// Every path of `file`, the source of `module`, climbing two levels or more, in
/// source order.
pub(super) fn climbs(file: &syn::File, module: Vec<String>) -> Vec<Breach> {
    let mut reader = Reader {
        module,
        found: Vec::new(),
    };
    reader.read(file.to_token_stream(), false);
    reader.found
}

struct Reader {
    /// The module the tokens stand in, from the crate's root.
    module: Vec<String>,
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
                TokenTree::Ident(word) if word == "super" => self.path(word, after),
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

    /// Reads the attribute a `#` opens, and hands back what follows it: past the item
    /// where it gates one on a test.
    fn attribute<'a>(&mut self, after: &'a [TokenTree]) -> &'a [TokenTree] {
        let (inner, group, rest) = match after {
            [TokenTree::Group(group), rest @ ..] => (false, group, rest),
            [TokenTree::Punct(bang), TokenTree::Group(group), rest @ ..]
                if bang.as_char() == '!' =>
            {
                (true, group, rest)
            }
            _ => return after,
        };
        if group.delimiter() != Delimiter::Bracket {
            return after;
        }
        match syn::parse2::<Meta>(group.stream()) {
            Ok(meta) if gates_on_test(&meta) => {
                if inner {
                    &[]
                } else {
                    past_item(rest)
                }
            }
            // A doc comment.
            Ok(Meta::NameValue(pair)) if pair.path.is_ident("doc") => rest,
            _ => {
                self.read(group.stream(), true);
                rest
            }
        }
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

    /// Reads the path `first` opens, and hands back what follows it.
    fn path<'a>(&mut self, first: &Ident, after: &'a [TokenTree]) -> &'a [TokenTree] {
        let (mut levels, mut named, mut left) = (1, String::new(), after);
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
                TokenTree::Ident(word) if word == "super" && named.is_empty() => levels += 1,
                TokenTree::Ident(word) => {
                    named.push_str("::");
                    named.push_str(&word.to_string());
                }
                // Shown here, and left to be read.
                TokenTree::Group(_) => {
                    named.push_str("::{…}");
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
        if levels > 1
            && let Some(depth) = self.module.len().checked_sub(levels)
        {
            let above: String = self.module[..depth]
                .iter()
                .map(|name| format!("::{name}"))
                .collect();
            self.found.push(Breach::Climb {
                line: first.span().start().line,
                levels,
                written: format!("{}{named}", vec!["super"; levels].join("::")),
                rooted: format!("crate{above}{named}"),
            });
        }
        left
    }
}

/// What follows the item opening `tokens`: after its `;`, or after its braces.
fn past_item(tokens: &[TokenTree]) -> &[TokenTree] {
    let end = tokens.iter().position(|tree| match tree {
        TokenTree::Punct(punct) => punct.as_char() == ';',
        TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
        _ => false,
    });
    &tokens[end.map_or(tokens.len(), |end| end + 1)..]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each path refused in `source`, the file of `posts::entities::post`: its line, as
    /// written, and as it is to be written.
    fn refused(source: &str) -> Vec<(usize, String, String)> {
        let file = syn::parse_file(source).unwrap_or_else(|e| panic!("{e}: {source}"));
        let module = ["posts", "entities", "post"].map(str::to_owned).to_vec();
        climbs(&file, module)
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
            "pub(super) fn f() {}",
            "// super::super::Model\nstruct A;",
            "/// super::super::Model\nstruct A;",
            "//! super::super::Model\nstruct A;",
            "const TEXT: &str = \"super::super::Model\";",
            "#[cfg(test)]\nuse super::super::Model;",
            "#[cfg(test)]\nmod inner {\n    use super::super::Model;\n}",
            "impl A {\n    #[cfg(test)]\n    fn f() -> super::super::Model {\n        super::super::load()\n    }\n}",
            "#![cfg(test)]\nuse super::super::Model;",
            "use super::super::super::super::Above;",
        ] {
            assert_eq!(refused(source), [], "{source}");
        }
    }
}
