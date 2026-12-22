//! Embedded project templates — one module per generated artifact.
//!
//! Every module here is `const` source strings; `crud.rs` holds the one
//! computed set of placeholders, because it varies by transport.

pub(crate) mod adapter;
pub(crate) mod auth;
pub(crate) mod crud;
pub(crate) mod entity;
pub(crate) mod feature;
pub(crate) mod hello;
pub(crate) mod migration;
pub(crate) mod resource;
pub(crate) mod shared;
pub(crate) mod workspace;

/// What the build reads from this folder, as `(file name, text)`: every guard
/// below judges a scaffold's sources through it.
#[cfg(test)]
pub(crate) fn sources() -> Vec<(String, String)> {
    // `file!()` is the index the build compiled: a folder moved, or a `#[path]`
    // on `mod templates`, would leave the one read below judged in its place.
    assert!(
        std::path::Path::new(file!()).ends_with("src/templates/mod.rs"),
        "the template guards read src/templates, and their index is compiled from {}",
        file!(),
    );
    let found = sources_in(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/templates"));
    // Finding nothing reads exactly like finding nothing wrong.
    assert!(
        found.len() >= 11,
        "the templates scan found {} files — it stopped matching, and a \
         template added since would now pass every guard unread",
        found.len(),
    );
    found
}

/// The files the build reads from `dir`, sorted by name: the module each
/// out-of-line `mod` of its `mod.rs` declares, and each file one of them names
/// in an `include_str!`. Read off the declarations, never the directory: a
/// file no `mod` declares and nothing embeds is no part of the crate (an
/// editor's swap file, a merge's backup), and `architecture.md` reaches every
/// scaffold's `AGENTS.md`. What it would not read is refused: a `path`
/// attribute, or a module declared anywhere but the index's top level, names a
/// file the build reads; any other item of the index but a `fn` or an inline
/// `mod` under `#[cfg(test)]` is text the build holds, where a template is a
/// module's.
#[cfg(test)]
fn sources_in(dir: &std::path::Path) -> Vec<(String, String)> {
    let read = |name: &str| {
        let path = dir.join(name);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("a template source, {}: {error}", path.display()))
    };
    let index_text = read("mod.rs");
    let index = syn::parse_file(&index_text).expect("the templates index parses");
    let index_tokens: proc_macro2::TokenStream =
        index_text.parse().expect("the templates index lexes");
    for tree in index_tokens {
        if let proc_macro2::TokenTree::Group(group) = tree {
            refuse_modules_in("mod.rs", group.stream());
        }
    }
    let mut found = std::collections::BTreeMap::new();
    for item in index.items {
        let line = syn::spanned::Spanned::span(&item).start().line;
        let module = match item {
            syn::Item::Mod(module) => module,
            syn::Item::Fn(function) if gates_on_test_alone(&function.attrs) => continue,
            _ => refuse_item_at(line),
        };
        assert!(
            !names_a_path(&module.attrs),
            "a template source, mod.rs, declares `mod {name}` under a `path` attribute: \
             this scan reads `{name}.rs`, the build the file the attribute names",
            name = module.ident,
        );
        if module.content.is_some() {
            if gates_on_test_alone(&module.attrs) {
                continue;
            }
            refuse_item_at(line);
        }
        let name = format!("{}.rs", module.ident);
        let text = read(&name);
        let tokens: proc_macro2::TokenStream = text
            .parse()
            .unwrap_or_else(|error| panic!("a template source, {name}, does not lex: {error}"));
        refuse_modules_in(&name, tokens.clone());
        let mut embedded = Vec::new();
        embedded_in(&name, tokens, &mut embedded);
        for file in embedded {
            let text = read(&file);
            found.insert(file, text);
        }
        found.insert(name, text);
    }
    found.into_iter().collect()
}

/// The files `tokens`, of the module `module`, names in an `include_str!`, at
/// any depth: `AGENTS_BODY` embeds its file inside a `concat!`, whose arguments
/// syn leaves unparsed.
#[cfg(test)]
fn embedded_in(module: &str, tokens: proc_macro2::TokenStream, found: &mut Vec<String>) {
    use proc_macro2::TokenTree;

    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for window in trees.windows(3) {
        if let [
            TokenTree::Ident(name),
            TokenTree::Punct(bang),
            TokenTree::Group(arguments),
        ] = window
            && name == "include_str"
            && bang.as_char() == '!'
        {
            let file: syn::LitStr = syn::parse2(arguments.stream()).unwrap_or_else(|error| {
                panic!("a template source, {module}, names an `include_str!` file in no string literal: {error}")
            });
            found.push(file.value());
        }
    }
    for tree in trees {
        if let TokenTree::Group(group) = tree {
            embedded_in(module, group.stream(), found);
        }
    }
}

/// Refuses a `mod <name>;` anywhere in `tokens`, of the file `file`: its file is
/// one the build reads and this scan would not.
#[cfg(test)]
fn refuse_modules_in(file: &str, tokens: proc_macro2::TokenStream) {
    use proc_macro2::TokenTree;

    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for window in trees.windows(3) {
        if let [
            TokenTree::Ident(keyword),
            TokenTree::Ident(name),
            TokenTree::Punct(end),
        ] = window
            && keyword == "mod"
            && end.as_char() == ';'
        {
            panic!(
                "a template source, {file}, declares `mod {name};` where this scan follows \
                 none: a template module is one file, declared at the top of mod.rs"
            );
        }
    }
    for tree in trees {
        if let TokenTree::Group(group) = tree {
            refuse_modules_in(file, group.stream());
        }
    }
}

/// Whether `attributes` name a module's file: a `path`, outright or behind a
/// `cfg_attr`.
#[cfg(test)]
fn names_a_path(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("path")
            || matches!(
                &attribute.meta,
                syn::Meta::List(list)
                    if list.path.is_ident("cfg_attr") && sets_a_path(list.tokens.clone())
            )
    })
}

/// Whether `tokens` hold `path =`, at any depth: a `cfg_attr` nests.
#[cfg(test)]
fn sets_a_path(tokens: proc_macro2::TokenStream) -> bool {
    use proc_macro2::TokenTree;

    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    trees.windows(2).any(|window| {
        matches!(
            window,
            [TokenTree::Ident(key), TokenTree::Punct(equals)]
                if key == "path" && equals.as_char() == '='
        )
    }) || trees
        .into_iter()
        .any(|tree| matches!(tree, TokenTree::Group(group) if sets_a_path(group.stream())))
}

/// Whether `attributes` hold `#[cfg(test)]`, written so: under any other
/// predicate the item may build into the binary.
#[cfg(test)]
fn gates_on_test_alone(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .parse_args::<syn::Ident>()
                .is_ok_and(|predicate| predicate == "test")
    })
}

/// Refuses the item at `line` of the index: text it held would be a template
/// `sources_in` returns to no guard.
#[cfg(test)]
fn refuse_item_at(line: usize) -> ! {
    panic!(
        "a template source, mod.rs, holds at line {line} an item no guard reads: the index \
         declares `mod <name>;` and keeps `#[cfg(test)]` functions and modules, and a template \
         is a module's"
    );
}

#[cfg(test)]
mod tests {
    use super::sources;

    /// A file a module embeds is a template whatever its extension.
    #[test]
    fn the_templates_scan_reads_each_module_and_each_file_one_embeds() {
        let files: Vec<String> = sources().into_iter().map(|(file, _)| file).collect();
        assert!(
            files.iter().any(|file| file == "architecture.md"),
            "{files:?}"
        );
        assert!(files.iter().any(|file| file == "shared.rs"), "{files:?}");
        assert!(files.iter().all(|file| file != "mod.rs"), "{files:?}");
    }

    /// What the build does not read is no template: an editor's swap file,
    /// Finder's index, a merge's backup, a module no `mod` declares, a file
    /// nothing embeds.
    #[test]
    fn the_templates_scan_opens_only_what_the_build_reads() {
        let dir = tempfile::tempdir().unwrap();
        let write =
            |name: &str, bytes: &[u8]| std::fs::write(dir.path().join(name), bytes).unwrap();
        write(
            "mod.rs",
            b"pub(crate) mod shared;\n\n#[cfg(test)]\nmod tests {}\n",
        );
        write(
            "shared.rs",
            b"pub(crate) static BODY: &str = concat!(\"\\n\", include_str!(\"rules.md\"));\n",
        );
        write("rules.md", b"# Rules\n");
        write(
            ".shared.rs.swp",
            &[0x62, 0x30, 0x56, 0x49, 0x4d, 0x00, 0xff, 0xfe],
        );
        write(
            ".DS_Store",
            &[0x00, 0x00, 0x00, 0x01, 0x42, 0x75, 0x64, 0x31, 0xff],
        );
        write(
            "shared.rs.orig",
            b"pub(crate) const STALE: &str = \"stale\";\n",
        );
        write("stale.rs", b"pub(crate) const STALE: &str = \"stale\";\n");
        write("notes.md", b"stale\n");

        let found = super::sources_in(dir.path());
        let files: Vec<&str> = found.iter().map(|(file, _)| file.as_str()).collect();
        assert_eq!(files, ["rules.md", "shared.rs"]);
        assert_eq!(
            found.first().map(|(_, text)| text.as_str()),
            Some("# Rules\n")
        );
    }

    /// A scratch templates folder holding `files`, each `(path below it, text)`.
    fn scratch(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    /// The message `sources_in` refuses `index` with, the index of a folder
    /// whose one module, `shared.rs`, it reads.
    fn refusal_of(index: &str) -> String {
        let dir = scratch(&[
            ("mod.rs", index),
            ("shared.rs", "pub(crate) const BODY: &str = \"body\";\n"),
        ]);
        let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::sources_in(dir.path())
        }))
        .expect_err(index);
        *payload
            .downcast::<String>()
            .expect("every refusal of the scan is a formatted message")
    }

    /// `cfg(not(test))` builds into every release and `cfg(any(test, ..))` under
    /// its other arm; `cfg(all(test))` and `cfg_attr(test, ..)` read close enough
    /// to `cfg(test)` to be taken for it.
    #[test]
    fn the_templates_scan_exempts_an_item_under_cfg_test_written_so_alone() {
        const ITEMS: [&str; 2] = [
            "pub(crate) fn workflow() -> &'static str {\n    \"uses: \
             Acme/Widgets/.github/actions/setup@main\"\n}\n",
            "pub(crate) mod ci {\n    pub(crate) const WORKFLOW: &str = \"uses: \
             Acme/Widgets/.github/actions/setup@main\";\n}\n",
        ];
        const PREDICATES: [&str; 4] = [
            "#[cfg(not(test))]",
            "#[cfg(all(test))]",
            "#[cfg_attr(test, allow(dead_code))]",
            "#[cfg(any(test, feature = \"ci\"))]",
        ];
        for item in ITEMS {
            for predicate in PREDICATES {
                let index = format!("pub(crate) mod shared;\n{predicate}\n{item}");
                let refusal = refusal_of(&index);
                assert!(
                    refusal.contains(
                        "a template source, mod.rs, holds at line 2 an item no guard reads"
                    ),
                    "{index}\n{refusal}"
                );
            }
        }
    }

    /// Every other item is text, or code writing text, the build holds and no
    /// guard reads; `use` brings text from outside the folder, a macro writes
    /// it. Named by its first line, doc comment included.
    #[test]
    fn the_templates_scan_refuses_every_other_item_of_the_index_by_its_first_line() {
        const ITEMS: [&str; 12] = [
            "pub(crate) const WORKFLOW: &str = \"uses: Acme/Widgets/.github/actions/setup@main\";",
            "pub(crate) static WORKFLOW: &str = \"uses: Acme/Widgets/.github/actions/setup@main\";",
            "pub(crate) use crate::commands::new::readme::BODY;",
            "macro_rules! ci {\n    () => {\n        \"uses: Acme/Widgets/.github/actions/setup@main\"\n    \
             };\n}",
            "include!(\"ci.rs\");",
            "pub(crate) struct Workflow(&'static str);",
            "pub(crate) enum Workflow {\n    Ci,\n}",
            "pub(crate) type Workflow = &'static str;",
            "pub(crate) trait Workflow {\n    const TEXT: &'static str = \"uses: \
             Acme/Widgets/.github/actions/setup@main\";\n}",
            "impl Workflow {\n    const TEXT: &str = \"uses: Acme/Widgets/.github/actions/setup@main\";\n}",
            "pub(crate) fn workflow() -> &'static str {\n    \"uses: \
             Acme/Widgets/.github/actions/setup@main\"\n}",
            "#[cfg(feature = \"ci\")]\npub(crate) mod ci {\n    pub(crate) const WORKFLOW: &str = \
             \"uses: Acme/Widgets/.github/actions/setup@main\";\n}",
        ];
        for item in ITEMS {
            let index = format!("pub(crate) mod shared;\n/// The CI workflow.\n{item}\n");
            let refusal = refusal_of(&index);
            assert!(
                refusal
                    .contains("a template source, mod.rs, holds at line 2 an item no guard reads"),
                "{index}\n{refusal}"
            );
        }
    }

    /// rustc compiles the file a `#[path]` names and leaves `<name>.rs` unread,
    /// so the scan would judge the stale one.
    #[test]
    #[should_panic(
        expected = "a template source, mod.rs, declares `mod workspace` under a `path` attribute"
    )]
    fn the_templates_scan_refuses_a_module_declared_at_another_path() {
        let dir = scratch(&[
            (
                "mod.rs",
                "#[path = \"workspace_v2.rs\"]\npub(crate) mod workspace;\n",
            ),
            (
                "workspace.rs",
                "pub(crate) const STALE: &str = \"stale\";\n",
            ),
            (
                "workspace_v2.rs",
                "pub(crate) const README: &str = \"read\";\n",
            ),
        ]);
        super::sources_in(dir.path());
    }

    /// A `cfg_attr` sets the same `path`, at any depth.
    #[test]
    #[should_panic(
        expected = "a template source, mod.rs, declares `mod workspace` under a `path` attribute"
    )]
    fn the_templates_scan_refuses_a_path_behind_a_cfg_attr() {
        let dir = scratch(&[
            (
                "mod.rs",
                "#[cfg_attr(not(test), cfg_attr(unix, path = \"workspace_v2.rs\"))]\npub(crate) \
                 mod workspace;\n",
            ),
            (
                "workspace.rs",
                "pub(crate) const STALE: &str = \"stale\";\n",
            ),
            (
                "workspace_v2.rs",
                "pub(crate) const README: &str = \"read\";\n",
            ),
        ]);
        super::sources_in(dir.path());
    }

    /// An inline module under a `path` still names the folder its own modules
    /// are read from.
    #[test]
    #[should_panic(
        expected = "a template source, mod.rs, declares `mod inline` under a `path` attribute"
    )]
    fn the_templates_scan_refuses_a_path_on_an_inline_module() {
        let dir = scratch(&[(
            "mod.rs",
            "#[path = \"v2\"]\npub(crate) mod inline {\n    pub(crate) const A: &str = \"a\";\n}\n",
        )]);
        super::sources_in(dir.path());
    }

    /// The `path` is refused before any file is opened: a missing `<name>.rs`
    /// would otherwise hide which file the build reads.
    #[test]
    #[should_panic(
        expected = "a template source, mod.rs, declares `mod workspace` under a `path` attribute"
    )]
    fn the_templates_scan_refuses_a_path_before_opening_the_module() {
        let dir = scratch(&[
            (
                "mod.rs",
                "#[path = \"workspace_v2.rs\"]\npub(crate) mod workspace;\n",
            ),
            (
                "workspace_v2.rs",
                "pub(crate) const README: &str = \"read\";\n",
            ),
        ]);
        super::sources_in(dir.path());
    }

    /// A module declared inside an inline one lives in a folder the scan never
    /// opens.
    #[test]
    #[should_panic(expected = "a template source, mod.rs, declares `mod extra;`")]
    fn the_templates_scan_refuses_a_module_declared_below_the_index_s_top_level() {
        let dir = scratch(&[
            (
                "mod.rs",
                "pub(crate) mod shared;\nmod more {\n    mod deeper {\n        pub(crate) mod \
                 extra;\n    }\n}\n",
            ),
            ("shared.rs", "pub(crate) const BODY: &str = \"body\";\n"),
            (
                "more/deeper/extra.rs",
                "pub(crate) const UNREAD: &str = \"unread\";\n",
            ),
        ]);
        super::sources_in(dir.path());
    }

    /// A template module's own submodule is a file the scan never opens.
    #[test]
    #[should_panic(expected = "a template source, shared.rs, declares `mod extra;`")]
    fn the_templates_scan_refuses_a_module_a_template_module_declares() {
        let dir = scratch(&[
            ("mod.rs", "pub(crate) mod shared;\n"),
            ("shared.rs", "pub(crate) mod extra;\n"),
            (
                "shared/extra.rs",
                "pub(crate) const UNREAD: &str = \"unread\";\n",
            ),
        ]);
        super::sources_in(dir.path());
    }

    /// An inline module's text, and the file it embeds, are in the build and in
    /// no file the scan returns.
    #[test]
    #[should_panic(expected = "a template source, mod.rs, holds at line 3 an item no guard reads")]
    fn the_templates_scan_refuses_an_inline_module_of_the_index() {
        let dir = scratch(&[
            (
                "mod.rs",
                "pub(crate) mod shared;\n\npub(crate) mod ci {\n    pub(crate) const WORKFLOW: \
                 &str = include_str!(\"ci.yml\");\n}\n",
            ),
            ("shared.rs", "pub(crate) const BODY: &str = \"body\";\n"),
            ("ci.yml", "uses: Acme/Widgets/.github/actions/setup@main\n"),
        ]);
        super::sources_in(dir.path());
    }

    /// Refusing everything reads like refusing rightly: the guards live in the index.
    #[test]
    fn the_templates_scan_passes_the_index_s_own_test_items() {
        let dir = scratch(&[
            (
                "mod.rs",
                "pub(crate) mod shared;\n\n/// What the build reads.\n#[cfg(test)]\npub(crate) fn \
                 sources() {}\n\n#[cfg(test)]\nmod tests {\n    const CONTROL: &str = \"uses: \
                 Acme/Widgets/.github/actions/setup@main\";\n}\n",
            ),
            ("shared.rs", "pub(crate) const BODY: &str = \"body\";\n"),
        ]);
        let found = super::sources_in(dir.path());
        let files: Vec<&str> = found.iter().map(|(file, _)| file.as_str()).collect();
        assert_eq!(files, ["shared.rs"]);
    }

    /// A declared module the scan cannot read fails the guard rather than
    /// leaving it to judge less.
    #[test]
    #[should_panic(expected = "shared.rs: No such file or directory")]
    fn the_templates_scan_refuses_a_declared_module_that_is_missing() {
        let dir = scratch(&[("mod.rs", "pub(crate) mod shared;\n")]);
        super::sources_in(dir.path());
    }

    #[test]
    #[should_panic(expected = "shared.rs: stream did not contain valid UTF-8")]
    fn the_templates_scan_refuses_a_declared_module_that_is_not_utf_8() {
        let dir = scratch(&[("mod.rs", "pub(crate) mod shared;\n")]);
        std::fs::write(dir.path().join("shared.rs"), [0x2f, 0x2f, 0xff, 0xfe]).unwrap();
        super::sources_in(dir.path());
    }

    #[test]
    #[should_panic(expected = "rules.md: No such file or directory")]
    fn the_templates_scan_refuses_an_embedded_file_that_is_missing() {
        let dir = scratch(&[
            ("mod.rs", "pub(crate) mod shared;\n"),
            (
                "shared.rs",
                "pub(crate) static BODY: &str = include_str!(\"rules.md\");\n",
            ),
        ]);
        super::sources_in(dir.path());
    }

    #[test]
    #[should_panic(expected = "rules.md: stream did not contain valid UTF-8")]
    fn the_templates_scan_refuses_an_embedded_file_that_is_not_utf_8() {
        let dir = scratch(&[
            ("mod.rs", "pub(crate) mod shared;\n"),
            (
                "shared.rs",
                "pub(crate) static BODY: &str = include_str!(\"rules.md\");\n",
            ),
        ]);
        std::fs::write(dir.path().join("rules.md"), [0x23, 0x20, 0xff, 0xfe]).unwrap();
        super::sources_in(dir.path());
    }

    #[test]
    #[should_panic(expected = "a template source, shared.rs, does not lex")]
    fn the_templates_scan_refuses_a_module_that_does_not_lex() {
        let dir = scratch(&[
            ("mod.rs", "pub(crate) mod shared;\n"),
            (
                "shared.rs",
                "pub(crate) const BODY: &str = \"unterminated;\n",
            ),
        ]);
        super::sources_in(dir.path());
    }

    /// A computed `include_str!` argument still embeds its file, which the scan
    /// would otherwise drop from every guard.
    #[test]
    #[should_panic(
        expected = "a template source, shared.rs, names an `include_str!` file in no string literal"
    )]
    fn the_templates_scan_refuses_an_embedded_file_named_by_no_string_literal() {
        let dir = scratch(&[
            ("mod.rs", "pub(crate) mod shared;\n"),
            (
                "shared.rs",
                "pub(crate) static BODY: &str = include_str!(concat!(\"rules\", \".md\"));\n",
            ),
            ("rules.md", "# Rules\n"),
        ]);
        super::sources_in(dir.path());
    }

    /// Text is no declaration: refusing everything reads like refusing rightly.
    #[test]
    fn the_templates_scan_reads_a_module_whose_text_alone_names_a_path_or_a_module() {
        let dir = scratch(&[
            (
                "mod.rs",
                "#[cfg_attr(test, allow(dead_code))]\n/// Declared at the path = \
                 \"shared.rs\".\npub(crate) mod shared;\n",
            ),
            (
                "shared.rs",
                concat!(
                    r#"pub(crate) const MOD: &str = "mod module;\nmod more { mod extra; }\n";"#,
                    "\n"
                ),
            ),
        ]);
        let found = super::sources_in(dir.path());
        let files: Vec<&str> = found.iter().map(|(file, _)| file.as_str()).collect();
        assert_eq!(files, ["shared.rs"]);
    }

    /// A template that spells `NESTRS_` writes a variable an `--env-prefix`
    /// project never reads; the placeholder is the only legal form.
    #[test]
    fn templates_use_the_env_prefix_placeholder_not_a_literal() {
        let scanned = sources();
        let literals: Vec<&str> = scanned
            .iter()
            .flat_map(|(_, src)| src.lines())
            // Comments in the CLI's own source describe the scheme; only the emitted
            // template strings are the contract.
            .filter(|line| !line.trim_start().starts_with("//"))
            .filter(|line| line.contains("NESTRS_"))
            .map(str::trim)
            .collect();
        assert!(
            literals.is_empty(),
            "templates must write {{{{env_prefix}}}}_, not a literal: {literals:#?}",
        );
    }

    /// The declared profile picks the console's format: a development file
    /// restating `text` would read as the reason the console writes it.
    #[test]
    fn the_development_file_leaves_the_console_format_to_the_profile() {
        let development = super::shared::ENV_DEVELOPMENT;
        assert!(!development.contains("_LOG_FORMAT="), "{development}");
    }

    /// The console's filter is the ecosystem's `RUST_LOG`, which no prefix
    /// renames: the retired `<PREFIX>_LOG` would filter nothing.
    #[test]
    fn the_development_file_sets_the_filter_through_rust_log() {
        let development = super::shared::ENV_DEVELOPMENT;
        assert!(development.contains("\nRUST_LOG="), "{development}");
        assert!(
            !development.contains("{{env_prefix}}_LOG="),
            "{development}"
        );
    }

    /// A scaffold builds on the toolchain this CLI is built on: its
    /// `rust-toolchain.toml` pins that release and its workspace's floor names it,
    /// so a project minutes old never resolves a framework its pin cannot compile.
    #[test]
    fn a_scaffold_pins_the_toolchain_the_cli_is_built_on() {
        let floor = env!("CARGO_PKG_RUST_VERSION");
        let toolchain = super::shared::RUST_TOOLCHAIN;
        assert!(
            toolchain.contains(&format!("\nchannel = \"{floor}\"\n")),
            "{toolchain}"
        );
        let manifest = super::workspace::ROOT_CARGO;
        assert!(
            manifest.contains(&format!("\nrust-version = \"{floor}\"\n")),
            "{manifest}"
        );
    }

    /// A suite's console holds what went wrong, whichever level development reads.
    #[test]
    fn the_test_file_keeps_a_suite_to_warnings() {
        assert!(
            super::shared::ENV_TEST.contains("\nRUST_LOG=warn\n"),
            "{}",
            super::shared::ENV_TEST
        );
    }

    /// `container.md`, *Every wait the framework owns is bounded*: a scaffolded
    /// binary's `main` is `#[nest_rs::main]`, never `#[tokio::main]`.
    #[test]
    fn every_scaffolded_entry_point_runs_on_nest_rs_main() {
        /// The app's `main`, the migration runner's and the seed's.
        const FLOOR: usize = 3;

        let scanned = sources();
        let mut entries = 0;
        let mut wrong = Vec::new();
        for (file, src) in &scanned {
            let lines: Vec<&str> = src.lines().map(str::trim).collect();
            for (at, line) in lines.iter().enumerate() {
                if line.starts_with("#[tokio::main]") {
                    wrong.push(format!("{file}:{} is `#[tokio::main]`", at + 1));
                }
                if line.starts_with("async fn main(") {
                    entries += 1;
                    let above = at.checked_sub(1).and_then(|above| lines.get(above));
                    if above != Some(&"#[nest_rs::main]") {
                        wrong.push(format!(
                            "{file}:{} is an `async fn main` without `#[nest_rs::main]` above it",
                            at + 1,
                        ));
                    }
                }
            }
        }
        assert!(
            entries >= FLOOR,
            "the scan found {entries} scaffolded `async fn main` — it stopped matching",
        );
        assert!(
            wrong.is_empty(),
            "a scaffolded entry point whose runtime's teardown nothing bounds:\n{}",
            wrong.join("\n"),
        );
    }

    /// `#[nest_rs::main]` publishes the `.env` cascade before the runtime
    /// exists, so a scaffolded `main` writes no line for it.
    #[test]
    fn no_scaffolded_main_publishes_the_cascade_itself() {
        let calls: Vec<String> = sources()
            .into_iter()
            .filter(|(_, src)| src.contains("Environment::init"))
            .map(|(file, _)| file)
            .collect();
        assert!(
            calls.is_empty(),
            "`Environment::init` is gone — the kernel publishes the cascade: {calls:?}",
        );
    }

    /// `AGENTS.md`: a log line carries at least one field.
    ///
    /// Matches the macro-call shape (`tracing::<level>!(target: …`), so prose
    /// mentioning `tracing::` never trips it; the next field must come before the
    /// message's opening quote.
    #[test]
    fn no_scaffolded_log_is_emitted_without_a_structured_field() {
        let scanned = sources();
        let bare: Vec<&str> = scanned
            .iter()
            .flat_map(|(_, src)| src.lines())
            .filter(|line| line.contains("tracing::") && line.contains("!(target: "))
            .filter(|line| {
                line.split_once("!(target: ")
                    .and_then(|(_, rest)| rest.split_once(','))
                    .is_some_and(|(_, after)| !after.split('"').next().unwrap_or("").contains('='))
            })
            .map(|line| line.trim())
            .collect();

        assert!(
            bare.is_empty(),
            "these scaffolded logs carry no structured field:\n{}",
            bare.join("\n"),
        );
    }

    /// The structs of `src` deriving `Debug`, and the fields among theirs named
    /// for a credential and not typed as a `Secret`.
    fn credentials_under_debug(src: &str) -> (usize, Vec<&str>) {
        const CREDENTIALS: [&str; 4] = ["token", "password", "secret", "credential"];

        let mut derives = 0;
        let mut exposed = Vec::new();
        let mut debug = false;
        let mut fields = false;
        for line in src.lines().map(str::trim) {
            if line.starts_with("#[derive(") {
                debug |= line.contains("Debug");
            } else if fields {
                if line == "}" {
                    fields = false;
                } else if let Some((name, ty)) = line.trim_start_matches("pub ").split_once(':')
                    && name.split('_').any(|word| CREDENTIALS.contains(&word))
                    && !ty.contains("Secret<")
                {
                    exposed.push(line);
                }
            } else if line.starts_with("pub struct ") || line.starts_with("struct ") {
                derives += usize::from(debug);
                fields = debug && line.ends_with('{');
                debug = false;
            } else if !line.starts_with("#[") {
                debug = false;
            }
        }
        (derives, exposed)
    }

    /// `AGENTS.md` hard "no": a `Debug` over a credential is one `?field` away
    /// from a log line, so a scaffolded struct deriving it holds a credential
    /// only as a `Secret`, whose `Debug` prints `<redacted>`.
    #[test]
    fn no_scaffolded_struct_derives_debug_over_a_credential() {
        let scanned = sources();
        let mut derives = 0;
        let mut exposed = Vec::new();
        for (file, src) in &scanned {
            let (found, lines) = credentials_under_debug(src);
            derives += found;
            exposed.extend(lines.into_iter().map(|line| format!("{file}: `{line}`")));
        }
        assert!(
            derives >= 2,
            "the scan found {derives} scaffolded structs deriving `Debug` — it stopped matching",
        );
        assert!(
            exposed.is_empty(),
            "a scaffolded `Debug` prints these credentials:\n{}",
            exposed.join("\n"),
        );
    }

    /// The scan refuses a credential by its type, not its name alone: a
    /// `Secret` passes, a `String` does not.
    #[test]
    fn the_credential_scan_passes_a_secret_and_refuses_a_plain_string() {
        let src = "#[derive(Clone, Debug)]\npub struct Account {\n    pub password_hash: \
                   Option<Secret<String>>,\n    pub api_secret: Secret<String>,\n    pub \
                   reset_token: String,\n}\n";
        assert_eq!(
            credentials_under_debug(src),
            (1, vec!["pub reset_token: String,"])
        );
    }

    /// `AGENTS.md`: a target is a constant its owner declares, never a literal at
    /// the call site — a feature's files log on `crate::<feature>::TARGET`.
    #[test]
    fn no_scaffolded_log_spells_its_target_as_a_literal() {
        let scanned = sources();
        let literal: Vec<&str> = scanned
            .iter()
            .flat_map(|(_, src)| src.lines())
            .filter(|line| line.contains("!(target: \""))
            .map(|line| line.trim())
            .collect();

        assert!(
            literal.is_empty(),
            "these scaffolded logs spell their target as a literal:\n{}",
            literal.join("\n"),
        );
    }

    /// The words of `text` that `nestrs docs <word>` prints a page for: a page's
    /// slug, or a route the site's redirects lead from.
    fn pages_named(text: &str) -> Vec<&str> {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '/'))
            .map(|word| word.trim_matches('/'))
            .filter(|word| !word.is_empty())
            .filter(|word| {
                crate::docs::page(crate::docs::slug_of(word))
                    .expect("the redirect tables this CLI was built with parse")
                    .is_some()
            })
            .collect()
    }

    /// A release cut renames pages and the redirect table is edited after it, so
    /// the paragraph sending an agent to `nestrs docs` names neither a page nor
    /// a moved route.
    #[test]
    fn the_agents_intro_names_no_page_nestrs_docs_prints() {
        // Finding nothing reads exactly like finding nothing wrong.
        assert_eq!(
            pages_named("`throttler`, /cli/, `upgrading`"),
            ["throttler", "cli", "upgrading"]
        );

        let docs = super::shared::AGENTS_INTRO
            .split("\n\n")
            .find(|paragraph| paragraph.contains("`nestrs docs <page>`"))
            .expect("the paragraph sending an agent to `nestrs docs`");
        let named = pages_named(docs);
        assert!(
            named.is_empty(),
            "names {named:?}, which `nestrs docs` prints:\n{docs}"
        );
    }

    /// A pinned base is read under the process's variables alone, and `#[module]`
    /// refuses a turbofish: a rule saying otherwise sends the reader to a `.env`
    /// line nothing reads, or to a module that does not compile.
    #[test]
    fn the_shipped_rules_say_what_overlays_a_pin_and_what_a_turbofish_meets() {
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let body = super::shared::AGENTS_BODY;
        let on_a_pin: Vec<String> = body
            .split("\n\n")
            .flat_map(|block| match block.trim_start().starts_with('|') {
                true => block.lines().map(words).collect(),
                false => vec![words(block)],
            })
            .filter(|passage| passage.contains("for_root") && passage.contains("overlay"))
            .collect();

        // Finding none reads exactly like finding nothing wrong.
        assert!(on_a_pin.len() >= 2, "{on_a_pin:#?}");
        for passage in &on_a_pin {
            assert!(passage.contains("never a `.env` file's"), "{passage}");
        }
        assert!(words(body).contains("holds by refusing the turbofish"));
        assert!(words(body).contains("the loader reads it for every namespace no `for_root` pins"));
    }

    /// The words `text` hands to `` `nestrs docs <word>` ``, the placeholder
    /// `<page>` aside.
    fn pages_sent_to(text: &str) -> Vec<&str> {
        text.split("`nestrs docs ")
            .skip(1)
            .filter_map(|rest| rest.split_once('`').map(|(word, _)| word))
            .filter(|word| *word != "<page>")
            .collect()
    }

    /// The 1-based lines of `text` linking the site.
    fn lines_linking_the_site(text: &str) -> Vec<usize> {
        text.lines()
            .enumerate()
            .filter(|(_, line)| !crate::docs::site_links(line).is_empty())
            .map(|(at, _)| at + 1)
            .collect()
    }

    /// A scaffolded file is read at the release the project builds, at its
    /// minor; the site serves one line per major at its latest minor, so a
    /// template names a page by the command, and by a slug it prints directly.
    #[test]
    fn a_template_names_a_page_by_nestrs_docs_never_by_a_url_of_the_site() {
        let (site, host) = crate::docs::site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        let (shouted_site, shouted) = (site.to_ascii_uppercase(), host.to_ascii_uppercase());
        // Finding nothing reads exactly like finding nothing wrong.
        assert_eq!(
            pages_sent_to("`nestrs docs`, `nestrs docs <page>`, `nestrs docs cli`"),
            ["cli"]
        );
        let control = format!(
            "its path on {host}, not on {host}.\n\
             See {site}.\n\
             or {host}#cli\n\
             [x]({site}/cli/)\n\
             the page's {host} URL\n\
             {site}\n\
             See {shouted_site}/cli/ for the reference.\n\
             on {shouted}/cli/\n\
             its path on {shouted}, not on {shouted}.\n\
             [the site](//{host}).\n\
             [hackathon]({site}post.example/), //{host}.example/cli/ and docs.{host}/cli/\n\
             [docs](//u@{host}:443/)\n\
             mail u@{host}, port {host}:443.\n\
             on {host}:443/cli/\n"
        );
        assert_eq!(
            lines_linking_the_site(&control),
            [2, 3, 4, 6, 7, 8, 10, 12, 14]
        );

        let scanned = sources();
        let linked: Vec<String> = scanned
            .iter()
            .flat_map(|(file, src)| {
                lines_linking_the_site(src)
                    .into_iter()
                    .map(move |at| format!("{file}: {at}"))
            })
            .collect();
        assert!(
            linked.is_empty(),
            "these template lines link the site rather than name `nestrs docs`:\n{}",
            linked.join("\n"),
        );

        let slugs: Vec<String> = crate::docs::pages()
            .into_iter()
            .map(|page| page.slug)
            .collect();
        let sent: Vec<&str> = scanned
            .iter()
            .flat_map(|(_, src)| pages_sent_to(src))
            .collect();
        assert!(
            sent.len() >= 2,
            "the templates send {sent:?} to `nestrs docs`: the scan stopped matching",
        );
        let unheld: Vec<&str> = sent
            .iter()
            .copied()
            .filter(|word| !slugs.iter().any(|slug| slug == word))
            .collect();
        assert!(
            unheld.is_empty(),
            "the templates send {unheld:?} to `nestrs docs`, a slug no page holds",
        );
    }

    /// The 1-based lines of `text` holding `repository`, whatever its case: GitHub
    /// matches an owner and a repository's name without it.
    fn lines_naming(text: &str, repository: &str) -> Vec<usize> {
        let repository = repository.to_ascii_lowercase();
        text.lines()
            .enumerate()
            .filter(|(_, line)| line.to_ascii_lowercase().contains(&repository))
            .map(|(at, _)| at + 1)
            .collect()
    }

    /// GitHub's `<owner>/<name>` of the repository whose home is `home`: every
    /// host serving its files, and every command cloning it, spells that much.
    fn owner_and_name(home: &str) -> String {
        let mut segments = home.trim_end_matches('/').rsplit('/');
        match (segments.next(), segments.next()) {
            (Some(name), Some(owner)) if !name.is_empty() && !owner.is_empty() => {
                format!("{owner}/{name}")
            }
            _ => panic!("the manifest's repository, {home}, names no `<owner>/<name>`"),
        }
    }

    /// `main` carries the next major: a template names a file of the framework's
    /// repository by `{{exemplar_url}}`, filled at the tag this release is
    /// published from.
    #[test]
    fn a_template_names_the_repository_by_the_renderer_never_by_its_owner_and_name() {
        assert_eq!(
            owner_and_name("https://example.org/Acme/Widgets/"),
            "Acme/Widgets"
        );
        let repository = owner_and_name(crate::repository::HOME);
        // Finding nothing reads exactly like finding nothing wrong.
        let shouted = owner_and_name(crate::repository::HOME).to_ascii_uppercase();
        let control = format!(
            "see {{{{exemplar_url}}}}\n\
             [x](https://github.com/{shouted}/tree/main/demo)\n\
             curl https://raw.githubusercontent.com/{shouted}/main/demo/compose/base.yml\n\
             curl https://api.github.com/repos/{shouted}/contents/demo\n\
             git clone git@github.com:{shouted}.git\n\
             uses: {shouted}/.github/actions/setup@main\n"
        );
        assert_eq!(lines_naming(&control, &repository), [2, 3, 4, 5, 6]);

        let scanned = sources();
        let linked: Vec<String> = scanned
            .iter()
            .flat_map(|(file, src)| {
                lines_naming(src, &repository)
                    .into_iter()
                    .map(move |at| format!("{file}: {at}"))
            })
            .collect();
        assert!(
            linked.is_empty(),
            "these template lines name the repository rather than fill `{{{{exemplar_url}}}}`:\n{}",
            linked.join("\n"),
        );
        assert!(
            scanned
                .iter()
                .any(|(_, src)| src.contains("{{exemplar_url}}")),
            "no template holds `{{{{exemplar_url}}}}`: the scan stopped matching",
        );
    }
}
