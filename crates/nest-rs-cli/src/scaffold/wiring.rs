//! Idempotent source edits — the "auto-wiring" half of the scaffolder.
//!
//! Each function returns a [`Transform`]: given a file's current text it
//! returns `Some(new_text)` when it changed something, or `None` when the
//! wiring is already present (re-running a generator is a no-op). All
//! transforms are anchored on the shapes our own templates emit, never on a
//! full Rust parse.

/// A pure, idempotent rewrite of a file's contents.
pub(crate) type Transform = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Ensure a single `mod`/`pub mod`/`use` declaration line is present.
pub(crate) fn ensure_decl(line: &str) -> Transform {
    ensure_lines(vec![line.to_string()])
}

/// Ensure several declaration lines are present in one pass — one `edit` per
/// file, since two would clobber each other. Each line is inserted after the last
/// existing line sharing its leading keyword.
pub(crate) fn ensure_lines(new_lines: Vec<String>) -> Transform {
    let new_lines: Vec<String> = new_lines
        .into_iter()
        .map(|l| l.trim_end().to_string())
        .collect();
    Box::new(move |content: &str| {
        let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
        let mut changed = false;
        for line in &new_lines {
            if lines.iter().any(|l| l.trim() == line) {
                continue;
            }
            let group = leading_keyword(line);
            let insert_at = lines
                .iter()
                .rposition(|l| leading_keyword(l) == group)
                .map(|i| i + 1)
                .unwrap_or(lines.len());
            lines.insert(insert_at, line.clone());
            changed = true;
        }
        changed.then(|| rejoin(&lines, content))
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
        let changed = imports.iter().fold(false, |changed, (use_line, ident)| {
            insert_module_import(&mut lines, use_line, ident) || changed
        });

        changed.then(|| rejoin(&lines, content))
    })
}

/// One import into `lines`, in place. `true` when it wrote something.
fn insert_module_import(lines: &mut Vec<String>, use_line: &str, ident: &str) -> bool {
    let mut changed = false;

    // 1. The `use` import at the top of the file, with the imports of its crate.
    if !lines.iter().any(|l| l.trim() == use_line) {
        let same_crate = format!("{}::", use_line.split("::").next().unwrap_or(use_line));
        let insert_at = lines
            .iter()
            .rposition(|l| l.trim_start().starts_with(&same_crate))
            .or_else(|| {
                lines
                    .iter()
                    .rposition(|l| l.trim_start().starts_with("use "))
            })
            .map(|i| i + 1)
            .unwrap_or(0);
        lines.insert(insert_at, use_line.to_owned());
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

    changed
}

/// The first and last line of an entity's **struct-level** attribute: its own
/// `#[expose(` starts a line at column 0, while every field-level one is indented.
fn expose_span(content: &str) -> Option<(usize, usize)> {
    let at = content.lines().position(|l| l.starts_with("#[expose("))?;
    let end = content
        .lines()
        .skip(at)
        .position(|l| l.trim_end().ends_with(")]"))?;
    Some((at, at + end))
}

/// Whether `content` holds the attribute [`ensure_expose_graphql`] flags, which a
/// transform leaving a file unchanged would not tell from its being flagged already.
pub(crate) fn declares_expose(content: &str) -> bool {
    expose_span(content).is_some()
}

/// Turn on `#[expose(graphql)]` for an entity that does not carry it, so a
/// resolver can name it as its output type, and name `service` beside it, the path
/// its dataloaders are emitted on, where the attribute names none.
pub(crate) fn ensure_expose_graphql(service: String) -> Transform {
    Box::new(move |content: &str| {
        let (at, end) = expose_span(content)?;
        let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
        let named = |key: &str| {
            lines[at..=end]
                .iter()
                .flat_map(|line| line.split(['(', ',']))
                .any(|argument| key_of(argument) == key)
        };
        if named("graphql") {
            return None;
        }
        let mut added = vec!["graphql".to_string()];
        if !named("service") {
            added.insert(0, format!("service = {service}"));
        }
        if lines[at].trim_end() == "#[expose(" {
            // rustfmt leaves this attribute as written and refuses a trailing
            // space, so each argument takes a line of its own.
            let indent: String = lines[at + 1]
                .chars()
                .take_while(|c| c.is_whitespace())
                .collect();
            let opened: Vec<String> = added.iter().map(|a| format!("{indent}{a},")).collect();
            lines.splice(at + 1..at + 1, opened);
        } else if at == end && added.len() == 2 {
            // `service`'s path is the one argument that may hold a comma, and this
            // attribute names none.
            let written = lines[at].trim_end();
            let written = written.strip_prefix("#[expose(")?.strip_suffix(")]")?;
            let mut arguments: Vec<String> = written
                .split(',')
                .map(|argument| argument.trim().to_string())
                .filter(|argument| !argument.is_empty())
                .collect();
            let after_name = usize::from(
                arguments
                    .first()
                    .is_some_and(|first| key_of(first) == "name"),
            );
            arguments.splice(after_name..after_name, added);
            let opened: Vec<String> = std::iter::once("#[expose(".to_string())
                .chain(arguments.iter().map(|argument| format!("    {argument},")))
                .chain(std::iter::once(")]".to_string()))
                .collect();
            lines.splice(at..=at, opened);
        } else {
            lines[at] =
                lines[at].replacen("#[expose(", &format!("#[expose({}, ", added.join(", ")), 1);
        }
        Some(rejoin(&lines, content))
    })
}

/// The key an argument opens with: its leading identifier.
fn key_of(argument: &str) -> &str {
    let argument = argument.trim_start();
    let end = argument
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(argument.len());
    &argument[..end]
}

/// Two grouping buckets: module declarations (`mod`/`pub mod`) sit together,
/// imports (`use`/`pub use`) sit together — so a new `pub mod` lands with the
/// `mod`s (before the `use`s), not appended at the end of the file.
fn leading_keyword(line: &str) -> &'static str {
    let t = line.trim_start();
    if t.starts_with("pub mod ") || t.starts_with("mod ") {
        "mod"
    } else if t.starts_with("pub use ") || t.starts_with("use ") {
        "use"
    } else {
        ""
    }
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
        let out = t(src).expect("inserts");
        assert!(out.contains("pub mod http;"));
        // grouped after `mod` decls, before the blank line / pub use
        let idx_mod = out.find("pub mod http;").unwrap();
        let idx_use = out.find("pub use module::Foo;").unwrap();
        assert!(idx_mod < idx_use);
        assert!(ensure_decl("pub mod http;")(&out).is_none());
    }

    #[test]
    fn ensure_module_import_into_multiline_block() {
        let src = "use nest_rs_core::module;\nuse nest_rs_http::HttpModule;\n\n#[module(\n    imports = [\n        HttpModule,\n    ],\n)]\npub struct AppModule;\n";
        let one =
            || ensure_module_imports(&[("features::posts::PostsHttpModule", "PostsHttpModule")]);
        let out = one()(src).expect("inserts");
        assert!(out.contains("use features::posts::PostsHttpModule;"));
        assert!(out.contains("        PostsHttpModule,"));
        // entry sits inside the imports array, before the closing bracket
        let entry = out.find("PostsHttpModule,").unwrap();
        let close = out.find("    ],").unwrap();
        assert!(entry < close);
        assert!(one()(&out).is_none());
    }

    #[test]
    fn ensure_module_import_single_line_block() {
        let src = "use nest_rs_http::HttpModule;\n\n#[module(imports = [HttpModule])]\npub struct AppModule;\n";
        let t = ensure_module_imports(&[("crate::posts::PostsHttpModule", "PostsHttpModule")]);
        let out = t(src).expect("inserts");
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
            let out = t()(src).expect("inserts");
            assert!(
                out.contains("use nest_rs::core::module;\nuse nest_rs::events::EventsModule;\n"),
                "beside the imports of its crate: {out}",
            );
            assert!(out.contains(opened), "{out}");
            assert!(t()(&out).is_none(), "idempotent: {out}");
        }
    }

    /// The path `g graphql posts` names beside the flag.
    fn over_posts() -> Transform {
        ensure_expose_graphql("crate::posts::PostsService".to_string())
    }

    #[test]
    fn ensure_expose_graphql_flags_the_entity_not_its_fields() {
        let src = "use nest_rs::seaorm::expose;\n\n#[expose(name = \"Post\", service = super::service::PostsService)]\n#[sea_orm::model]\npub struct Model {\n    #[expose(input(create, update))]\n    pub name: String,\n}\n";
        let out = over_posts()(src).expect("flags the entity");
        assert!(
            out.contains(
                "#[expose(graphql, name = \"Post\", service = super::service::PostsService)]"
            ),
            "the struct-level attribute gains the flag alone: {out}"
        );
        assert!(
            out.contains("    #[expose(input(create, update))]"),
            "a field attribute is left alone: {out}"
        );
        assert!(over_posts()(&out).is_none(), "idempotent");
    }

    #[test]
    fn ensure_expose_graphql_opens_the_generated_entity_one_argument_per_line() {
        let out = over_posts()(crate::templates::entity::ENTITY).expect("flags the entity");
        assert!(
            out.contains(
                "#[expose(\n    name = \"{{entity}}\",\n    service = crate::posts::PostsService,\n    graphql,\n    soft_delete,\n    timestamps,\n)]\n"
            ),
            "the flag and the service it reads follow the name: {out}"
        );
        assert!(
            out.lines().all(|line| line == line.trim_end()),
            "no line ends in a space rustfmt refuses: {out}"
        );
        assert!(over_posts()(&out).is_none(), "idempotent");
    }

    #[test]
    fn ensure_expose_graphql_leaves_an_attribute_that_has_it() {
        for src in [
            "#[expose(\n    name = \"User\",\n    service = super::service::UsersService,\n    graphql,\n)]\npub struct Model;\n",
            "#[expose(\n    name = \"User\",\n    graphql\n)]\npub struct Model;\n",
            "#[expose(name = \"User\", graphql)]\npub struct Model;\n",
        ] {
            assert!(over_posts()(src).is_none(), "{src}");
        }
    }

    #[test]
    fn ensure_expose_graphql_reads_the_key_and_no_path_holding_the_word() {
        let src = "#[expose(\n    name = \"Post\",\n    service = super::graphql::PostsService,\n)]\npub struct Model;\n";
        assert_eq!(
            over_posts()(src).as_deref(),
            Some(
                "#[expose(\n    graphql,\n    name = \"Post\",\n    service = super::graphql::PostsService,\n)]\npub struct Model;\n"
            )
        );
    }

    #[test]
    fn ensure_module_imports_lands_every_pair_in_one_pass() {
        let src = "use nest_rs_core::module;\n\n#[module(\n    imports = [\n        HttpModule,\n    ],\n)]\npub struct AppModule;\n";
        let pairs = [
            ("features::authn::AuthnModule", "AuthnModule"),
            ("features::authz::AuthzModule", "AuthzModule"),
        ];
        let out = ensure_module_imports(&pairs)(src).expect("inserts");
        for (use_path, ident) in pairs {
            assert!(out.contains(&format!("use {use_path};")), "{out}");
            assert!(out.contains(&format!("        {ident},")), "{out}");
        }
        assert!(ensure_module_imports(&pairs)(&out).is_none(), "idempotent");
    }
}
