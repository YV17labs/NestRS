//! Name derivation for the scaffolder.
//!
//! One input name (any case) → every identifier a generator needs: the
//! kebab/snake/pascal forms, the singular entity name (`users` → `User`),
//! the CRUD form names, and the per-transport module names.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use syn::ext::IdentExt;

/// The transports a feature can expose. Drives adapter folder names,
/// module struct names, and the access-graph imports a generator wires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transport {
    Http,
    Graphql,
    Ws,
    Queue,
    Schedule,
    Mcp,
    Events,
}

impl Transport {
    /// Every transport, for a check over the whole adapter surface.
    pub(crate) const ALL: [Transport; 7] = [
        Self::Http,
        Self::Graphql,
        Self::Ws,
        Self::Queue,
        Self::Schedule,
        Self::Mcp,
        Self::Events,
    ];

    /// Adapter sub-folder under the feature root (`users/http/`).
    pub(crate) fn folder(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Graphql => "graphql",
            Self::Ws => "ws",
            Self::Queue => "queue",
            Self::Schedule => "schedule",
            Self::Mcp => "mcp",
            Self::Events => "events",
        }
    }

    /// The transport whose adapters stand in `folder`.
    pub(crate) fn of_folder(folder: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.folder() == folder)
    }

    /// PascalCase infix used in the module name (`Users<Http>Module`).
    pub(crate) fn module_infix(self) -> &'static str {
        match self {
            Self::Http => "Http",
            Self::Graphql => "Graphql",
            Self::Ws => "Ws",
            Self::Queue => "Queue",
            Self::Schedule => "Schedule",
            Self::Mcp => "Mcp",
            Self::Events => "Events",
        }
    }

    /// File holding the handler for this transport (`controller.rs`, …).
    pub(crate) fn handler_file(self) -> &'static str {
        match self {
            Self::Http => "controller.rs",
            Self::Graphql => "resolver.rs",
            Self::Ws => "gateway.rs",
            Self::Queue => "processor.rs",
            Self::Schedule => "tasks.rs",
            Self::Mcp => "tool.rs",
            Self::Events => "listener.rs",
        }
    }

    /// Module name of the handler file (`controller`, `resolver`, …).
    pub(crate) fn handler_mod(self) -> &'static str {
        self.handler_file().trim_end_matches(".rs")
    }

    /// Role word ending the handler struct's name (`Users<Controller>`).
    pub(crate) fn handler_suffix(self) -> &'static str {
        match self {
            Self::Http => "Controller",
            Self::Graphql => "Resolver",
            Self::Ws => "Gateway",
            Self::Queue => "Processor",
            Self::Schedule => "Tasks",
            Self::Mcp => "Tool",
            Self::Events => "Listener",
        }
    }

    /// Decorator that makes a type this transport's host (`#[controller]`, …).
    pub(crate) fn host_decorator(self) -> &'static str {
        match self {
            Self::Http => "controller",
            Self::Graphql => "resolver",
            Self::Ws => "gateway",
            Self::Queue => "processor",
            Self::Schedule => "scheduled",
            Self::Mcp => "mcp",
            Self::Events => "listeners",
        }
    }

    /// Whether this transport's generated handler emits an event, on the log
    /// target its feature declares.
    pub(crate) fn logs(self) -> bool {
        match self {
            Self::Ws => true,
            Self::Http
            | Self::Graphql
            | Self::Queue
            | Self::Schedule
            | Self::Mcp
            | Self::Events => false,
        }
    }

    /// Whether this transport's adapter serves on the HTTP listener, so an app
    /// importing it listens.
    pub(crate) fn serves_on_http(self) -> bool {
        match self {
            Self::Http | Self::Graphql | Self::Ws | Self::Mcp => true,
            Self::Queue | Self::Schedule | Self::Events => false,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Names {
    /// `blog-posts`
    pub kebab: String,
    /// `blog_posts`
    pub snake: String,
    /// `BlogPosts`
    pub pascal: String,
    /// `BlogPost` — naive singular of `pascal`, used for entity/DTO names.
    pub singular: String,
}

/// The architecture rules this CLI ships — the same bytes `shared::AGENTS_BODY`
/// embeds.
static ARCHITECTURE_RULES: &str = include_str!("templates/architecture.md");

/// The structural vocabulary, word → the category that claims it, **derived**
/// from [`ARCHITECTURE_RULES`] rather than transcribed.
///
/// The rules file states it as one fenced block under *Reserved vocabulary*,
/// one row per category, continuation rows indented — so a row's first token is
/// its category when the line starts flush, and every other token is a word.
static RESERVED: LazyLock<BTreeMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut out = BTreeMap::new();
    let block = ARCHITECTURE_RULES
        .split_once("## Reserved vocabulary")
        .and_then(|(_, rest)| rest.split_once("```"))
        .and_then(|(_, rest)| rest.split_once("```"))
        .map_or_default(|(block, _)| block);

    let mut category = "";
    for line in block.lines().filter(|line| !line.trim().is_empty()) {
        let mut words = line.split_whitespace();
        if !line.starts_with(char::is_whitespace)
            && let Some(head) = words.next()
        {
            category = head;
        }
        for word in words {
            out.entry(word).or_insert(category);
        }
    }
    out
});

/// The category claiming `word`, or `None` when the layout has no meaning for
/// it.
pub(crate) fn reserved_category(word: &str) -> Option<&'static str> {
    RESERVED.get(word).copied()
}

/// How a category's words are already spent, in the sentence a refusal reads.
fn reserved_role(category: &str, word: &str) -> String {
    match category {
        "structure" => "a workspace directory".to_string(),
        "roles" => format!("the name of a role file (`{word}.rs`)"),
        "plurals" => format!("the name of a pluralized role folder (`{word}/`)"),
        "edges" => format!("the name of a transport adapter folder (`{word}/`)"),
        "families" => format!(
            "the first level of a crate family's paths, targets and variables \
             (`nest_rs::{word}::…`)"
        ),
        _ => "part of the structural vocabulary".to_string(),
    }
}

/// Reject path segments that would escape the features workspace, names whose derived
/// forms no crate, module or type could take, and names the layout has already spent.
pub(crate) fn validate_feature_name(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("feature name must not be empty".into());
    }
    if trimmed.contains("..") || trimmed.contains('/') || trimmed.contains('\\') {
        return Err("feature name must not contain path separators".into());
    }
    if trimmed.starts_with('.') {
        return Err("feature name must not start with '.'".into());
    }
    // The derived kebab is the crate/package/module name, so it must be a valid
    // identifier.
    let kebab = to_kebab(trimmed);
    validate_derived_kebab(&kebab)?;
    let snake = kebab.replace('-', "_");
    if is_keyword(&snake) {
        return Err(format!(
            "`{snake}` is a Rust keyword, which no module takes: pick the domain word around it \
             (`post_types`, not `type`)"
        ));
    }
    validate_entity(&Names::parse(trimmed))?;
    validate_not_reserved(&snake)?;
    // `OAuth` splits as `o_auth`, and is the family's word all the same.
    validate_not_reserved(&trimmed.to_lowercase().replace('-', "_"))
}

/// Reject names whose entity no type could be: `Self`, the one keyword shaped as a type.
pub(crate) fn validate_entity(names: &Names) -> Result<(), String> {
    let (name, entity) = (&names.snake, names.entity());
    if is_keyword(&entity) {
        return Err(format!(
            "`{name}` names its entity `{entity}`, a Rust keyword no type takes: pick the \
             domain word around it"
        ));
    }
    Ok(())
}

/// The keywords edition 2024, the scaffold's, reserves beyond those `syn`
/// refuses, whose list stops at edition 2018's.
const EDITION_KEYWORDS: [&str; 1] = ["gen"];

/// Whether `word`, shaped as an identifier, is a keyword of the scaffold's
/// edition, which no module, field or binding can be named.
pub(crate) fn is_keyword(word: &str) -> bool {
    syn::parse_str::<syn::Ident>(word).is_err() || EDITION_KEYWORDS.contains(&word)
}

/// `name`, a module's as its file spells it, as a path spells it: `r#type` for `type`.
pub(crate) fn path_segment(name: &str) -> String {
    let raw = format!("r#{name}");
    // `crate` and `super` take no `r#`, nor does a file's name that is no identifier.
    if is_keyword(name) && syn::parse_str::<syn::Ident>(&raw).is_ok() {
        raw
    } else {
        name.to_owned()
    }
}

/// Whether `<stem>.rs` can hold a module below another: `super` takes no `r#`, `foo-bar` is
/// no identifier, and `mod.rs` is that other module's own.
pub(crate) fn is_module_stem(stem: &str) -> bool {
    stem != "mod"
        && syn::parse_str::<syn::Ident>(&path_segment(stem))
            .is_ok_and(|module| module.unraw() == stem)
}

/// Refuse a name the structural vocabulary has already spent — `ModuleModule`,
/// or an `HttpModule` colliding with `nest_rs::http::HttpModule`.
fn validate_not_reserved(snake: &str) -> Result<(), String> {
    let Some(category) = reserved_category(snake) else {
        return Ok(());
    };
    Err(format!(
        "`{snake}` is reserved — the layout already spends it as {}, so a module of that name \
         makes every path that mentions it ambiguous. Pick the domain word instead: a module \
         about desktop applications is `programs`, not `apps`.",
        reserved_role(category, snake),
    ))
}

/// A derived kebab name must be a valid crate/package name: start with a
/// lowercase ASCII letter, then only lowercase letters, digits, or hyphens.
pub(crate) fn validate_derived_kebab(kebab: &str) -> Result<(), String> {
    if kebab.is_empty() {
        return Err("the name has no letters or digits to form a package name".into());
    }
    let starts_with_letter = kebab.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    let rest_valid = kebab
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !starts_with_letter || !rest_valid {
        return Err(format!(
            "`{kebab}` is not a valid package name — the name must reduce to one that starts \
             with a letter and uses only lowercase letters, digits, and hyphens"
        ));
    }
    Ok(())
}

impl Names {
    pub(crate) fn parse(raw: &str) -> Self {
        let kebab = to_kebab(raw);
        let snake = kebab.replace('-', "_");
        let pascal = to_pascal(&kebab);
        let singular = singularize(&pascal);
        Self {
            kebab,
            snake,
            pascal,
            singular,
        }
    }

    pub(crate) fn module(&self) -> String {
        format!("{}Module", self.pascal)
    }

    pub(crate) fn service(&self) -> String {
        format!("{}Service", self.pascal)
    }

    pub(crate) fn controller(&self) -> String {
        self.handler_for(Transport::Http)
    }

    pub(crate) fn resolver(&self) -> String {
        self.handler_for(Transport::Graphql)
    }

    pub(crate) fn gateway(&self) -> String {
        self.handler_for(Transport::Ws)
    }

    pub(crate) fn processor(&self) -> String {
        self.handler_for(Transport::Queue)
    }

    /// The `#[queue]` marker both sides of the queue import — the wire name and
    /// the payload type in one artifact.
    pub(crate) fn queue(&self) -> String {
        format!("{}Queue", self.pascal)
    }

    pub(crate) fn tasks(&self) -> String {
        self.handler_for(Transport::Schedule)
    }

    pub(crate) fn tool(&self) -> String {
        self.handler_for(Transport::Mcp)
    }

    pub(crate) fn listener(&self) -> String {
        self.handler_for(Transport::Events)
    }

    /// The fact the `g events` skeleton listens for — past tense, at the port.
    pub(crate) fn event(&self) -> String {
        format!("{}ChangedEvent", self.singular)
    }

    /// Module of that fact's file beside the facts a port declares already.
    pub(crate) fn event_mod(&self) -> String {
        format!("{}_changed_event", self.table())
    }

    /// Entity/wire-model name — singular Pascal (`users` → `User`).
    pub(crate) fn entity(&self) -> String {
        self.singular.clone()
    }

    /// SQL table name — singular snake (`users` → `user`, `blog_posts` → `blog_post`).
    pub(crate) fn table(&self) -> String {
        // `pascal` writes one capital a word, so a run of them is words of one letter.
        let mut out = String::new();
        for ch in self.singular.chars() {
            if ch.is_uppercase() && !out.is_empty() {
                out.push('_');
            }
            out.extend(ch.to_lowercase());
        }
        out
    }

    /// Create form derived from the entity (`CreatePost`), bare: it is the
    /// service's `Create` type, the GraphQL input and the REST body at once.
    pub(crate) fn create_op(&self) -> String {
        format!("Create{}", self.singular)
    }

    /// Update form derived from the entity (`UpdatePost`). Bare, same rationale
    /// as [`create_op`](Self::create_op).
    pub(crate) fn update_op(&self) -> String {
        format!("Update{}", self.singular)
    }

    /// Default queue payload a `g queue` scaffold emits — an imperative, verb-led
    /// **`Command`** the developer renames to the real action.
    pub(crate) fn command(&self) -> String {
        format!("Process{}Command", self.singular)
    }

    /// Module of the queue payload's file, `commands/<module>.rs`: the payload's
    /// name without its role word, which the folder says.
    pub(crate) fn command_mod(&self) -> String {
        format!("process_{}", self.table())
    }

    /// `Users<Transport>Module`, e.g. `UsersHttpModule`.
    pub(crate) fn module_for(&self, transport: Transport) -> String {
        format!("{}{}Module", self.pascal, transport.module_infix())
    }

    /// The handler struct name a given transport adapter declares.
    pub(crate) fn handler_for(&self, transport: Transport) -> String {
        format!("{}{}", self.pascal, transport.handler_suffix())
    }

    /// Shorthand for the HTTP adapter module name.
    pub(crate) fn http_module(&self) -> String {
        self.module_for(Transport::Http)
    }
}

/// Verbs a migration name leads with. Exactly one is stripped — a table
/// genuinely called `add_ons` survives `create_add_ons`.
const MIGRATION_VERBS: &[&str] = &[
    "create", "add", "alter", "change", "drop", "delete", "remove", "rename", "update", "modify",
    "init", "backfill", "make",
];

/// Words that introduce the table a migration acts *on* — everything after the
/// last one names it (`add_status_to_posts`, `create_index_on_users`).
const MIGRATION_TARGET_WORDS: &[&str] = &["to", "from", "on", "in", "into", "for"];

/// The table a migration name is about, as [`Names`]: `create_widgets` →
/// `widgets`, `add_status_to_posts` → `posts`, `drop_orgs_table` → `orgs`. The
/// identifier enum is the **table**, not the migration: `DeriveIden` snake-cases
/// it straight into the SQL. A name with nothing left to strip stands as its own
/// subject.
pub(crate) fn migration_subject(raw: &str) -> Names {
    let whole = Names::parse(raw);
    let all: Vec<&str> = whole.snake.split('_').filter(|t| !t.is_empty()).collect();
    let mut tokens: &[&str] = &all;

    if let Some(idx) = tokens
        .iter()
        .rposition(|t| MIGRATION_TARGET_WORDS.contains(t))
        && idx + 1 < tokens.len()
    {
        tokens = &tokens[idx + 1..];
    } else if let [verb, rest @ ..] = tokens
        && !rest.is_empty()
        && MIGRATION_VERBS.contains(verb)
    {
        tokens = rest;
    }
    if let [rest @ .., "table"] = tokens
        && !rest.is_empty()
    {
        tokens = rest;
    }

    if tokens.is_empty() {
        whole
    } else {
        Names::parse(&tokens.join("_"))
    }
}

/// The method a listener answers `event` with: `on_post_published`.
pub(crate) fn listener_method(event: &str) -> String {
    let fact = event.strip_suffix("Event").unwrap_or(event);
    format!("on_{}", to_kebab(fact).replace('-', "_"))
}

/// `raw` in kebab case, a run of capitals one word (`GUARDS`, `HTTPServer`), as
/// `#[instance]` splits an ident.
pub(crate) fn to_kebab(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_whitespace() || ch == '_' {
            if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
            continue;
        }
        if ch.is_uppercase() {
            let in_a_run = i > 0
                && chars[i - 1].is_uppercase()
                && !chars.get(i + 1).is_some_and(|next| next.is_lowercase());
            if i > 0 && !in_a_run && !out.ends_with('-') {
                out.push('-');
            }
            out.extend(ch.to_lowercase());
        } else if ch == '-' {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(ch);
        }
    }
    out.trim_matches('-').to_string()
}

fn to_pascal(kebab: &str) -> String {
    kebab
        .split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let mut head = first.to_uppercase().to_string();
                    head.push_str(chars.as_str());
                    head
                }
            }
        })
        .collect()
}

/// Naive English singularization over the last word of a PascalCase name.
/// Good enough for identifiers: `Users`→`User`, `Categories`→`Category`,
/// `Statuses`→`Status`. Already-singular words pass through unchanged.
fn singularize(pascal: &str) -> String {
    if pascal.is_empty() {
        return pascal.to_string();
    }

    let lower = pascal.to_lowercase();
    if lower.ends_with("ies") {
        // `Categories` → `Category` (keep original casing of the stem).
        return format!("{}y", &pascal[..pascal.len() - 3]);
    }
    for suffix in ["ses", "xes", "zes", "ches", "shes"] {
        if lower.ends_with(suffix) {
            // `statuses` → `status`, `boxes` → `box`
            let keep = pascal.len() - 2;
            return pascal[..keep].to_string();
        }
    }
    if lower.ends_with("ss") {
        // `address` is singular already.
        return pascal.to_string();
    }
    if let Some(stripped) = pascal.strip_suffix('s') {
        return stripped.to_string();
    }
    pascal.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_adapter_generator_per_framework_edge() {
        let generated: Vec<&str> = Transport::ALL.iter().map(|t| t.folder()).collect();
        let edges: Vec<&str> = nest_rs_core::Edge::ALL
            .iter()
            .map(|edge| edge.as_str())
            .collect();
        assert_eq!(generated, edges);
    }

    /// A failed scrape is silent — every reserved word accepted — so each
    /// category is asserted.
    #[test]
    fn derives_every_reserved_category_from_the_rules_file() {
        for (word, category) in [
            ("apps", "structure"),
            ("crates", "structure"),
            ("bin", "structure"),
            ("lib", "roles"),
            ("main", "roles"),
            ("service", "roles"),
            ("module", "roles"),
            ("entity", "roles"),
            ("indicator", "roles"),
            ("exception_filter", "roles"),
            ("input", "singulars"),
            ("services", "plurals"),
            ("dtos", "plurals"),
            ("inputs", "plurals"),
            ("guards", "plurals"),
            ("interceptors", "plurals"),
            ("exception_filters", "plurals"),
            ("http", "edges"),
            ("graphql", "edges"),
            ("oauth", "families"),
        ] {
            assert_eq!(
                reserved_category(word),
                Some(category),
                "`{word}` must be scraped from architecture.md as {category}",
            );
        }
        // `events` is an edge and never a plural folder: one folder name, one meaning.
        assert_eq!(reserved_category("events"), Some("edges"));
        assert_eq!(reserved_category("programs"), None);
        assert_eq!(reserved_category("filter"), None);
        assert!(validate_not_reserved("apps").is_err());
        assert!(validate_not_reserved("programs").is_ok());
        for name in ["bin", "lib", "main"] {
            assert!(validate_feature_name(name).is_err(), "{name}");
        }
    }

    /// The rules file spells a word of two parts in snake case, and the kebab
    /// form of a name never matches it.
    #[test]
    fn a_word_of_two_parts_is_reserved_however_it_is_written() {
        for (name, word) in [
            ("exception_filter", "exception_filter"),
            ("exception-filter", "exception_filter"),
            ("ExceptionFilter", "exception_filter"),
            ("exception_filters", "exception_filters"),
            ("EXCEPTION_FILTER", "exception_filter"),
            ("EXCEPTION-FILTER", "exception_filter"),
            ("GUARDS", "guards"),
            ("Inputs", "inputs"),
            ("BIN", "bin"),
            ("LIB", "lib"),
            ("Main", "main"),
            ("OAuth", "oauth"),
            ("OAUTH", "oauth"),
        ] {
            let refused = validate_feature_name(name).expect_err(name);
            assert!(refused.contains(&format!("`{word}`")), "{name}: {refused}");
        }
        assert!(validate_feature_name("filter").is_ok());
    }

    /// A run of capitals is one word, as `#[instance]` reads an ident; the words of a
    /// table are the name's own, one of a single letter included.
    #[test]
    fn a_run_of_capitals_is_one_word_and_a_letter_between_two_is_another() {
        for (raw, snake, table) in [
            ("ORDERS", "orders", "order"),
            ("HTTPServer", "http_server", "http_server"),
            ("BlogPosts", "blog_posts", "blog_post"),
            ("a_b_tests", "a_b_tests", "a_b_test"),
            ("x_y", "x_y", "x_y"),
        ] {
            let names = Names::parse(raw);
            assert_eq!(names.snake, snake, "{raw}");
            assert_eq!(names.table(), table, "{raw}");
        }
        for ident in ["GUARDS", "HTTPServer", "ReadReplica", "ExceptionFilter"] {
            assert_eq!(
                Names::parse(ident).snake,
                nest_rs_codegen::snake_case(ident),
                "{ident}"
            );
        }
    }

    /// A family's first level is its members': a product module there would
    /// read as one of them in every path, target and variable.
    #[test]
    fn a_family_word_is_refused_naming_the_family_it_belongs_to() {
        let refused = validate_feature_name("oauth").expect_err("a family's word");
        assert!(refused.contains("nest_rs::oauth::"), "{refused}");
        assert!(validate_feature_name("sign_in").is_ok());
    }

    /// A port of the same name would hold a module of its own name, which the
    /// scaffold's clippy refuses (`module_inception`).
    #[test]
    fn every_file_a_generator_writes_at_a_port_takes_a_word_no_port_may_take() {
        for stem in [
            "module", "service", "entity", "commands", "event", "subject",
        ] {
            assert!(
                validate_feature_name(stem).is_err(),
                "a generator writes `{stem}` at a port, so no port may be `{stem}`",
            );
        }
    }

    /// `#[instance]` cannot read the rules file, so it refuses from a list of
    /// its own: the same words, or an instance takes one a module may not.
    #[test]
    fn the_instance_decorator_refuses_the_vocabulary_the_rules_reserve() {
        let scraped: std::collections::BTreeSet<&str> = RESERVED.keys().copied().collect();
        let refused: std::collections::BTreeSet<&str> =
            nest_rs_codegen::__private::RESERVED_VOCABULARY
                .iter()
                .copied()
                .collect();
        assert_eq!(refused, scraped);
    }

    /// A module, a field or a binding the generators write in the name's
    /// snake form cannot be a keyword of the edition they write it under.
    #[test]
    fn a_keyword_names_no_module() {
        for name in ["type", "gen", "self", "async", "Gen", "selfs"] {
            let refused = validate_feature_name(name).expect_err(name);
            assert!(refused.contains("keyword"), "{name}: {refused}");
        }
        for name in [
            "types",
            "generator",
            "self_service",
            "async-jobs",
            "supers",
            "mods",
        ] {
            assert!(validate_feature_name(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn a_stem_no_mod_leads_to_names_no_module() {
        for stem in ["post", "blog_post", "type", "gen"] {
            assert!(is_module_stem(stem), "{stem}");
        }
        for stem in [
            "super",
            "self",
            "crate",
            "mod",
            "blog-post",
            "public.posts",
            "../x",
            "post ",
            "r#match",
            "",
        ] {
            assert!(!is_module_stem(stem), "{stem}");
        }
    }

    #[test]
    fn a_path_spells_a_keyword_raw() {
        for (name, segment) in [
            ("type", "r#type"),
            ("gen", "r#gen"),
            ("types", "types"),
            ("crate", "crate"),
            ("super", "super"),
            ("foo-bar", "foo-bar"),
        ] {
            assert_eq!(path_segment(name), segment);
        }
    }

    /// `EDITION_KEYWORDS` is the edition the scaffold compiles under: a new
    /// one fails here until its reserved words are read.
    #[test]
    fn the_keywords_refused_are_those_of_the_scaffold_s_edition() {
        assert!(
            crate::templates::workspace::ROOT_CARGO.contains("\nedition = \"2024\"\n"),
            "the scaffold's edition moved: `EDITION_KEYWORDS` lists edition 2024's"
        );
    }

    #[test]
    fn rejects_path_traversal_feature_names() {
        assert!(validate_feature_name("/tmp/pwn").is_err());
        assert!(validate_feature_name("../escape").is_err());
        assert!(validate_feature_name("valid_name").is_ok());
    }

    #[test]
    fn rejects_names_that_derive_an_invalid_package_name() {
        // `!` survives kebab derivation → `bad-name!`.
        assert!(validate_feature_name("Bad Name!").is_err());
        assert!(validate_feature_name("has space ok").is_ok()); // → has-space-ok
        assert!(validate_derived_kebab("bad-name!").is_err());
        assert!(
            validate_derived_kebab("123-start").is_err(),
            "must start with a letter"
        );
        assert!(validate_derived_kebab("").is_err());
        assert!(validate_derived_kebab("good-name").is_ok());
        assert!(validate_derived_kebab("blog-posts2").is_ok());
    }

    #[test]
    fn parses_kebab_names() {
        let names = Names::parse("my-api");
        assert_eq!(names.kebab, "my-api");
        assert_eq!(names.snake, "my_api");
        assert_eq!(names.pascal, "MyApi");
        assert_eq!(names.module(), "MyApiModule");
    }

    #[test]
    fn parses_snake_names() {
        let names = Names::parse("blog_posts");
        assert_eq!(names.kebab, "blog-posts");
        assert_eq!(names.snake, "blog_posts");
        assert_eq!(names.pascal, "BlogPosts");
        assert_eq!(names.singular, "BlogPost");
    }

    /// `#[crud]` reads a host's resource off its name with its own copy of
    /// the rule: the CLI links no framework crate, so the two are held here.
    #[test]
    fn the_generator_and_crud_singularize_alike() {
        for word in [
            "Users",
            "Categories",
            "Statuses",
            "Boxes",
            "Matches",
            "Wishes",
            "Quizzes",
            "Address",
            "Post",
            "BlogPosts",
            "ArtistExhibitions",
        ] {
            assert_eq!(
                singularize(word),
                nest_rs_codegen::__private::singular(word),
                "{word}"
            );
        }
    }

    #[test]
    fn singularizes_entity_names() {
        assert_eq!(Names::parse("users").entity(), "User");
        assert_eq!(Names::parse("categories").entity(), "Category");
        assert_eq!(Names::parse("statuses").entity(), "Status");
        assert_eq!(Names::parse("post").entity(), "Post");
        assert_eq!(Names::parse("address").entity(), "Address");
    }

    #[test]
    fn dto_and_transport_module_names() {
        let names = Names::parse("posts");
        assert_eq!(names.create_op(), "CreatePost");
        assert_eq!(names.update_op(), "UpdatePost");
        assert_eq!(names.command(), "ProcessPostCommand");
        assert_eq!(names.processor(), "PostsProcessor");
        assert_eq!(names.module_for(Transport::Http), "PostsHttpModule");
        assert_eq!(names.module_for(Transport::Graphql), "PostsGraphqlModule");
        assert_eq!(names.handler_for(Transport::Ws), "PostsGateway");
        assert_eq!(names.http_module(), "PostsHttpModule");
    }

    #[test]
    fn migration_names_resolve_to_the_table_they_touch() {
        // `DeriveIden` would turn a `CreateWidgets` enum into a `create_widgets` table.
        let subject = migration_subject("create_widgets");
        assert_eq!(subject.singular, "Widget");
        assert_eq!(subject.table(), "widget");

        for (name, entity) in [
            ("create_org", "Org"),
            ("add_posts", "Post"),
            ("drop_widgets", "Widget"),
            ("alter_blog_posts", "BlogPost"),
            ("rename_categories", "Category"),
            ("create_users_table", "User"),
            ("backfill_statuses", "Status"),
        ] {
            assert_eq!(migration_subject(name).singular, entity, "{name}");
        }

        assert_eq!(migration_subject("add_status_to_posts").singular, "Post");
        assert_eq!(migration_subject("create_index_on_users").singular, "User");
        assert_eq!(
            migration_subject("drop_legacy_column_from_orgs").singular,
            "Org"
        );

        assert_eq!(migration_subject("create_add_ons").singular, "AddOn");
        assert_eq!(migration_subject("init").singular, "Init");
        assert_eq!(migration_subject("widgets").singular, "Widget");
    }

    #[test]
    fn a_listener_answers_a_fact_by_what_happened() {
        for (event, method) in [
            ("PostPublishedEvent", "on_post_published"),
            ("PostChangedEvent", "on_post_changed"),
            ("OrderPlacedEvent", "on_order_placed"),
        ] {
            assert_eq!(listener_method(event), method);
        }
        for (port, module) in [
            ("posts", "post_changed_event"),
            ("blog_posts", "blog_post_changed_event"),
        ] {
            assert_eq!(Names::parse(port).event_mod(), module);
        }
    }

    #[test]
    fn a_queue_payloads_file_drops_the_word_its_folder_says() {
        for (port, module) in [
            ("posts", "process_post"),
            ("blog_posts", "process_blog_post"),
        ] {
            assert_eq!(Names::parse(port).command_mod(), module);
        }
    }
}
