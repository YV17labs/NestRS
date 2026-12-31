//! The naming law as one function: `home` answers the name and the file a type
//! should have, and a type is refused exactly where it differs from what is
//! written, so a remedy taken leaves nothing to refuse.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use toml_edit::Item;

use super::climb::in_full;
use super::evidence::Source;
use super::finding::{Breach, Fact, Holder, Home, Second};
use crate::context::{NestrsWorkspace, opens_a_workspace, read_manifest};
use crate::error::{CliError, CliResult, FileAction};
use crate::naming::{Names, Transport, to_kebab, validate_feature_name};

/// What a type is, which its name's last word says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Host(Transport),
    Module,
    Config,
    Indicator,
    Service,
    Guard,
    Interceptor,
    ExceptionFilter,
    /// An app-wide pipe, a `GlobalPipe`.
    Pipe,
    /// An argument's pipe, which `Piped<…>` names: no provider, so it is bare.
    ArgumentPipe,
    Strategy,
    Dto,
    Command,
    Event,
    Input,
    Mail,
    Registry,
    Client,
    Store,
    Factory,
    Source,
    Bridge,
}

/// How a role's name and file are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// The edge alone has it, and its name never says it.
    Host(Transport),
    /// One per module and edge, named for both.
    Stem,
    Service,
    /// Bound beside others, so its name may hold a word more.
    Layer,
    /// Crosses a boundary, at the port.
    Payload,
    Input,
    /// A custom provider, named for what it is.
    Provider,
}

impl Role {
    /// Every role a file or a plural folder is named for.
    pub(super) const ALL: [Self; 27] = [
        Self::Host(Transport::Http),
        Self::Host(Transport::Graphql),
        Self::Host(Transport::Ws),
        Self::Host(Transport::Queue),
        Self::Host(Transport::Schedule),
        Self::Host(Transport::Mcp),
        Self::Host(Transport::Events),
        Self::Module,
        Self::Config,
        Self::Indicator,
        Self::Service,
        Self::Guard,
        Self::Interceptor,
        Self::ExceptionFilter,
        Self::Pipe,
        Self::Strategy,
        Self::Dto,
        Self::Command,
        Self::Event,
        Self::Input,
        Self::Mail,
        Self::Registry,
        Self::Client,
        Self::Store,
        Self::Factory,
        Self::Source,
        Self::Bridge,
    ];

    /// What a name in a host's file may be beside the host.
    const PAYLOADS: [Self; 4] = [Self::Dto, Self::Command, Self::Event, Self::Input];

    /// Its word, which its name ends in.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Host(edge) => edge.handler_suffix(),
            Self::Module => "Module",
            Self::Config => "Config",
            Self::Indicator => "Indicator",
            Self::Service => "Service",
            Self::Guard => "Guard",
            Self::Interceptor => "Interceptor",
            Self::ExceptionFilter => "ExceptionFilter",
            Self::Pipe | Self::ArgumentPipe => "Pipe",
            Self::Strategy => "Strategy",
            Self::Dto => "Dto",
            Self::Command => "Command",
            Self::Event => "Event",
            Self::Input => "Input",
            Self::Mail => "Mail",
            Self::Registry => "Registry",
            Self::Client => "Client",
            Self::Store => "Store",
            Self::Factory => "Factory",
            Self::Source => "Source",
            Self::Bridge => "Bridge",
        }
    }

    /// The stem of its file: its word, as a file spells it.
    pub(super) fn stem(self) -> String {
        match self {
            Self::Host(edge) => edge.handler_mod().to_owned(),
            _ => snake(self.word()),
        }
    }

    /// The folder holding several of it, where it has one.
    pub(super) fn plural(self) -> Option<&'static str> {
        match self {
            Self::Service => Some("services"),
            Self::Guard => Some("guards"),
            Self::Interceptor => Some("interceptors"),
            Self::ExceptionFilter => Some("exception_filters"),
            Self::Pipe | Self::ArgumentPipe => Some("pipes"),
            Self::Strategy => Some("strategies"),
            Self::Dto => Some("dtos"),
            Self::Command => Some("commands"),
            Self::Input => Some("inputs"),
            Self::Mail => Some("mails"),
            Self::Host(_)
            | Self::Module
            | Self::Config
            | Self::Indicator
            | Self::Event
            | Self::Registry
            | Self::Client
            | Self::Store
            | Self::Factory
            | Self::Source
            | Self::Bridge => None,
        }
    }

    fn shape(self) -> Shape {
        match self {
            Self::Host(edge) => Shape::Host(edge),
            Self::Module | Self::Config | Self::Indicator => Shape::Stem,
            Self::Service => Shape::Service,
            Self::Guard
            | Self::Interceptor
            | Self::ExceptionFilter
            | Self::Pipe
            | Self::ArgumentPipe
            | Self::Strategy => Shape::Layer,
            Self::Dto | Self::Command | Self::Event | Self::Mail => Shape::Payload,
            Self::Input => Shape::Input,
            Self::Registry
            | Self::Client
            | Self::Store
            | Self::Factory
            | Self::Source
            | Self::Bridge => Shape::Provider,
        }
    }

    /// The role in a sentence, with its verb where one edge alone has it.
    fn noun(self) -> &'static str {
        match self {
            Self::Host(Transport::Http) => "a controller is",
            Self::Host(Transport::Graphql) => "a resolver is",
            Self::Host(Transport::Ws) => "a gateway is",
            Self::Host(Transport::Queue) => "a processor is",
            Self::Host(Transport::Schedule) => "scheduled tasks are",
            Self::Host(Transport::Mcp) => "a tool is",
            Self::Host(Transport::Events) => "a listener is",
            Self::Module => "a module",
            Self::Config => "a config",
            Self::Indicator => "an indicator",
            Self::Service => "a service",
            Self::Guard => "a guard",
            Self::Interceptor => "an interceptor",
            Self::ExceptionFilter => "an exception filter",
            Self::Pipe => "an app-wide pipe",
            Self::ArgumentPipe => "an argument's or a field's pipe",
            Self::Strategy => "a strategy",
            Self::Dto => "a transfer object",
            Self::Command => "a queue payload",
            Self::Event => "a published fact",
            Self::Input => "a GraphQL input is",
            Self::Mail => "a mail",
            Self::Registry => "a registry",
            Self::Client => "a client",
            Self::Store => "a store",
            Self::Factory => "a factory",
            Self::Source => "a source",
            Self::Bridge => "a bridge",
        }
    }

    fn file(self) -> String {
        format!("{}.rs", self.stem())
    }

    pub(super) fn of_stem(stem: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.stem() == stem)
    }

    fn of_plural(folder: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|role| role.plural() == Some(folder))
    }
}

/// What a crate is to its workspace, so whether its module's word is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tree {
    App,
    Features,
    Other,
}

/// A crate's `src/`, and what its workspace makes of it.
pub(super) struct Package {
    /// As the walk spells it, which each of its files' paths opens with.
    src: PathBuf,
    name: String,
    tree: Tree,
    /// Whether its files are named for the types they declare.
    names_types: bool,
}

impl Package {
    /// The crate whose sources stand in `src`: an app or the features crate where the
    /// folder holding `apps/` or `crates/` is a nestrs workspace's root, whatever the
    /// folders are called. A manifest that does not read fails the scan, naming it.
    pub(super) fn of(src: &Path) -> CliResult<Self> {
        let whole = std::fs::canonicalize(src).map_err(CliError::file(FileAction::Resolve, src))?;
        let mut above = whole.ancestors().skip(1);
        let named = |folder: Option<&Path>| {
            folder
                .and_then(Path::file_name)
                .and_then(OsStr::to_str)
                .unwrap_or_default()
                .to_owned()
        };
        let own = above.next();
        let beside = above.next();
        let root = above.next();
        let (name, container) = (named(own), named(beside));
        let tree = match (container.as_str(), name.as_str()) {
            ("apps", _) => Tree::App,
            ("crates", "features") => Tree::Features,
            _ => Tree::Other,
        };
        let of_a_workspace = match root {
            Some(root) => NestrsWorkspace::at(root)?.is_some(),
            None => false,
        };
        let expands_or_witnesses = match (own, beside, root) {
            (Some(own), Some(beside), Some(root)) => {
                is_proc_macro(own)? || !of_a_workspace && is_fixture(own, beside, root)?
            }
            _ => false,
        };
        Ok(Self {
            src: src.to_path_buf(),
            name,
            tree: if of_a_workspace { tree } else { Tree::Other },
            names_types: !expands_or_witnesses,
        })
    }
}

/// Whether the crate at `own` exports macros alone: each of its files is named for the
/// decorator it expands.
fn is_proc_macro(own: &Path) -> CliResult<bool> {
    let manifest = read_manifest(own)?;
    let declared = manifest
        .as_ref()
        .and_then(|doc| doc.get("lib")?.get("proc-macro")?.as_bool());
    Ok(declared == Some(true))
}

/// Whether the crate at `own` only witnesses the others, each of its files named for what it
/// witnesses: the workspace at `root` keeps it from publishing, and publishes one standing
/// `beside` it.
fn is_fixture(own: &Path, beside: &Path, root: &Path) -> CliResult<bool> {
    let publishes = |dir: &Path| -> CliResult<Option<bool>> {
        let manifest = read_manifest(dir)?;
        let package = manifest.as_ref().and_then(|doc| doc.get("package"));
        Ok(package.map(|package| package.get("publish").and_then(Item::as_bool) != Some(false)))
    };
    if publishes(own)? != Some(false) || !opens_a_workspace(root)? {
        return Ok(false);
    }
    let unlisted = |refused| CliError::file(FileAction::List, beside)(refused);
    for entry in std::fs::read_dir(beside).map_err(unlisted)? {
        let sibling = entry.map_err(unlisted)?.path();
        if publishes(&sibling)? == Some(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Where a file stands, read off its path.
#[derive(Debug, Clone)]
pub(super) struct Place {
    module: Vec<String>,
    edge: Option<Transport>,
    plural: Option<String>,
    /// Folders below the edge that are no role's.
    stray: Option<String>,
    pub(super) stem: String,
    tree: Tree,
    package: String,
    names_types: bool,
    below: String,
}

impl Place {
    /// Where `path`, a file below `package`'s `src/`, stands. `None` for a name that is no
    /// UTF-8.
    pub(super) fn of(path: &Path, package: &Package) -> Option<Self> {
        let relative = path.strip_prefix(&package.src).ok()?;
        let parts: Vec<&str> = relative.iter().map(OsStr::to_str).collect::<Option<_>>()?;
        let (file, folders) = parts.split_last()?;
        let tree = package.tree;
        let mut module: Vec<String> = folders.iter().map(|f| (*f).to_owned()).collect();
        let below = parts.join("/");
        let holds_a_role = |folder: &str| folder == "entities" || Role::of_plural(folder).is_some();
        let (edge, plural, stray);
        let first_edge = module
            .iter()
            .position(|f| Transport::of_folder(f).is_some());
        if let Some(at) = first_edge.filter(|_| tree != Tree::Other) {
            let mut rest = module.split_off(at);
            edge = Transport::of_folder(&rest.remove(0));
            (plural, stray) = match rest.as_slice() {
                [] => (None, None),
                [folder] if holds_a_role(folder) => (Some(folder.clone()), None),
                _ => (None, Some(rest.join("/"))),
            };
        } else {
            plural = module.pop_if(|folder| holds_a_role(folder));
            edge = module
                .pop_if(|folder| Transport::of_folder(folder).is_some())
                .and_then(|folder| Transport::of_folder(&folder));
            stray = None;
        }
        Some(Self {
            module,
            edge,
            plural,
            stray,
            stem: file.strip_suffix(".rs")?.to_owned(),
            tree,
            package: package.name.clone(),
            names_types: package.names_types,
            below,
        })
    }

    /// The file `rest` below this module, under `edge` where it names one.
    fn at(&self, edge: Option<Transport>, rest: &[&str]) -> String {
        self.module
            .iter()
            .map(String::as_str)
            .chain(edge.map(Transport::folder))
            .chain(rest.iter().copied())
            .collect::<Vec<_>>()
            .join("/")
    }

    /// The file named for `word`: this one where it spells it already.
    fn file_of(&self, word: &str) -> String {
        if norm(&self.stem) == norm(word) {
            format!("{}.rs", self.stem)
        } else {
            format!("{}.rs", snake(word))
        }
    }

    /// Whether a module's word is asked of what stands here.
    fn judged(&self) -> bool {
        self.tree != Tree::Other && !self.module.is_empty()
    }

    /// Whether a role one edge alone has may stand here under none: a crate or
    /// an app's module serving that edge is its folder.
    fn flat(&self) -> bool {
        self.edge.is_none() && !(self.tree == Tree::Features && !self.module.is_empty())
    }

    fn in_plural_of(&self, role: Role) -> bool {
        role.plural().is_some() && self.plural.as_deref() == role.plural() && self.stem != "mod"
    }

    /// Whether the file is one no rule reads: a test's, and Cargo's `src/bin/`.
    pub(super) fn is_unread(&self) -> bool {
        let mut folders = self.below.rsplit('/').skip(1);
        matches!(self.stem.as_str(), "testing" | "tests")
            || self.below.starts_with("bin/")
            || folders.any(|folder| folder == "tests")
    }

    /// Whether the file's name answers for what it declares: Rust's own does not, nor
    /// what holds no role by its table, nor any of a crate that expands or witnesses.
    pub(super) fn names_a_type(&self) -> bool {
        const NAMELESS: [&str; 6] = ["lib", "main", "build", "inventory", "constants", "entity"];
        self.names_types
            && !NAMELESS.contains(&self.stem.as_str())
            && self.plural.as_deref() != Some("entities")
    }

    /// The module its folder makes of the file, from its crate's root: empty for the
    /// root's own file.
    pub(super) fn module_path(&self) -> Vec<String> {
        let mut module: Vec<String> = self.below.split('/').map(str::to_owned).collect();
        module.pop();
        let mut is_root = module.is_empty() && matches!(self.stem.as_str(), "lib" | "main");
        // Cargo makes a crate of `src/bin/seed.rs`, and of `src/bin/seed/main.rs`.
        if module.first().is_some_and(|folder| folder == "bin") {
            is_root = module.len() == 1 || module.len() == 2 && self.stem == "main";
            module.drain(..module.len().min(2));
        }
        if self.stem != "mod" && !is_root {
            module.push(self.stem.clone());
        }
        module
    }

    /// The role its file, or its plural folder, is named for.
    fn slot(&self) -> Option<Role> {
        match &self.plural {
            Some(folder) if self.stem != "mod" => Role::of_plural(folder),
            Some(_) => None,
            None => Role::of_stem(&self.stem),
        }
    }

    /// The module's words a name of `role` may open with, the one a remedy
    /// writes first.
    fn words(&self, role: Role) -> Vec<String> {
        let Some(inner) = self.module.last().filter(|_| self.tree != Tree::Other) else {
            return if self.tree == Tree::App && role == Role::Module {
                vec![self.package.clone()]
            } else {
                Vec::new()
            };
        };
        let (inner, joined) = (inner.clone(), self.module.join("_"));
        match role.shape() {
            _ if matches!(role, Role::Module | Role::Config) => vec![joined, inner],
            Shape::Host(_) | Shape::Stem | Shape::Service => vec![inner, joined],
            Shape::Layer | Shape::Payload | Shape::Input | Shape::Provider => {
                let mut words = vec![subject(&inner)];
                words.extend([inner, joined].iter().flat_map(|word| readings(word)));
                words
            }
        }
    }

    /// The enclosing module `word` names, where this one is nested in it.
    fn outer(&self, word: &str) -> Option<Self> {
        if self.tree == Tree::Other || word.is_empty() {
            return None;
        }
        (1..self.module.len())
            .map(|depth| &self.module[..depth])
            .find(|above| {
                norm(word) == norm(&above[above.len() - 1]) || norm(word) == norm(&above.join("_"))
            })
            .map(|above| Self {
                module: above.to_vec(),
                ..self.clone()
            })
    }

    /// The module `word` would have for itself.
    fn of_its_own(&self, word: &str) -> Self {
        Self {
            module: vec![snake(word)],
            ..self.clone()
        }
    }

    /// A host's `core` and the version it says, which none does where that version ends the
    /// name of a module it may be named for: `api_v2` holds `ApiV2Controller`.
    fn versioned<'a>(&self, core: &'a str, role: Role) -> (&'a str, &'a str) {
        let a_module = self.words(role).iter().any(|word| norm(word) == norm(core));
        if a_module || self.outer(core).is_some() {
            return (core, "");
        }
        split_version(core)
    }

    /// `core` read for an edge's word at its end: what stands before it, the
    /// edge, and the version that followed it. A word that ends the module's or
    /// the crate's own name is no edge's; nor, but for the edge the file stands
    /// in, is one its plural folder's file spells.
    fn says<'a>(&self, core: &'a str, role: Role) -> (&'a str, Option<Transport>, &'a str) {
        let unsaid = (core, None, "");
        if role == Role::Service && self.edge.is_none() {
            return unsaid;
        }
        let named_by_its_file = self.in_plural_of(role) && norm(&self.stem) == norm(core);
        let package = (self.tree != Tree::Features).then(|| {
            let package = self.package.as_str();
            let package = package.strip_prefix("nestrs-").unwrap_or(package);
            package.strip_prefix("nest-rs-").unwrap_or(package)
        });
        let names: Vec<String> = self
            .module
            .iter()
            .map(String::as_str)
            .chain(package)
            .flat_map(readings)
            .map(|name| norm(&name))
            .collect();
        let (unversioned, version) = split_version(core);
        for (word, version) in [(core, ""), (unversioned, version)] {
            for edge in Transport::ALL {
                let Some(rest) = word.strip_suffix(edge.module_infix()) else {
                    continue;
                };
                let ends_a_name = |spelled: &str, end: &str| {
                    names.iter().any(|name| {
                        name.ends_with(end)
                            && (norm(spelled) == *name
                                || self.edge != Some(edge)
                                    && norm(spelled).ends_with(name.as_str()))
                    })
                };
                let its_own = named_by_its_file && self.edge != Some(edge)
                    || ends_a_name(word, edge.folder())
                    // `print_queue_v2` ends in its version, and its word before it.
                    || ends_a_name(core, &format!("{}{}", edge.folder(), norm(version)));
                if !its_own {
                    return (rest, Some(edge), version);
                }
            }
        }
        unsaid
    }
}

fn norm(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// `name` as a path writes it, `OAuth` the one word its family's paths spell.
fn snake(name: &str) -> String {
    let words = format!("-{}-", to_kebab(name)).replace("-o-auth-", "-oauth-");
    words.trim_matches('-').replace('-', "_")
}

/// Whether a module may be called `word`, as a generator would let it.
fn names_a_module(word: &str) -> bool {
    validate_feature_name(word).is_ok()
}

fn pascal(name: &str) -> String {
    Names::parse(name).pascal
}

/// `folder` in the singular a generator names a port's types with, which drops the `s`
/// of a word that is no plural too: read, and written only as [`subject`] says.
fn singular(folder: &str) -> String {
    Names::parse(folder).table()
}

/// `folder`, and every singular it may be the plural of: an ending spells several
/// (`categories` and `movies`, `boxes` and `courses`), so a name passes by any.
pub(super) fn readings(folder: &str) -> Vec<String> {
    const ENDINGS: [(&str, &str); 13] = [
        ("s", ""),
        ("ses", "s"),
        ("ses", "sis"),
        ("xes", "x"),
        ("zes", "z"),
        ("zzes", "z"),
        ("ches", "ch"),
        ("shes", "sh"),
        ("oes", "o"),
        ("ves", "f"),
        ("ves", "fe"),
        ("ices", "ix"),
        ("ices", "ex"),
    ];
    const IRREGULAR: [(&str, &str); 3] = [
        ("children", "child"),
        ("criteria", "criterion"),
        ("people", "person"),
    ];
    let (before, last) = folder.split_at(folder.rfind('_').map_or(0, |at| at + 1));
    let regular = ENDINGS
        .iter()
        .filter(|_| !last.ends_with("ss"))
        .filter_map(|(plural, one)| Some(format!("{}{one}", last.strip_suffix(plural)?)));
    let irregular = IRREGULAR
        .iter()
        .filter(|(plural, _)| *plural == last)
        .map(|(_, one)| (*one).to_owned());
    [folder.to_owned(), singular(folder)]
        .into_iter()
        .chain(regular.chain(irregular).map(|one| format!("{before}{one}")))
        .collect()
}

/// The word a remedy opens a name with: `folder`'s singular, or `folder` itself where
/// the generator's reading of it may be no word (`statu`, `analytic`, `cours`, `movy`).
fn subject(folder: &str) -> String {
    const MISREAD: [&str; 30] = [
        "alias",
        "analytics",
        "atlas",
        "bias",
        "calories",
        "canvas",
        "chaos",
        "cookies",
        "dns",
        "economics",
        "gas",
        "graphics",
        "hoodies",
        "https",
        "knives",
        "kudos",
        "lens",
        "logistics",
        "movies",
        "news",
        "physics",
        "pies",
        "selfies",
        "series",
        "sms",
        "species",
        "statistics",
        "ties",
        "tls",
        "zombies",
    ];
    let last = folder.rsplit('_').next().unwrap_or(folder);
    let ends = |endings: &[&str]| endings.iter().any(|ending| last.ends_with(ending));
    let misread = MISREAD.contains(&last)
        || ends(&["us", "is", "oes", "lves"])
        || ends(&["ses", "zes", "ches"]) && !ends(&["sses", "tches", "nches", "rches"]);
    if misread {
        folder.to_owned()
    } else {
        singular(folder)
    }
}

/// `PostsV2` is `Posts` and `V2`.
fn split_version(name: &str) -> (&str, &str) {
    let unnumbered = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match unnumbered.strip_suffix('V') {
        Some(core) if unnumbered.len() < name.len() => name.split_at(core.len()),
        _ => (name, ""),
    }
}

/// `name` without its role's word, read with its `s` added or dropped where something
/// stands before it, and as `Filter` for an exception filter, `Email` for a mail; `name`
/// where it ends in none.
fn core_of(name: &str, role: Role) -> &str {
    let word = role.word();
    let other = word
        .strip_suffix('s')
        .map_or_else(|| format!("{word}s"), str::to_owned);
    name.strip_suffix(word)
        .or_else(|| {
            name.strip_suffix(other.as_str())
                .filter(|core| !core.is_empty())
        })
        .or_else(|| {
            let other = match role {
                Role::ExceptionFilter => "Filter",
                Role::Mail => "Email",
                _ => return None,
            };
            name.strip_suffix(other)
        })
        .unwrap_or(name)
}

/// Whether `name`, in Pascal case, opens with one of `words`, whole: `UserDto` with
/// `user`, and `UsernameDto` with another.
fn opens(name: &str, words: &[String]) -> bool {
    let ends = name
        .char_indices()
        .filter(|(at, next)| *at > 0 && !next.is_lowercase())
        .map(|(at, _)| at);
    ends.chain([name.len()])
        .any(|end| words.iter().any(|word| norm(&name[..end]) == norm(word)))
}

/// A type the file declares, with what gives it its role, in source order.
#[derive(Debug)]
pub(super) struct Declared {
    pub(super) name: String,
    pub(super) evidence: Vec<Evidence>,
}

/// One thing that gives a type its role.
#[derive(Debug, Clone)]
pub(super) struct Evidence {
    pub(super) role: Role,
    /// How a refusal says it, e.g. ``carries `#[gateway]` ``.
    pub(super) mark: String,
}

/// What the rest of the file says of one type.
#[derive(Clone, Copy)]
struct Beside<'a> {
    /// Every name the file declares, and each one a remedy gave another of its types.
    taken: &'a [String],
    /// Whether the file holds another type of the role.
    sibling: bool,
    /// Whether the type carries its role, rather than ending in its word.
    decorated: bool,
}

/// The name and the file a type should have, and a second such pair.
struct Answer {
    home: Home,
    second: Option<Second>,
}

impl Answer {
    fn new(name: String, path: String) -> Self {
        Self {
            home: Home::new(name, path),
            second: None,
        }
    }

    fn or(mut self, second: Option<(String, String)>) -> Self {
        self.second = second.map(|(name, path)| Second {
            home: Home::new(name, path),
            own_module: false,
        });
        self
    }

    fn or_its_own_module(mut self, name: String, path: String) -> Self {
        self.second = Some(Second {
            home: Home::new(name, path),
            own_module: true,
        });
        self
    }
}

/// A name being judged, cut into its role's word and what stands before it.
struct Named<'a> {
    name: &'a str,
    role: Role,
    place: &'a Place,
    beside: Beside<'a>,
    /// Whether the name ends in its role's word.
    said: bool,
    /// The name without that word.
    core: &'a str,
    /// The module's words, and the first as a type opens with it.
    words: Vec<String>,
    first: String,
}

/// What the law asks of `name`. A second remedy whose name another type of the file takes is
/// none, and one whose name is free stands alone where the first's is taken.
fn home(name: &str, role: Role, place: &Place, beside: Beside<'_>) -> Answer {
    let free = |home: &Home| home.name == name || !beside.taken.contains(&home.name);
    let Answer { home, second } = asked(name, role, place, beside);
    match second.filter(|second| free(&second.home)) {
        Some(second) if !free(&home) => Answer {
            home: second.home,
            second: None,
        },
        second => Answer { home, second },
    }
}

fn asked(name: &str, role: Role, place: &Place, beside: Beside<'_>) -> Answer {
    if role == Role::ArgumentPipe {
        let bare = name
            .strip_suffix(role.word())
            .filter(|bare| !bare.is_empty())
            .unwrap_or(name);
        let path = place.at(place.edge, &["pipes", &place.file_of(bare)]);
        return Answer::new(bare.to_owned(), path);
    }
    let words = place.words(role);
    let named = Named {
        name,
        role,
        place,
        beside,
        said: name.ends_with(role.word()),
        core: core_of(name, role),
        first: words.first().map_or_default(|word| pascal(word)),
        words,
    };
    match role.shape() {
        Shape::Host(edge) => named.host(edge),
        Shape::Stem | Shape::Service | Shape::Layer => named.own(),
        Shape::Payload | Shape::Input => named.payload(),
        Shape::Provider => named.provider(),
    }
}

impl Named<'_> {
    fn taken(&self, name: &str) -> bool {
        self.beside.taken.iter().any(|taken| taken == name)
    }

    /// Whether `core` is the module's word itself.
    fn is_the_module(&self, core: &str) -> bool {
        self.words.iter().any(|word| norm(word) == norm(core))
    }

    fn host(self, edge: Transport) -> Answer {
        let (place, word) = (self.place, self.role.word());
        let (mut core, mut version) = place.versioned(self.core, self.role);
        while let (rest, Some(said), _) = place.says(core, self.role)
            && said == edge
        {
            core = rest;
            if version.is_empty() {
                (core, version) = place.versioned(core, self.role);
            }
        }
        let folder = (!place.flat()).then_some(edge);
        let file = self.role.file();
        let here = place.at(folder, &[&file]);
        let kept = format!("{core}{version}{word}");
        if self.words.is_empty()
            || self.is_the_module(core)
            || self.beside.sibling && opens(core, &self.words)
        {
            return Answer::new(kept, here);
        }

        let mut right = format!("{}{version}{word}", self.first);
        if self.taken(&right) {
            let first = if opens(core, &self.words) {
                ""
            } else {
                &self.first
            };
            right = format!("{first}{core}{version}{word}");
        }
        if self.said {
            if let Some(outer) = place.outer(core) {
                return Answer::new(kept, outer.at(folder, &[&file])).or(Some((right, here)));
            }
            let singular_of_its_module = self
                .words
                .iter()
                .flat_map(|word| readings(word))
                .any(|word| norm(&word) == norm(core));
            if !singular_of_its_module && names_a_module(core) {
                let own = place.of_its_own(core).at(folder, &[&file]);
                return Answer::new(right, here).or_its_own_module(kept, own);
            }
        }
        Answer::new(right, here)
    }

    /// The name a struct nested in a module's config takes, `None` for any other type: the
    /// module's singular then its word, its edge's kept, and `Options` behind it where that
    /// would say an edge or is taken in its file.
    fn nested(&self) -> Option<String> {
        if self.role != Role::Config || self.beside.decorated || self.core.is_empty() {
            return None;
        }
        let (module, core) = (self.words.first()?, self.core);
        let named_for = match self.place.says(core, self.role) {
            (rest, Some(edge), version) if Some(edge) == self.place.edge => {
                format!("{rest}{version}")
            }
            _ => core.to_owned(),
        };
        if self.is_the_module(&named_for) {
            return None;
        }
        let opened = self.words.iter().any(|word| opens(core, &readings(word)));
        let name = if opened {
            core.to_owned()
        } else {
            format!("{}{core}", pascal(&subject(module)))
        };
        let says_an_edge = self.place.says(&name, self.role).1.is_some();
        Some(if says_an_edge || self.taken(&name) {
            format!("{name}Options")
        } else {
            name
        })
    }

    /// A role several edges may hold: a module, a config, an indicator, a
    /// service, or a layer.
    fn own(self) -> Answer {
        if let Some(name) = self.nested() {
            return Answer::new(name, self.place.below.clone());
        }
        let (place, role, word) = (self.place, self.role, self.role.word());
        let layer = role.shape() == Shape::Layer;
        let mut core = self.core.to_owned();
        let mut infix = place
            .edge
            .map_or_default(|edge| edge.module_infix().to_owned());
        let (rest, said_edge, version) = place.says(self.core, role);
        match said_edge {
            Some(edge) if Some(edge) == place.edge => {
                if layer || self.words.is_empty() {
                    core = rest.to_owned();
                    infix.push_str(version);
                } else {
                    core = format!("{rest}{version}");
                }
            }
            Some(edge) if place.judged() && (self.said || opens(self.core, &self.words)) => {
                let alone = Beside {
                    taken: &[],
                    ..self.beside
                };
                let elsewhere = Place {
                    edge: Some(edge),
                    plural: place.plural.clone().filter(|_| place.in_plural_of(role)),
                    ..place.clone()
                };
                let there = home(
                    &format!("{rest}{}{version}{word}", edge.module_infix()),
                    role,
                    &elsewhere,
                    alone,
                );
                let here = home(&format!("{rest}{infix}{version}{word}"), role, place, alone).home;
                return Answer::new(there.home.name, there.home.path)
                    .or(Some((here.name, here.path)));
            }
            _ => {}
        }

        let mine = !core.is_empty() && self.is_the_module(&core);
        let in_role_file = place.at(place.edge, &[&role.file()]);
        let in_a_file_of_its_own = |core: &str| {
            let folder = role.plural().unwrap_or_default();
            place.at(place.edge, &[folder, &place.file_of(core)])
        };
        let first = &self.first;
        if layer {
            let lead = self.words.is_empty() || core.is_empty() || opens(&core, &self.words);
            if core.is_empty() {
                core.clone_from(first);
            }
            let name = format!("{core}{infix}{word}");
            if core.is_empty() || lead && !place.in_plural_of(role) {
                return Answer::new(name, in_role_file);
            }
            let here = format!("{first}{infix}{word}");
            let second = (!lead && !place.in_plural_of(role)).then_some((here, in_role_file));
            return Answer::new(name, in_a_file_of_its_own(&core)).or(second);
        }

        let name = format!("{core}{infix}{word}");
        if place.in_plural_of(role) && !core.is_empty() {
            return Answer::new(name, in_a_file_of_its_own(&core));
        }
        if self.words.is_empty() || mine {
            return Answer::new(name, in_role_file);
        }
        let right = format!("{first}{infix}{word}");
        let taken = right != self.name && self.taken(&right);
        let second = Some((right.clone(), in_role_file.clone()));
        if matches!(role, Role::Indicator | Role::Service)
            && let Some(outer) = place.outer(&core)
        {
            return Answer::new(name, outer.at(place.edge, &[&role.file()])).or(second);
        }
        if role == Role::Service && !core.is_empty() {
            return Answer::new(name, in_a_file_of_its_own(&core)).or(second);
        }
        if taken && !core.is_empty() {
            // A word no module takes goes behind this one's.
            if !names_a_module(&core) {
                core.insert_str(0, first);
            }
            let own = place.of_its_own(&core).at(place.edge, &[&role.file()]);
            return Answer::new(format!("{core}{infix}{word}"), own);
        }
        Answer::new(right, in_role_file)
    }

    /// What crosses a boundary keeps its name: its file alone is asked.
    fn payload(self) -> Answer {
        let (place, role) = (self.place, self.role);
        let edge = (role == Role::Input && !place.flat()).then_some(Transport::Graphql);
        let lead = self.words.is_empty() || self.core.is_empty() || opens(self.core, &self.words);
        let path = match role.plural() {
            Some(folder) if place.in_plural_of(role) || !lead => {
                place.at(edge, &[folder, &place.file_of(self.core)])
            }
            None if norm(&place.stem) == norm(self.name) || !lead => {
                place.at(None, &[&place.file_of(self.name)])
            }
            _ => place.at(edge, &[&role.file()]),
        };
        let core = if self.core.is_empty() {
            self.first.as_str()
        } else {
            self.core
        };
        Answer::new(format!("{core}{}", role.word()), path)
    }

    fn provider(self) -> Answer {
        let (place, word) = (self.place, self.role.word());
        if norm(&place.stem) == norm(self.name) {
            return Answer::new(self.name.to_owned(), place.below.clone());
        }
        let (rest, said, version) = place.says(self.core, self.role);
        let mut infix = place
            .edge
            .map_or_default(|edge| edge.module_infix().to_owned());
        let core = if said.is_some() && said == place.edge {
            infix.push_str(version);
            rest
        } else {
            self.core
        };
        let core = if core.is_empty() { &self.first } else { core };
        if !self.words.is_empty() && !opens(core, &self.words) {
            let whole = format!("{core}{word}");
            let path = place.at(place.edge, &[&format!("{}.rs", snake(&whole))]);
            return Answer::new(whole, path);
        }
        Answer::new(
            format!("{core}{infix}{word}"),
            place.at(place.edge, &[&self.role.file()]),
        )
    }
}

/// What `name` says wrong, given where it should stand: the first difference
/// in the order word, file, edge, module.
fn fact(name: &str, role: Role, place: &Place, mark: Option<&str>, home: &Home) -> Fact {
    let shown = match place.plural.as_ref().or(place.stray.as_ref()) {
        Some(folder) => format!("{folder}/{}.rs", place.stem),
        None => format!("{}.rs", place.stem),
    };
    if role == Role::ArgumentPipe {
        return if home.name == name {
            Fact::ArgumentPipeMisfiled { shown }
        } else {
            Fact::SaysPipe
        };
    }
    let Some(core) = name.strip_suffix(role.word()) else {
        return Fact::NotItsRole {
            mark: mark.unwrap_or_default().to_owned(),
            role: role.word(),
        };
    };
    let shape = role.shape();
    let noun = role.noun();
    let host = matches!(shape, Shape::Host(_));
    let mut core = if host {
        place.versioned(core, role).0
    } else {
        core
    };
    let named_whole =
        (shape == Shape::Provider || role == Role::Event) && norm(&place.stem) == norm(name);
    let its_file = place.stem == role.stem() && place.plural.is_none()
        || place.in_plural_of(role)
        || named_whole;
    if place.stray.is_some() || !its_file {
        return Fact::Misfiled { shown };
    }
    let moves = home.path != place.below;
    if role == Role::Config && mark.is_none() && !moves && !home.name.ends_with(role.word()) {
        return Fact::NestedConfig;
    }

    let (rest, said, _) = place.says(core, role);
    let its_edge = match shape {
        Shape::Host(edge) => Some(edge),
        Shape::Input => Some(Transport::Graphql),
        _ => None,
    };
    if let Some(edge) = its_edge {
        let under_it = home
            .path
            .rsplit('/')
            .skip(1)
            .any(|folder| folder == edge.folder());
        if place.edge != Some(edge) && under_it {
            return Fact::AnotherEdge {
                stands: place.edge.map(Transport::folder),
                edge: edge.folder(),
                noun,
            };
        }
        if host && said == Some(edge) {
            return Fact::EdgeTwice {
                edge: edge.folder(),
                noun,
            };
        }
    }
    if let Some(edge) = place.edge.filter(|_| shape == Shape::Payload) {
        return Fact::NotAtThePort {
            edge: edge.folder(),
            noun,
        };
    }
    let words = place.words(role);
    if matches!(shape, Shape::Stem | Shape::Service | Shape::Layer)
        || shape == Shape::Provider && (home.name != name || opens(core, &words))
    {
        if let Some(edge) = place.edge
            && said != Some(edge)
            && !(said.is_some() && place.judged())
        {
            return Fact::EdgeUnsaid {
                edge: edge.folder(),
                noun,
            };
        }
        if let Some(edge) = said {
            if place.edge == Some(edge) {
                core = rest;
            } else if place.judged() && shape != Shape::Provider {
                return Fact::EdgeElsewhere {
                    word: edge.module_infix(),
                    edge: edge.folder(),
                };
            }
        }
    }
    if place.in_plural_of(role) && norm(&place.stem) != norm(core) {
        return Fact::RepeatsItsFolder { shown };
    }

    let named_for_its_module = opens(core, &words);
    if named_for_its_module && host {
        return Fact::MoreThanItsModule { alone: true, moves };
    }
    if named_for_its_module && matches!(shape, Shape::Stem | Shape::Service) {
        return Fact::MoreThanItsModule {
            alone: false,
            moves,
        };
    }
    let outer =
        (host || matches!(role, Role::Service | Role::Indicator)) && place.outer(core).is_some();
    Fact::NotItsModule {
        word: words.first().map_or_default(|word| pascal(word)),
        moves: moves && !outer,
    }
}

/// Judge every type of one file, the source of `module`, in source order, then the file
/// itself where none was refused.
pub(super) fn judge(place: &Place, source: &Source, module: &[String]) -> Vec<Breach> {
    let slot = place.slot();
    let in_host = place.plural.is_none() && matches!(slot, Some(Role::Host(_)));
    let ends_in = |name: &str, role: Role| {
        name.strip_suffix(role.word())
            .is_some_and(|core| !core.is_empty())
    };
    let held: Vec<(&str, Role, Option<&str>)> = source
        .types
        .iter()
        .filter_map(|Declared { name, evidence }| {
            let name = name.as_str();
            let layers = || {
                evidence
                    .iter()
                    .filter(|given| given.role != Role::ArgumentPipe)
            };
            let given = layers()
                .find(|given| name.ends_with(given.role.word()))
                .or_else(|| layers().next())
                .or_else(|| evidence.first());
            if let Some(Evidence { role, mark }) = given {
                return Some((name, *role, Some(mark.as_str())));
            }
            slot.filter(|role| ends_in(name, *role))
                .or_else(|| {
                    Role::PAYLOADS
                        .into_iter()
                        .find(|role| in_host && ends_in(name, *role))
                })
                .map(|role| (name, role, None))
        })
        .collect();

    let declared: Vec<&str> = source.types.iter().map(|ty| ty.name.as_str()).collect();
    let mut taken: Vec<String> = declared.iter().map(|name| (*name).to_owned()).collect();
    let imported = |home: &Home| {
        let path = source.imported.get(&home.name)?;
        (home.path == place.below).then(|| Holder::Import(in_full(path, module)))
    };

    // A name is given once a file: every first remedy before any second.
    let mut breaches = Vec::new();
    for &(name, role, mark) in &held {
        let beside = Beside {
            taken: &taken,
            sibling: held
                .iter()
                .any(|&(other, held_as, ..)| held_as == role && other != name),
            decorated: mark.is_some(),
        };
        let Answer { mut home, second } = home(name, role, place, beside);
        if home.name == name && home.path == place.below {
            continue;
        }
        if home.name != name {
            home.holder = if taken.contains(&home.name) {
                Some(Holder::Type)
            } else {
                imported(&home)
            };
            taken.push(home.name.clone());
        }
        breaches.push(Breach::Name {
            name: name.to_owned(),
            below: place.below.clone(),
            fact: fact(name, role, place, mark, &home),
            home,
            second: second.map(Box::new),
        });
    }
    for breach in &mut breaches {
        let Breach::Name { name, second, .. } = breach else {
            continue;
        };
        let given = |home: &Home| home.name != *name && taken.contains(&home.name);
        second.take_if(|second| given(&second.home));
        if let Some(second) = second {
            second.home.holder = imported(&second.home);
            taken.push(second.home.name.clone());
        }
    }

    if breaches.is_empty()
        && place.plural.is_none()
        && let Some(role) = vacancy(place, &declared, source.exports_fn)
    {
        breaches.push(Breach::Vacant {
            role,
            declared: declared.into_iter().map(str::to_owned).collect(),
        });
    }
    breaches
}

/// The word the file's role gives, where it declares types and none ends in
/// it. A host's file may hold the trait a host implements, `ControllerHost`, and a custom
/// provider's be a function's namespace.
fn vacancy(place: &Place, declared: &[&str], exports_fn: bool) -> Option<&'static str> {
    let role = Role::of_stem(&place.stem);
    let word = if place.stem == "error" {
        "Error"
    } else {
        role?.word()
    };
    let a_namespace = exports_fn && role.is_some_and(|role| role.shape() == Shape::Provider);
    let is_a_host = matches!(role, Some(Role::Host(_)));
    let of_its_role =
        |name: &&str| name.ends_with(word) || is_a_host && name.strip_suffix("Host") == Some(word);
    (!declared.is_empty() && !a_namespace && !declared.iter().any(of_its_role)).then_some(word)
}

#[cfg(test)]
mod tests {
    use nest_rs_codegen::__private::pair::{ALL, PairKind};

    use super::*;
    use crate::lint::evidence::paired;
    use crate::naming::reserved_category;

    /// The lint finds a host by the word its decorator is written with: one a
    /// pair renames is found here, before the lint goes blind to an edge.
    #[test]
    fn every_pair_gives_its_host_a_role() {
        let given: Vec<Option<Role>> = ALL
            .iter()
            .filter(|pair| !matches!(pair.kind(), PairKind::Hooks))
            .map(|pair| {
                let decorator = if pair.on_a_provider() {
                    pair.operations()
                } else {
                    pair.host()
                };
                paired(decorator.trim_matches(['#', '[', ']']))
            })
            .collect();
        for role in Transport::ALL
            .map(Role::Host)
            .into_iter()
            .chain([Role::Indicator])
        {
            assert!(given.contains(&Some(role)), "no pair gives {role:?}");
        }
        assert!(!given.contains(&None), "a pair gives no role: {given:?}");
    }

    #[test]
    fn a_plural_is_read_in_every_singular_it_may_spell() {
        for (folder, word) in [
            ("posts", "post"),
            ("categories", "category"),
            ("movies", "movie"),
            ("boxes", "box"),
            ("dishes", "dish"),
            ("courses", "course"),
            ("licenses", "license"),
            ("houses", "house"),
            ("purchases", "purchase"),
            ("databases", "database"),
            ("caches", "cache"),
            ("statuses", "status"),
            ("sizes", "size"),
            ("quizzes", "quiz"),
            ("buses", "bus"),
            ("heroes", "hero"),
            ("shoes", "shoe"),
            ("shelves", "shelf"),
            ("knives", "knife"),
            ("archives", "archive"),
            ("analyses", "analysis"),
            ("order_people", "order_person"),
            ("children", "child"),
            ("indices", "index"),
            ("address", "address"),
        ] {
            assert!(
                readings(folder).iter().any(|read| read == word),
                "`{folder}`: {:?}",
                readings(folder)
            );
        }
        assert!(!readings("names").contains(&"nam".to_owned()));
    }

    /// A module named for a role would make its folder read as that role's:
    /// the rules reserve each word a file or a folder is judged by, but for the
    /// custom providers', which a domain may own (`stores/`, `clients/`).
    #[test]
    fn every_role_the_lint_reads_is_a_word_the_rules_reserve() {
        for role in Role::ALL {
            let stem = role.stem();
            if role.shape() == Shape::Provider {
                assert_eq!(reserved_category(&stem), None, "`{stem}`");
                continue;
            }
            assert!(
                matches!(reserved_category(&stem), Some("roles" | "singulars")),
                "`{stem}`"
            );
            if let Some(folder) = role.plural() {
                assert_eq!(reserved_category(folder), Some("plurals"), "`{folder}`");
            }
        }
    }
}
