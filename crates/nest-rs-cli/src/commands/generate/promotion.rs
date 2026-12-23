//! A feature's lone `entity.rs` becoming the first file of `entities/`, when
//! `g entity` adds a second: the [`Promotion`] moves it, writes each
//! `super::` path climbing out of it from the crate's root, and rewrites every path in the
//! feature naming the `entity` module — or refuses, naming the first
//! reference it cannot rewrite with certainty.
//!
//! Text, not a parse: SeaORM spells some paths inside string literals, which a
//! syntax tree leaves opaque, so every occurrence is read where it stands. What no string
//! holds is read off the tokens, which no comment shifts: the `{…}` group a path stands in,
//! and the `mod entity;` of the feature's index.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Group, Ident, TokenStream, TokenTree};
use syn::{Item, Visibility};

use super::support::{is_ident_char, words};
use crate::error::{CliError, CliResult, FileAction};
use crate::lint::path_attribute;
use crate::naming::{is_module_stem, path_segment};
use crate::scaffold::{Scaffold, Transform, ensure_lines};

/// The move of `<feature>/entity.rs` to `<feature>/entities/<stem>.rs`.
#[derive(Clone)]
pub(super) struct Promotion {
    /// The feature's directory.
    root: PathBuf,
    /// The feature's module name, as `crate::<feature>::` spells it.
    feature: String,
    /// The moved entity's file stem inside `entities/`.
    stem: String,
}

/// Why a reference cannot be rewritten with certainty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Uncertain {
    /// `use super::entity;` — later paths name the module through the import.
    ModuleImported,
    /// `entity::X` in a file below the feature root: it resolves through an
    /// import the move cannot follow.
    BarePath,
    /// A `super::` path whose count does not reach the feature from its file,
    /// an inline module's, or one through the feature by another root.
    UnreachedPath,
    /// `pub mod entity;`: the module is named from outside the feature.
    VisibleModule,
    /// A second `entity` module, inline or under a `#[path]`: it stays, and its paths read
    /// as those of the one that moves.
    SecondModule,
    /// An inline module in the moved file, whose `super::` counts from it, not
    /// from the feature.
    InlineModule,
    /// A `mod x;` or an `include!` in the moved file, whose file is found from where
    /// `entity.rs` stands.
    RelativeFile,
    /// A path climbing two levels or more through a group, `super::{super::X, Y}`, in
    /// which no `crate::` path stands.
    GroupedPath,
    /// A table no module in `entities/` can be named for: `super`, `blog-post`, `mod`.
    UnnameableTable,
}

impl Uncertain {
    fn describe(self) -> &'static str {
        match self {
            Self::ModuleImported => "an import of the `entity` module itself",
            Self::BarePath => "a bare `entity::` path, reached through an import",
            Self::UnreachedPath => {
                "a path to an `entity` module the move cannot place from this file"
            }
            Self::VisibleModule => "a visible `entity` module, which other modules may name",
            Self::SecondModule => "a second `entity` module beside the file `entity.rs`",
            Self::InlineModule => "an inline module, whose `super::` paths count from it",
            Self::RelativeFile => {
                "a `mod` or an `include` naming a file from where `entity.rs` stands"
            }
            Self::GroupedPath => "a path climbing more than one level through a `{…}` group",
            Self::UnnameableTable => "a table no module in `entities/` can be named for",
        }
    }
}

impl Promotion {
    pub(super) fn new(root: &Path, feature: &str, stem: &str) -> Self {
        Self {
            root: root.to_path_buf(),
            feature: feature.to_owned(),
            stem: stem.to_owned(),
        }
    }

    /// Where the entity lands.
    fn destination(&self) -> PathBuf {
        self.root.join("entities").join(format!("{}.rs", self.stem))
    }

    /// Queue the move, the feature's rewritten files and `entities/mod.rs`,
    /// with `mod_lines` folded into the one edit of the feature's `mod.rs`.
    /// Refuses, naming the file and line, before anything is queued when a
    /// reference cannot be rewritten with certainty.
    pub(super) fn queue(&self, s: &mut Scaffold, mod_lines: Vec<String>) -> CliResult<()> {
        let from = self.root.join("entity.rs");
        let source = read(&from)?;
        if !is_module_stem(&self.stem) {
            let at = source.find("table_name = \"").unwrap_or_default();
            return Err(self.refusal(&from, line_of(&source, at), Uncertain::UnnameableTable));
        }
        let tokens: TokenStream =
            syn::parse_str(&source).map_err(CliError::invalid_port_file(&from))?;
        if let Some((line, why)) = anchored(tokens) {
            return Err(self.refusal(&from, line, why));
        }
        if let Some(line) = grouped_climb(&source) {
            return Err(self.refusal(&from, line, Uncertain::GroupedPath));
        }
        self.rewrite(&source, 1)
            .map_err(|(line, why)| self.refusal(&from, line, why))?;

        let mut edits = Vec::new();
        for (path, depth) in rust_files(&self.root)? {
            if path == from {
                continue;
            }
            let source = read(&path)?;
            let rewritten = if depth == 0 {
                let index = syn::parse_str(&source).map_err(CliError::invalid_port_file(&path))?;
                self.rewrite_index(&source, &index)
            } else {
                self.rewrite(&source, depth)
            };
            rewritten.map_err(|(line, why)| self.refusal(&path, line, why))?;
            edits.push((path, depth));
        }

        let promotion = self.clone();
        let moved: Transform = Box::new(move |current: &str| {
            let out = promotion.rooted(&promotion.rewritten(current, 1));
            Ok((out != current).then_some(out))
        });
        s.move_to(&from, self.destination(), moved);
        for (path, depth) in edits {
            if depth == 0 {
                let promotion = self.clone();
                let lines = ensure_lines(
                    std::iter::once("mod entities;".to_owned())
                        .chain(mod_lines.clone())
                        .collect(),
                );
                s.edit(
                    path,
                    Box::new(move |current: &str| {
                        let index = syn::parse_str(current)?;
                        let rewritten = promotion
                            .rewrite_index(current, &index)
                            .ok()
                            .flatten()
                            .unwrap_or_else(|| current.to_owned());
                        let out = lines(&rewritten)?.unwrap_or(rewritten);
                        Ok((out != current).then_some(out))
                    }),
                );
            } else {
                s.edit(path, self.transform(depth));
            }
        }
        Ok(())
    }

    /// A transform rewriting a file at `depth`.
    fn transform(&self, depth: usize) -> Transform {
        let promotion = self.clone();
        Box::new(move |current: &str| {
            let out = promotion.rewritten(current, depth);
            Ok((out != current).then_some(out))
        })
    }

    /// `source`, a file at `depth`, as [`Self::rewrite`] leaves it.
    fn rewritten(&self, source: &str, depth: usize) -> String {
        self.rewrite(source, depth)
            .ok()
            .flatten()
            .unwrap_or_else(|| source.to_owned())
    }

    fn refusal(&self, path: &Path, line: usize, why: Uncertain) -> CliError {
        let remedy = match why {
            Uncertain::GroupedPath => "Give it a `use` of its own".to_owned(),
            Uncertain::UnnameableTable => {
                "Move the entity to `entities/` yourself, under a name of your own".to_owned()
            }
            Uncertain::RelativeFile => "Take it out of `entity.rs`".to_owned(),
            Uncertain::SecondModule => "Give it a name of its own".to_owned(),
            Uncertain::ModuleImported
            | Uncertain::BarePath
            | Uncertain::UnreachedPath
            | Uncertain::VisibleModule
            | Uncertain::InlineModule => format!(
                "Point it at `entities::{}` yourself (in the moved file, a `super::` path is \
                 written `crate::{}::`)",
                path_segment(&self.stem),
                self.feature,
            ),
        };
        CliError::EntityMoveUncertain {
            feature: self.feature.clone(),
            stem: self.stem.clone(),
            at: format!("{}:{line}", path.display()),
            what: why.describe(),
            remedy,
        }
    }

    /// `source`, the feature's `mod.rs`, with each `mod entity;` made `mod entities;` and
    /// every `entity::` path it starts naming `entities::<stem>::`. `index` is `source` read
    /// by `syn::parse_str`: `parse_file` cuts a byte order mark off, which shifts every byte.
    fn rewrite_index(
        &self,
        source: &str,
        index: &syn::File,
    ) -> Result<Option<String>, (usize, Uncertain)> {
        let mut declared = String::with_capacity(source.len());
        let mut last = 0;
        for item in &index.items {
            let Item::Mod(module) = item else {
                continue;
            };
            if module.ident != "entity" {
                continue;
            }
            let name = module.ident.span();
            if !matches!(module.vis, Visibility::Inherited) {
                return Err((name.start().line, Uncertain::VisibleModule));
            }
            if module.content.is_some() || path_attribute(&module.attrs).is_some() {
                return Err((name.start().line, Uncertain::SecondModule));
            }
            let at = name.byte_range();
            declared.push_str(&source[last..at.start]);
            declared.push_str("entities");
            last = at.end;
        }
        declared.push_str(&source[last..]);
        match self.rewrite(&declared, 0)? {
            Some(rewritten) => Ok(Some(rewritten)),
            None => Ok((last > 0).then_some(declared)),
        }
    }

    /// Every path naming the feature's `entity` module from a file `depth`
    /// modules below the feature, pointed at `entities::<stem>`, from the crate's root
    /// where it climbs more than one level.
    fn rewrite(&self, source: &str, depth: usize) -> Result<Option<String>, (usize, Uncertain)> {
        let elements = elements(source);
        let mut out = String::with_capacity(source.len());
        let mut last = 0;
        for at in words(source, "entity") {
            let segments = path_before(source, &elements, at);
            let rest = &source[at + "entity".len()..];
            let line = || line_of(source, at);
            let through_feature =
                matches!(segments.as_slice(), [.., last] if *last == self.feature);
            let crate_path = segments == ["crate", self.feature.as_str()];
            let relative =
                !segments.is_empty() && segments.iter().all(|s| *s == "super" || *s == "self");
            if rest.starts_with("::") {
                let certain = crate_path
                    || match depth {
                        0 => segments.is_empty() || segments == ["self"],
                        n => segments.len() == n && segments.iter().all(|s| *s == "super"),
                    };
                if certain {
                    let climbs = !crate_path && segments.len() > 1;
                    let from = if climbs {
                        let written = "super::".repeat(segments.len());
                        let Some(before) = source[..at].strip_suffix(written.as_str()) else {
                            return Err((line(), Uncertain::GroupedPath));
                        };
                        before.len()
                    } else {
                        at
                    };
                    out.push_str(&source[last..from]);
                    if climbs {
                        out.push_str("crate::");
                        out.push_str(&self.feature);
                        out.push_str("::");
                    }
                    out.push_str("entities::");
                    out.push_str(&path_segment(&self.stem));
                    last = at + "entity".len();
                } else if segments.is_empty() {
                    return Err((line(), Uncertain::BarePath));
                } else if relative || through_feature {
                    return Err((line(), Uncertain::UnreachedPath));
                }
            } else if relative || crate_path || through_feature || in_use_line(source, at) {
                return Err((line(), Uncertain::ModuleImported));
            }
        }
        if last == 0 {
            return Ok(None);
        }
        out.push_str(&source[last..]);
        Ok(Some(out))
    }

    /// `source`, the moved file's, with each path climbing out of it written from the
    /// crate's root, and `pub(super)` kept pointing at the feature.
    fn rooted(&self, source: &str) -> String {
        let source = source.replace("pub(super)", "pub(in super)");
        let feature = format!("crate::{}", self.feature);
        let mut out = String::with_capacity(source.len());
        let mut last = 0;
        for at in words(&source, "super") {
            let (end, levels) = climb(&source, at);
            let root = match levels {
                1 => feature.as_str(),
                2 => "crate",
                _ => continue,
            };
            // `self::super::` is `super::`.
            let from = source[..at].strip_suffix("self::").map_or(at, str::len);
            let opens = !source[..from].ends_with("::");
            let a_path = source[end..].starts_with("::") || source[..from].ends_with("pub(in ");
            if opens && a_path {
                out.push_str(&source[last..from]);
                out.push_str(root);
                last = end;
            }
        }
        out.push_str(&source[last..]);
        out
    }
}

fn read(path: &Path) -> CliResult<String> {
    std::fs::read_to_string(path).map_err(CliError::file(FileAction::Read, path))
}

/// Every `.rs` file under the feature, with its module's depth below it:
/// `mod.rs` 0, `service.rs` 1, `http/mod.rs` 1, `http/controller.rs` 2.
fn rust_files(root: &Path) -> CliResult<Vec<(PathBuf, usize)>> {
    let mut found = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, level)) = dirs.pop() {
        let entries = std::fs::read_dir(&dir).map_err(CliError::file(FileAction::List, &dir))?;
        for entry in entries {
            let path = entry
                .map_err(CliError::file(FileAction::List, &dir))?
                .path();
            if path.is_dir() {
                dirs.push((path, level + 1));
            } else if path.extension().is_some_and(|e| e == "rs") {
                let depth = if path.file_name().is_some_and(|n| n == "mod.rs") {
                    level
                } else {
                    level + 1
                };
                found.push((path, depth));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Where each element of a `{…}` group opens in `source`, to the brace opening its group,
/// both in bytes: read off the tokens, which no comment and no string shifts. A file that
/// is no Rust, which no build reads, has none, and its grouped paths read as bare ones.
fn elements(source: &str) -> HashMap<usize, usize> {
    fn gather(tokens: TokenStream, brace: Option<usize>, found: &mut HashMap<usize, usize>) {
        let mut opens = brace;
        for tree in tokens {
            let at = tree.span().byte_range().start;
            if let Some(brace) = opens.take() {
                found.insert(at, brace);
            }
            match tree {
                TokenTree::Group(group) => {
                    let brace = (group.delimiter() == Delimiter::Brace).then_some(at);
                    gather(group.stream(), brace, found);
                }
                TokenTree::Punct(comma) if comma.as_char() == ',' => opens = brace,
                _ => {}
            }
        }
    }
    let mut found = HashMap::new();
    if let Ok(tokens) = source.parse::<TokenStream>() {
        gather(tokens, None, &mut found);
    }
    found
}

/// The line of the first `super` opening an element of a `…::{…}` group, if any.
fn grouped_climb(source: &str) -> Option<usize> {
    let elements = elements(source);
    words(source, "super")
        .find(|at| elements.contains_key(at) && !path_before(source, &elements, *at).is_empty())
        .map(|at| line_of(source, at))
}

/// The line of `source` the byte `at` stands on, counted from one.
fn line_of(source: &str, at: usize) -> usize {
    source[..at].matches('\n').count() + 1
}

/// The path segments right before `at`, read back over `segment::` pairs:
/// `super::super::` → `["super", "super"]`, nothing → `[]`, and, from an element of a
/// group, over what opens the group: `super::{author, super::` reads the same.
fn path_before<'a>(source: &'a str, elements: &HashMap<usize, usize>, at: usize) -> Vec<&'a str> {
    let mut segments = Vec::new();
    let mut end = at;
    loop {
        let Some(before) = source[..end].strip_suffix("::") else {
            let Some(&brace) = elements.get(&end) else {
                break;
            };
            end = brace;
            continue;
        };
        let start = before
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_ident_char(*c))
            .last()
            .map_or(before.len(), |(i, _)| i);
        if start == before.len() {
            break;
        }
        segments.push(&before[start..]);
        end = start;
    }
    segments.reverse();
    segments
}

/// Where the run of `super` opening at `at` ends, and how many it holds.
fn climb(source: &str, at: usize) -> (usize, usize) {
    let (mut end, mut levels) = (at + "super".len(), 1);
    while let Some(rest) = source[end..].strip_prefix("::super")
        && !rest.starts_with(is_ident_char)
    {
        levels += 1;
        end += "::super".len();
    }
    (end, levels)
}

/// Whether `at` stands in a `use` declaration opening its line, in any visibility, and
/// in no comment beside it.
fn in_use_line(source: &str, at: usize) -> bool {
    let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
    let before = &source[start..at];
    if before.contains("//") || before.rfind("/*") > before.rfind("*/") {
        return false;
    }
    let line = source[start..].trim_start();
    let line = match line.strip_prefix("pub") {
        Some(rest) if rest.starts_with('(') => rest.split_once(')').map_or(rest, |(_, r)| r),
        Some(rest) => rest,
        None => line,
    };
    line.trim_start().starts_with("use ")
}

/// What of `tokens`, the moved file's, counts from where the file stands, by its line: an
/// inline module, or a file named from there.
fn anchored(tokens: TokenStream) -> Option<(usize, Uncertain)> {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    (0..trees.len()).find_map(|at| {
        let why = match &trees[at..] {
            [
                TokenTree::Ident(word),
                TokenTree::Ident(_),
                TokenTree::Group(_),
                ..,
            ] if word == "mod" => Uncertain::InlineModule,
            [
                TokenTree::Ident(word),
                TokenTree::Ident(_),
                TokenTree::Punct(end),
                ..,
            ] if word == "mod" && end.as_char() == ';' => Uncertain::RelativeFile,
            [
                TokenTree::Ident(word),
                TokenTree::Punct(bang),
                TokenTree::Group(argument),
                ..,
            ] if bang.as_char() == '!' && includes(word, argument) => Uncertain::RelativeFile,
            [TokenTree::Group(group), ..] => return anchored(group.stream()),
            _ => return None,
        };
        Some((trees[at].span().start().line, why))
    })
}

/// Whether `word!(…)` takes in a file named from the source's own folder: a path another
/// macro builds, as from `CARGO_MANIFEST_DIR`, is not one.
fn includes(word: &Ident, argument: &Group) -> bool {
    matches!(
        word.to_string().as_str(),
        "include" | "include_str" | "include_bytes"
    ) && matches!(
        argument.stream().into_iter().next(),
        Some(TokenTree::Literal(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn promotion() -> Promotion {
        Promotion::new(Path::new("posts"), "posts", "post")
    }

    /// What the move makes of `source`, the feature's `mod.rs`.
    fn indexed(source: &str) -> Result<Option<String>, (usize, Uncertain)> {
        let index = syn::parse_str(source).expect("the index parses");
        promotion().rewrite_index(source, &index)
    }

    #[test]
    fn the_moved_file_writes_its_paths_from_the_crate_s_root() {
        let source = "#[expose(name = \"Post\", service = super::service::PostsService)]\n\
                      use super::super::orgs::Entity;\n\
                      pub(super) fn helper() {}\n\
                      pub(in super::super) fn shared() {}\n\
                      #[sea_orm(belongs_to = \"super::author::Entity\")]\n\
                      use self::super::service::PostsService;\n\
                      pub(in self::super) fn kept() {}\n\
                      use super::{service::PostsService, author::Entity};\n";
        assert_eq!(
            promotion().rooted(source),
            "#[expose(name = \"Post\", service = crate::posts::service::PostsService)]\n\
             use crate::orgs::Entity;\n\
             pub(in crate::posts) fn helper() {}\n\
             pub(in crate) fn shared() {}\n\
             #[sea_orm(belongs_to = \"crate::posts::author::Entity\")]\n\
             use crate::posts::service::PostsService;\n\
             pub(in crate::posts) fn kept() {}\n\
             use crate::posts::{service::PostsService, author::Entity};\n"
        );
    }

    #[test]
    fn a_path_reaching_the_feature_names_the_moved_module() {
        let service = "use super::entity::{CreatePost, Entity as Posts};\n";
        assert_eq!(
            promotion().rewrite(service, 1).unwrap().as_deref(),
            Some("use super::entities::post::{CreatePost, Entity as Posts};\n")
        );
        let controller = "use super::super::entity::Model;\nuse crate::posts::entity::Column;\n";
        assert_eq!(
            promotion().rewrite(controller, 2).unwrap().as_deref(),
            Some(
                "use crate::posts::entities::post::Model;\nuse crate::posts::entities::post::Column;\n"
            )
        );
    }

    #[test]
    fn a_path_in_a_group_is_read_from_what_opens_it() {
        for (depth, source, written) in [
            (
                1,
                "use super::{service::PostsService, entity::Model};",
                "use super::{service::PostsService, entities::post::Model};",
            ),
            (
                1,
                "use super::{\n    // a row } kept\n    entity::Model,\n};",
                "use super::{\n    // a row } kept\n    entities::post::Model,\n};",
            ),
            (
                2,
                "use crate::{orgs::Org, posts::{entity::Model, PostsService}};",
                "use crate::{orgs::Org, posts::{entities::post::Model, PostsService}};",
            ),
            (
                0,
                "pub use self::{entity::Entity, service::PostsService};",
                "pub use self::{entities::post::Entity, service::PostsService};",
            ),
            (
                1,
                "use sea_orm::{ActiveValue, Set};\nuse super::entity::Model;",
                "use sea_orm::{ActiveValue, Set};\nuse super::entities::post::Model;",
            ),
        ] {
            assert_eq!(
                promotion().rewrite(source, depth).unwrap().as_deref(),
                Some(written),
                "{source}"
            );
        }
    }

    #[test]
    fn a_module_named_for_a_keyword_is_spelled_raw() {
        let service = "use super::entity::{CreateMatch, Entity as Matches};\n";
        assert_eq!(
            Promotion::new(Path::new("matches"), "matches", "match")
                .rewrite(service, 1)
                .unwrap()
                .as_deref(),
            Some("use super::entities::r#match::{CreateMatch, Entity as Matches};\n")
        );
    }

    #[test]
    fn the_index_declares_and_re_exports_the_moved_module() {
        let index =
            "mod entity;\nmod service;\n\npub use entity::*;\npub use service::PostsService;\n";
        assert_eq!(
            indexed(index).unwrap().as_deref(),
            Some(
                "mod entities;\nmod service;\n\npub use entities::post::*;\npub use service::PostsService;\n"
            )
        );
    }

    #[test]
    fn each_declaration_of_the_module_is_rewritten_where_it_stands() {
        for (source, written) in [
            (
                "mod entity; // the row\npub use entity::*;\n",
                "mod entities; // the row\npub use entities::post::*;\n",
            ),
            (
                "/* the row */ mod entity;\n",
                "/* the row */ mod entities;\n",
            ),
            ("mod entity; mod service;\n", "mod entities; mod service;\n"),
            (
                "#[cfg(unix)]\nmod entity;\n#[cfg(not(unix))] mod entity;\n",
                "#[cfg(unix)]\nmod entities;\n#[cfg(not(unix))] mod entities;\n",
            ),
            (
                "// mod entity;\nmod entity;\n",
                "// mod entity;\nmod entities;\n",
            ),
            ("\u{feff}mod entity;\n", "\u{feff}mod entities;\n"),
            (
                "mod entity;\nmod legacy {\n    mod entity;\n}\n",
                "mod entities;\nmod legacy {\n    mod entity;\n}\n",
            ),
        ] {
            assert_eq!(
                indexed(source).unwrap().as_deref(),
                Some(written),
                "{source}"
            );
        }
    }

    #[test]
    fn what_names_no_module_of_the_feature_is_left_alone() {
        for (depth, source) in [
            (
                1,
                "use sea_orm::entity::prelude::*;\n\
                 let entity = load();\n\
                 // every entity is checked\n\
                 let entity_id = entity.id;\n",
            ),
            (0, "use sea_orm::{entity::prelude::*, ActiveValue};"),
            (1, "use sea_orm::{entity::prelude::*, ActiveValue};"),
            (2, "use sea_orm::{entity::prelude::*, ActiveValue};"),
            (0, "pub use http::{entity::Model};"),
            (
                1,
                "use super::{\n    // every entity is checked\n    author::Author,\n};",
            ),
            (
                1,
                "use super::{ // every entity is checked\n    author::Author,\n};",
            ),
            (1, "use super::{/* no entity */ author::Author};"),
        ] {
            assert_eq!(promotion().rewrite(source, depth), Ok(None), "{source}");
        }
    }

    #[test]
    fn a_reference_it_cannot_place_is_refused_by_its_line() {
        for (source, depth, why) in [
            ("use super::entity;\n", 1, Uncertain::ModuleImported),
            (
                "\nuse super::{entity, service};\n",
                1,
                Uncertain::ModuleImported,
            ),
            ("fn f() -> entity::Model {}\n", 1, Uncertain::BarePath),
            ("use super::entity::Model;\n", 2, Uncertain::UnreachedPath),
            ("use crate::posts::entity;\n", 2, Uncertain::ModuleImported),
            (
                "use super::{\n    service::PostsService,\n    entity,\n};",
                1,
                Uncertain::ModuleImported,
            ),
            (
                "use super::super::{entity::Model, PostsService};",
                2,
                Uncertain::GroupedPath,
            ),
            (
                "use super::{\n    super::entity::Model,\n    module::PostsHttpModule,\n};",
                2,
                Uncertain::GroupedPath,
            ),
            (
                "use super::{super::entity::Model, service::PostsService};",
                1,
                Uncertain::UnreachedPath,
            ),
        ] {
            let refused = promotion().rewrite(source, depth).unwrap_err();
            let line = source.lines().position(|l| l.contains("entity")).unwrap() + 1;
            assert_eq!(refused, (line, why), "{source}");
        }
        for (source, refused) in [
            ("pub mod entity;\n", (1, Uncertain::VisibleModule)),
            (
                "mod service;\npub(crate) mod entity; // the row\n",
                (2, Uncertain::VisibleModule),
            ),
            (
                "#[path = \"entity_other.rs\"]\nmod entity;\nmod entity;\n",
                (2, Uncertain::SecondModule),
            ),
            (
                "mod entity;\nmod entity {\n}\n",
                (2, Uncertain::SecondModule),
            ),
        ] {
            assert_eq!(indexed(source), Err(refused), "{source}");
        }
    }

    #[test]
    fn what_counts_from_where_the_file_stands_is_found_by_its_line() {
        for (source, found) in [
            (
                "#[cfg(test)]\nmod tests {\n}\n",
                Some((2, Uncertain::InlineModule)),
            ),
            (
                "pub(crate) mod scopes {\n}\n",
                Some((1, Uncertain::InlineModule)),
            ),
            (
                "#[cfg(test)]\nmod tests;\n",
                Some((2, Uncertain::RelativeFile)),
            ),
            ("mod columns;\n", Some((1, Uncertain::RelativeFile))),
            (
                "#[path = \"columns.rs\"]\npub mod columns;\n",
                Some((2, Uncertain::RelativeFile)),
            ),
            (
                "include!(\"columns.rs\");\n",
                Some((1, Uncertain::RelativeFile)),
            ),
            (
                "const SEED: &str = std::include_str!(\"seed.json\");\n",
                Some((1, Uncertain::RelativeFile)),
            ),
            (
                "const SEED: &[u8] = include_bytes!(\"seed.bin\");\n",
                Some((1, Uncertain::RelativeFile)),
            ),
            (
                "#[doc = include_str!(\"post.md\")]\nstruct Model;\n",
                Some((1, Uncertain::RelativeFile)),
            ),
            (
                "const SEED: &str = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/seed.json\"));\n",
                None,
            ),
            (
                "// mod tests;\n/// include_str!(\"post.md\")\nfn include(path: &str) {}\n",
                None,
            ),
        ] {
            let tokens = source.parse().expect("the source lexes");
            assert_eq!(anchored(tokens), found, "{source}");
        }
    }

    #[test]
    fn a_climb_through_a_group_is_found_by_its_line() {
        for (source, line) in [
            (
                "use super::{\n    super::orgs::Entity as Orgs,\n    service::PostsService,\n};\n",
                Some(2),
            ),
            (
                "use super::{\n    // a row } kept\n    super::orgs::Entity as Orgs,\n};\n",
                Some(3),
            ),
            (
                "use super::{service::PostsService, author::Entity};\n\
                 use super::super::orgs::Entity;\nfn f() {\n    super::load()\n}\n",
                None,
            ),
        ] {
            assert_eq!(grouped_climb(source), line, "{source}");
        }
    }
}
