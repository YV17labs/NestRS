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

/// Every file of this folder but this one, as `(file name, text)` — **read
/// from the directory**, never listed nor picked by its extension, so nothing
/// a scaffold embeds escapes the guards below: `architecture.md` reaches every
/// scaffold's `AGENTS.md`. `include_str!` cannot glob, so the scan is a
/// test-only `read_dir`.
#[cfg(test)]
pub(crate) fn sources() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/templates");
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .expect("the templates directory")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.file_name().and_then(|n| n.to_str()) != Some("mod.rs"))
        .collect();
    files.sort();
    let found: Vec<(String, String)> = files
        .iter()
        .map(|path| {
            (
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_owned(),
                std::fs::read_to_string(path).expect("a template source"),
            )
        })
        .collect();
    // Finding nothing reads exactly like finding nothing wrong.
    assert!(
        found.len() >= 11,
        "the templates scan found {} files — it stopped matching, and a \
         template added since would now pass every guard unread",
        found.len(),
    );
    found
}

#[cfg(test)]
mod tests {
    use super::sources;

    /// A file the scaffold embeds is a template whatever its extension.
    #[test]
    fn the_templates_scan_reads_every_file_of_the_folder_but_this_one() {
        let files: Vec<String> = sources().into_iter().map(|(file, _)| file).collect();
        assert!(
            files.iter().any(|file| file == "architecture.md"),
            "{files:?}"
        );
        assert!(files.iter().any(|file| file == "shared.rs"), "{files:?}");
        assert!(files.iter().all(|file| file != "mod.rs"), "{files:?}");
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
                    .expect("the redirect table this CLI was built with parses")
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

    /// The words `text` hands to `` `nestrs docs <word>` ``, the placeholder
    /// `<page>` aside.
    fn pages_sent_to(text: &str) -> Vec<&str> {
        text.split("`nestrs docs ")
            .skip(1)
            .filter_map(|rest| rest.split_once('`').map(|(word, _)| word))
            .filter(|word| *word != "<page>")
            .collect()
    }

    /// A scaffolded file is read at the release the project builds, at its
    /// minor; the site serves one line per major at its latest minor, so a
    /// template names a page by the command, and by a slug it prints directly.
    #[test]
    fn a_template_names_a_page_by_nestrs_docs_never_by_a_url_of_the_site() {
        let site = env!("CARGO_PKG_HOMEPAGE").trim_end_matches('/');
        let host = site.split_once("://").map_or(site, |(_, host)| host);
        // Finding nothing reads exactly like finding nothing wrong.
        assert_eq!(
            pages_sent_to("`nestrs docs`, `nestrs docs <page>`, `nestrs docs cli`"),
            ["cli"]
        );

        let link = format!("{host}/");
        let scanned = sources();
        let linked: Vec<String> = scanned
            .iter()
            .flat_map(|(file, src)| {
                src.lines()
                    .enumerate()
                    .filter(|(_, line)| line.contains(&link))
                    .map(move |(at, _)| format!("{file}: {}", at + 1))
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

    /// The 1-based lines of `text` holding `repository`, whatever its case: a
    /// host, and GitHub's owner and repository, match without it.
    fn lines_naming(text: &str, repository: &str) -> Vec<usize> {
        let repository = repository.to_ascii_lowercase();
        text.lines()
            .enumerate()
            .filter(|(_, line)| line.to_ascii_lowercase().contains(&repository))
            .map(|(at, _)| at + 1)
            .collect()
    }

    /// `main` carries the next major: a template names a file of the framework's
    /// repository by `{{exemplar_url}}`, filled at the tag this release is
    /// published from.
    #[test]
    fn a_template_names_the_repository_by_the_renderer_never_by_its_url() {
        let home = crate::repository::HOME.trim_end_matches('/');
        let repository = home.split_once("://").map_or(home, |(_, rest)| rest);
        // Finding nothing reads exactly like finding nothing wrong.
        let control = format!(
            "see {{{{exemplar_url}}}}\n[x](https://{}/tree/main/demo)\n",
            repository.to_ascii_uppercase()
        );
        assert_eq!(lines_naming(&control, repository), [2]);

        let scanned = sources();
        let linked: Vec<String> = scanned
            .iter()
            .flat_map(|(file, src)| {
                lines_naming(src, repository)
                    .into_iter()
                    .map(move |at| format!("{file}: {at}"))
            })
            .collect();
        assert!(
            linked.is_empty(),
            "these template lines write the repository's URL rather than `{{{{exemplar_url}}}}`:\n{}",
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
