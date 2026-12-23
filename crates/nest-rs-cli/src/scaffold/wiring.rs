//! Idempotent source edits — the "auto-wiring" half of the scaffolder.
//!
//! Each function returns a [`Transform`]: given a file's current text it answers
//! `Some(new_text)` when it changed something, `None` when the wiring is already
//! present (re-running a generator is a no-op), and `syn`'s refusal of a source
//! that does not parse. What a file declares, and the line each declaration ends
//! on, are read off its syntax; the list in `imports = [ … ]` alone is anchored on
//! the shapes our own templates emit.

use std::mem::discriminant;

use syn::spanned::Spanned;
use syn::{Ident, Item, ItemMod, UseTree};

use crate::lint::is_cfg_test;

/// A pure, idempotent rewrite of a file's contents, refused where it edits a
/// source that does not parse.
pub(crate) type Transform = Box<dyn Fn(&str) -> syn::Result<Option<String>> + Send + Sync>;

/// Ensure a single `mod`/`pub mod`/`use` declaration line is present.
pub(crate) fn ensure_decl(line: &str) -> Transform {
    ensure_lines(vec![line.to_string()])
}

/// Ensure several `mod` and `use` lines are present in one pass — one `edit` per
/// file, since two would clobber each other. What the file does not make already
/// lands below the last whole declaration of its kind, else below the last `mod`
/// or `use`, else at the end.
pub(crate) fn ensure_lines(new_lines: Vec<String>) -> Transform {
    let new_lines: Vec<String> = new_lines
        .into_iter()
        .map(|l| l.trim_end().to_string())
        .collect();
    Box::new(move |content: &str| {
        let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
        refuse_unserved(&lines, new_lines.iter().map(String::as_str))?;
        let mut changed = false;
        for line in &new_lines {
            let file = parse(&lines)?;
            let new: Item = syn::parse_str(line)?;
            let kind = discriminant(&new);
            let at = end_of_last(&file, |item| {
                is_declaration(item) && discriminant(item) == kind
            })
            .or_else(|| end_of_last(&file, is_declaration))
            .unwrap_or(lines.len());
            for (below, declaration) in lacking(&file, line, &new)?.into_iter().enumerate() {
                lines.insert(at + below, declaration);
                changed = true;
            }
        }
        Ok(changed.then(|| rejoin(&lines, content)))
    })
}

/// Ensure every `(use_path, ident)` is imported into a
/// `#[module(imports = [ … ])]` block: `use <use_path>;` among the top-of-file
/// `use` lines, and the bare `<ident>,` entry before the closing `]` — a
/// `#[module(…)]` listing no imports yet gains its `imports = [<ident>]`.
///
/// A slice, so a caller wiring two modules lands them in **one** transform.
pub(crate) fn ensure_module_imports(imports: &[(&str, &str)]) -> Transform {
    let imports: Vec<(String, String)> = imports
        .iter()
        .map(|(use_path, ident)| (format!("use {use_path};"), (*ident).to_owned()))
        .collect();
    Box::new(move |content: &str| {
        let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
        refuse_unserved(
            &lines,
            imports.iter().map(|(use_line, _)| use_line.as_str()),
        )?;
        let mut changed = false;
        for (use_line, ident) in &imports {
            changed |= insert_module_import(&mut lines, use_line, ident)?;
        }
        Ok(changed.then(|| rejoin(&lines, content)))
    })
}

/// One import into `lines`, in place. `true` when it wrote something.
fn insert_module_import(lines: &mut Vec<String>, use_line: &str, ident: &str) -> syn::Result<bool> {
    let mut changed = false;

    // 1. The `use` import, below the last of its crate's, else below the last.
    let file = parse(lines)?;
    let new: Item = syn::parse_str(use_line)?;
    let of_its_crate = |item: &Item| root_of(item).is_some_and(|root| Some(root) == root_of(&new));
    let at = end_of_last(&file, of_its_crate)
        .or_else(|| end_of_last(&file, |item| matches!(item, Item::Use(_))))
        .unwrap_or_else(|| top(&file));
    for import in lacking(&file, use_line, &new)? {
        lines.insert(at, import);
        changed = true;
    }

    // 2. The entry inside `imports = [ … ]`, opening the list where there is none.
    match imports_span(lines) {
        None => changed |= open_imports(lines, ident),
        Some((start, end)) if !lines[start..=end].iter().any(|l| entry_matches(l, ident)) => {
            if start == end {
                // Single-line `imports = [A, B]` — splice into the brackets.
                if let Some(spliced) = splice_inline(&lines[start], ident) {
                    lines[start] = spliced;
                    changed = true;
                }
            } else {
                let indent = entry_indent(lines, end);
                lines.insert(end, format!("{indent}{ident},"));
                changed = true;
            }
        }
        Some(_) => {}
    }

    Ok(changed)
}

fn parse(lines: &[String]) -> syn::Result<syn::File> {
    syn::parse_file(&lines.join("\n"))
}

/// Refuse the file one of `new` cannot join, before any of them is inserted: a
/// refusal's line is then the file's own.
fn refuse_unserved<'a>(lines: &[String], new: impl Iterator<Item = &'a str>) -> syn::Result<()> {
    let file = parse(lines)?;
    for line in new {
        lacking(&file, line, &syn::parse_str(line)?)?;
    }
    Ok(())
}

/// Whether the build reads the module from a file of its own name, the only form a run
/// writes files for.
pub(crate) fn in_its_own_file(module: &ItemMod) -> bool {
    module.content.is_none()
        && !module
            .attrs
            .iter()
            .any(|attribute| attribute.path().is_ident("path") || is_cfg_test(attribute))
}

/// What of `new`, the declaration `line` spells, `file` does not make already:
/// nothing for a module of its name in a file of its own, whatever the visibility, and
/// for a `use` the paths no `use` names yet, `line` itself where that is all of them.
/// Refused where the file makes it in a form the build, or the run's files, get nothing
/// from.
fn lacking(file: &syn::File, line: &str, new: &Item) -> syn::Result<Vec<String>> {
    let whole = || vec![line.to_owned()];
    Ok(match new {
        Item::Mod(new) => {
            let of_its_name = || {
                file.items.iter().filter_map(|item| match item {
                    Item::Mod(held) if held.ident == new.ident => Some(held),
                    _ => None,
                })
            };
            if of_its_name().any(in_its_own_file) {
                return Ok(Vec::new());
            }
            if let Some(held) = of_its_name().next() {
                let name = &held.ident;
                let how = if held.attrs.iter().any(is_cfg_test) {
                    "for a test build alone"
                } else if held.content.is_some() {
                    "inline"
                } else {
                    "under a `#[path]`"
                };
                return Err(syn::Error::new(
                    name.span(),
                    format!(
                        "`{name}` is declared here {how}, so the build reads none of the files \
                         this run writes for it: declare it `mod {name};`, its items in its own \
                         file, or rename it, then re-run"
                    ),
                ));
            }
            whole()
        }
        Item::Use(new) => {
            let (mut held, mut in_tests) = (Vec::new(), Vec::new());
            for item in &file.items {
                let Item::Use(item) = item else { continue };
                if item.attrs.iter().any(is_cfg_test) {
                    let mut named = Vec::new();
                    paths(&item.tree, "", &mut named);
                    in_tests.extend(named.into_iter().map(|path| (path, item.use_token.span)));
                } else {
                    paths(&item.tree, "", &mut held);
                }
            }
            let mut named = Vec::new();
            paths(&new.tree, "", &mut named);
            let all = named.len();
            named.retain(|path| !held.contains(path));
            if let Some((path, at)) = in_tests.iter().find(|(path, _)| named.contains(path)) {
                return Err(syn::Error::new(
                    *at,
                    format!(
                        "`{path}` is imported here for a test build alone, and this run needs it \
                         in every build: drop its `#[cfg]`, then re-run"
                    ),
                ));
            }
            if named.len() == all {
                return Ok(whole());
            }
            let visibility = line.split("use ").next().unwrap_or_default();
            named
                .iter()
                .map(|path| format!("{visibility}use {path};"))
                .collect()
        }
        _ => whole(),
    })
}

/// Each path a `use` tree names, spelled whole, a leading `self::` read as the
/// file's own module.
fn paths(tree: &UseTree, above: &str, out: &mut Vec<String>) {
    match tree {
        UseTree::Path(step) if above.is_empty() && step.ident == "self" => {
            paths(&step.tree, above, out);
        }
        UseTree::Path(step) => paths(&step.tree, &format!("{above}{}::", step.ident), out),
        UseTree::Name(name) => out.push(format!("{above}{}", name.ident)),
        UseTree::Rename(renamed) => {
            out.push(format!("{above}{} as {}", renamed.ident, renamed.rename));
        }
        UseTree::Glob(_) => out.push(format!("{above}*")),
        UseTree::Group(group) => {
            for tree in &group.items {
                paths(tree, above, out);
            }
        }
    }
}

/// A `use`, or a module in a file of its own: an inline module is a body.
fn is_declaration(item: &Item) -> bool {
    match item {
        Item::Mod(module) => module.content.is_none(),
        Item::Use(_) => true,
        _ => false,
    }
}

/// The line the last item of `file` that `joins` names ends on.
fn end_of_last(file: &syn::File, joins: impl Fn(&Item) -> bool) -> Option<usize> {
    let last = file.items.iter().rfind(|item| joins(item))?;
    Some(last.span().end().line)
}

/// The first word a `use` opens with, its crate's.
fn root_of(item: &Item) -> Option<&Ident> {
    match item {
        Item::Use(import) => match &import.tree {
            UseTree::Path(step) => Some(&step.ident),
            _ => None,
        },
        _ => None,
    }
}

/// The line `file`'s own `//!` and inner attributes end on, above which no item
/// compiles.
fn top(file: &syn::File) -> usize {
    file.attrs
        .last()
        .map_or(0, |attribute| attribute.span().end().line)
}

/// `content` with `block` above every item, below the file's `//!` and inner
/// attributes.
pub(crate) fn above_every_item(content: &str, block: &str) -> syn::Result<String> {
    let at = top(&syn::parse_file(content)?);
    let head: usize = content.split_inclusive('\n').take(at).map(str::len).sum();
    let (head, rest) = content.split_at(head);
    if head.is_empty() {
        return Ok(format!("{block}\n{rest}"));
    }
    Ok(format!(
        "{}\n\n{block}\n{}",
        head.trim_end(),
        rest.trim_start_matches('\n')
    ))
}

/// Line range `[start..=end]` where `start` is the line containing
/// `imports = [` and `end` is the line holding its closing `]`.
fn imports_span(lines: &[String]) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| l.contains("imports = ["))?;
    // Single-line form: `imports = [A, B]` on one line.
    if lines[start].contains(']') {
        return Some((start, start));
    }
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with(']'))
        .map(|i| start + 1 + i)?;
    Some((start, end))
}

/// Open `imports = [<ident>]` in the first `#[module(` of `lines`, which lists
/// none: inline after the parenthesis, or on a line of its own when the
/// attribute's arguments start on the next one. `false` when there is none.
fn open_imports(lines: &mut Vec<String>, ident: &str) -> bool {
    let Some(at) = lines.iter().position(|l| l.contains("#[module(")) else {
        return false;
    };
    if lines[at].trim_end().ends_with("#[module(") {
        lines.insert(at + 1, format!("    imports = [{ident}],"));
    } else {
        lines[at] = lines[at].replacen("#[module(", &format!("#[module(imports = [{ident}], "), 1);
    }
    true
}

/// Splice `ident` before the `]` of a single-line `imports = [ … ]`.
fn splice_inline(line: &str, ident: &str) -> Option<String> {
    let open = line.find('[')?;
    let close = line[open..].find(']').map(|i| open + i)?;
    let inner = line[open + 1..close].trim();
    let new_inner = if inner.is_empty() {
        ident.to_string()
    } else {
        format!("{inner}, {ident}")
    };
    Some(format!("{}{new_inner}{}", &line[..=open], &line[close..]))
}

fn entry_matches(line: &str, ident: &str) -> bool {
    line.split([',', '[', ']', ' ', '\t'])
        .any(|tok| tok == ident)
}

/// Indentation to use for a new entry inserted before the `]` at `end`,
/// copied from the preceding entry when there is one.
fn entry_indent(lines: &[String], end: usize) -> String {
    if end > 0 && !lines[end - 1].contains("imports = [") {
        let ws: String = lines[end - 1]
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect();
        if !ws.is_empty() {
            return ws;
        }
    }
    "        ".to_string()
}

/// Re-join preserving whether the original ended with a trailing newline.
fn rejoin(lines: &[String], original: &str) -> String {
    let joined = lines.join("\n");
    if original.ends_with('\n') {
        format!("{joined}\n")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_decl_groups_and_is_idempotent() {
        let src = "mod module;\nmod service;\n\npub use module::Foo;\n";
        let t = ensure_decl("pub mod http;");
        let out = t(src).expect("parses").expect("inserts");
        assert!(out.contains("pub mod http;"));
        // grouped after `mod` decls, before the blank line / pub use
        let idx_mod = out.find("pub mod http;").unwrap();
        let idx_use = out.find("pub use module::Foo;").unwrap();
        assert!(idx_mod < idx_use);
        assert!(
            ensure_decl("pub mod http;")(&out)
                .expect("parses")
                .is_none()
        );
    }

    #[test]
    fn ensure_module_import_into_multiline_block() {
        let src = "use nest_rs_core::module;\nuse nest_rs_http::HttpModule;\n\n#[module(\n    imports = [\n        HttpModule,\n    ],\n)]\npub struct AppModule;\n";
        let one =
            || ensure_module_imports(&[("features::posts::PostsHttpModule", "PostsHttpModule")]);
        let out = one()(src).expect("parses").expect("inserts");
        assert!(out.contains("use features::posts::PostsHttpModule;"));
        assert!(out.contains("        PostsHttpModule,"));
        // entry sits inside the imports array, before the closing bracket
        let entry = out.find("PostsHttpModule,").unwrap();
        let close = out.find("    ],").unwrap();
        assert!(entry < close);
        assert!(one()(&out).expect("parses").is_none());
    }

    #[test]
    fn ensure_module_import_single_line_block() {
        let src = "use nest_rs_http::HttpModule;\n\n#[module(imports = [HttpModule])]\npub struct AppModule;\n";
        let t = ensure_module_imports(&[("crate::posts::PostsHttpModule", "PostsHttpModule")]);
        let out = t(src).expect("parses").expect("inserts");
        assert!(out.contains("PostsHttpModule"));
        assert!(out.contains("use crate::posts::PostsHttpModule;"));
    }

    #[test]
    fn ensure_module_import_opens_the_list_a_module_lacks() {
        for (src, opened) in [
            (
                "use nest_rs::core::module;\n\n#[module(providers = [PostsService])]\npub struct PostsModule;\n",
                "#[module(imports = [EventsModule], providers = [PostsService])]",
            ),
            (
                "use nest_rs::core::module;\n\n#[module(\n    providers = [PostsService],\n)]\npub struct PostsModule;\n",
                "#[module(\n    imports = [EventsModule],\n    providers = [PostsService],",
            ),
        ] {
            let t = || ensure_module_imports(&[("nest_rs::events::EventsModule", "EventsModule")]);
            let out = t()(src).expect("parses").expect("inserts");
            assert!(
                out.contains("use nest_rs::core::module;\nuse nest_rs::events::EventsModule;\n"),
                "beside the imports of its crate: {out}",
            );
            assert!(out.contains(opened), "{out}");
            assert!(t()(&out).expect("parses").is_none(), "idempotent: {out}");
        }
    }

    #[test]
    fn ensure_module_imports_lands_every_pair_in_one_pass() {
        let src = "use nest_rs_core::module;\n\n#[module(\n    imports = [\n        HttpModule,\n    ],\n)]\npub struct AppModule;\n";
        let pairs = [
            ("features::authn::AuthnModule", "AuthnModule"),
            ("features::authz::AuthzModule", "AuthzModule"),
        ];
        let out = ensure_module_imports(&pairs)(src)
            .expect("parses")
            .expect("inserts");
        for (use_path, ident) in pairs {
            assert!(out.contains(&format!("use {use_path};")), "{out}");
            assert!(out.contains(&format!("        {ident},")), "{out}");
        }
        assert!(
            ensure_module_imports(&pairs)(&out)
                .expect("parses")
                .is_none(),
            "idempotent"
        );
    }

    fn edited(transform: Transform, source: &str) -> Option<String> {
        transform(source).expect("parses")
    }

    #[test]
    fn a_declaration_lands_below_the_whole_one_before_it() {
        let source = "mod commands;\nmod service;\n\npub use service::PostsService;\n\
                      pub use commands::{\n    ArchivePostCommand,\n    ArchivedPost,\n};\n\n\
                      #[cfg(test)]\nmod tests {\n    use super::*;\n    mod nested;\n}\n";
        let added = ensure_lines(vec![
            "pub mod http;".to_owned(),
            "pub use http::PostsHttpModule;".to_owned(),
        ]);
        assert_eq!(
            edited(added, source).as_deref(),
            Some(
                "mod commands;\nmod service;\npub mod http;\n\npub use service::PostsService;\n\
                 pub use commands::{\n    ArchivePostCommand,\n    ArchivedPost,\n};\n\
                 pub use http::PostsHttpModule;\n\n\
                 #[cfg(test)]\nmod tests {\n    use super::*;\n    mod nested;\n}\n"
            )
        );
    }

    #[test]
    fn a_declaration_the_file_makes_is_not_written_again() {
        for (line, source) in [
            ("mod commands;", "pub(crate) mod commands;\n"),
            ("mod entities;", "pub mod entities;\n"),
            (
                "pub mod queue;",
                "#[cfg(feature = \"queue\")]\nmod queue;\n",
            ),
            (
                "pub mod queue;",
                "#[cfg(test)]\nmod queue {}\n#[cfg(not(test))]\nmod queue;\n",
            ),
            (
                "pub use commands::{PostsQueue, ProcessPostCommand};",
                "pub use commands::{\n    ArchivePostCommand,\n    PostsQueue,\n    ProcessPostCommand,\n};\n",
            ),
            (
                "pub use http::PostsHttpModule;",
                "pub use self::http::PostsHttpModule;\n",
            ),
        ] {
            assert_eq!(edited(ensure_decl(line), source), None, "{line}");
        }
        assert_eq!(
            edited(
                ensure_module_imports(&[("nest_rs::events::EventsModule", "EventsModule")]),
                "use nest_rs::{core::module, events::EventsModule};\n\n\
                 #[module(imports = [EventsModule])]\npub struct PostsModule;\n",
            ),
            None
        );
        assert_eq!(
            edited(
                ensure_decl("pub use commands::{ProcessPostCommand, PostsQueue};"),
                "mod commands;\npub use commands::PostsQueue;\n",
            )
            .as_deref(),
            Some(
                "mod commands;\npub use commands::PostsQueue;\npub use commands::ProcessPostCommand;\n"
            ),
            "the rest of a group made in part"
        );
    }

    #[test]
    fn a_declaration_the_build_does_not_read_is_refused_at_its_line() {
        for (lines, source, line, said) in [
            (
                &["pub mod queue;"][..],
                "mod service;\n\nmod queue {}\n",
                3,
                "inline",
            ),
            (
                &["mod commands;"][..],
                "#[path = \"jobs.rs\"]\nmod commands;\n",
                2,
                "`#[path]`",
            ),
            (
                &["pub mod queue;"][..],
                "#[cfg(test)]\nmod queue;\n",
                2,
                "for a test build alone",
            ),
            (
                &["pub mod queue;"][..],
                "#[cfg(all(test, unix))]\nmod queue;\n",
                2,
                "for a test build alone",
            ),
            (
                &["pub use queue::PostsQueueModule;"][..],
                "mod queue;\n#[cfg(test)]\nuse queue::PostsQueueModule;\n",
                3,
                "for a test build alone",
            ),
            // The line is the file's own, whatever the run writes above it.
            (
                &["mod entity;", "pub mod queue;"][..],
                "mod service;\nmod queue {}\n",
                2,
                "inline",
            ),
        ] {
            let lines = lines.iter().map(|line| (*line).to_owned()).collect();
            let refused = ensure_lines(lines)(source).expect_err(source);
            assert_eq!(refused.span().start().line, line, "{source}: {refused}");
            assert!(refused.to_string().contains(said), "{source}: {refused}");
        }
    }

    #[test]
    fn an_import_lands_below_the_whole_import_before_it() {
        let source = "use nest_rs::{\n    core::module,\n    http::HttpModule,\n};\n\n\
                      #[module(imports = [HttpModule])]\npub struct AppModule;\n";
        assert_eq!(
            edited(
                ensure_module_imports(&[("features::posts::PostsHttpModule", "PostsHttpModule")]),
                source,
            )
            .as_deref(),
            Some(
                "use nest_rs::{\n    core::module,\n    http::HttpModule,\n};\n\
                 use features::posts::PostsHttpModule;\n\n\
                 #[module(imports = [HttpModule, PostsHttpModule])]\npub struct AppModule;\n"
            )
        );
    }

    #[test]
    fn nothing_lands_above_a_file_s_inner_doc() {
        let source =
            "//! Posts.\n\n#[module(providers = [PostsService])]\npub struct PostsModule;\n";
        let imported = edited(
            ensure_module_imports(&[("nest_rs::events::EventsModule", "EventsModule")]),
            source,
        )
        .expect("inserts");
        assert!(
            imported.starts_with("//! Posts.\nuse nest_rs::events::EventsModule;\n"),
            "{imported}"
        );

        let target = "pub const TARGET: &str = \"features::posts\";\n";
        assert_eq!(
            above_every_item("//! Posts.\n\nmod service;\n", target).expect("parses"),
            format!("//! Posts.\n\n{target}\nmod service;\n")
        );
        assert_eq!(
            above_every_item("mod service;\n", target).expect("parses"),
            format!("{target}\nmod service;\n")
        );
    }

    #[test]
    fn a_source_that_does_not_parse_is_refused_at_its_line() {
        for transform in [
            ensure_decl("mod entity;"),
            ensure_module_imports(&[("nest_rs::events::EventsModule", "EventsModule")]),
        ] {
            let refused = transform("mod service;\n\nfn half(\n").expect_err("does not parse");
            assert_eq!(refused.span().start().line, 3, "{refused}");
        }
    }
}
