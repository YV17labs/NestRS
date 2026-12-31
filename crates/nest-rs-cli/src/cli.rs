use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::commands;
use crate::error::CliResult;
use crate::naming::{Names, Transport};

const PROJECT_TAGLINE: &str = "The Rust framework for modular, scalable backends.";

fn after_help() -> String {
    format!(
        "Documentation: {}\nRepository:    {}",
        crate::docs::url_of("cli"),
        crate::repository::HOME
    )
}

fn print_version() {
    println!("NestRS {}", env!("CARGO_PKG_VERSION"));
}

fn print_about() {
    print!("{}", about());
}

fn about() -> String {
    format!(
        "NestRS\n\
         Version:       {}\n\
         Tagline:       {PROJECT_TAGLINE}\n\
         Documentation: {}\n\
         Repository:    {}\n\
         License:       {}\n\
         Authors:       Yoann Vanitou\n",
        env!("CARGO_PKG_VERSION"),
        crate::docs::url_of("cli"),
        crate::repository::HOME,
        env!("CARGO_PKG_LICENSE"),
    )
}

#[derive(Parser, Debug)]
#[command(
    name = "nestrs",
    about = PROJECT_TAGLINE,
    long_about = "The Rust framework for modular, scalable backends — you write the \
                  business logic, it carries the rest.\n\n\
                  Scaffolds NestRS projects, features, transport adapters, and toolchain checks.",
    // `--version` / `-V` are intercepted in `main` so they print exactly what
    // `nestrs version` prints, rather than clap's `<bin> <ver>` rendering.
    disable_version_flag = true,
    after_help = after_help(),
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Create a new NestRS project or workspace app.
    ///
    /// Every layout ships the same `hello` module — a `#[public] GET /` that
    /// proves the project started. Layout is inferred from the directory tree:
    ///   new monorepo       nestrs new hello       → ./hello/ + apps/hello/
    ///   new workspace app  nestrs new blog        → apps/blog/ (next free port)
    #[command(verbatim_doc_comment)]
    New {
        /// Project name (kebab-case recommended, e.g. `hello` or `blog`).
        name: String,

        /// Parent directory (default: current directory).
        #[arg(long, short = 'o', default_value = ".")]
        output: PathBuf,

        /// Prefix every framework env var carries, instead of `NESTRS`
        /// (e.g. `ACME` ⇒ `ACME_ENV`, `ACME_HTTP__PORT`). Uppercase ASCII.
        /// Written into the Justfile, which sets it on the processes it
        /// starts; your deployment must set it too.
        #[arg(long, value_name = "PREFIX")]
        env_prefix: Option<String>,

        /// Run `cargo check` after scaffolding.
        #[arg(long)]
        check: bool,

        /// Print what would be written without touching the filesystem.
        #[arg(long)]
        dry_run: bool,
    },

    /// Verify toolchain and optional NestRS environment variables.
    Doctor {
        /// Project directory to inspect (default: current directory).
        #[arg(long, short = 'p')]
        path: Option<PathBuf>,
    },

    /// Check that every name leads to its file and no path climbs two levels.
    ///
    /// A controller, a guard, a module or a service is refused where its last
    /// word, its file, its edge or its first word is another's, and so is any
    /// file whose stem reaches nothing it declares. Each refusal prints the
    /// right name, or the right path below `src/`.
    ///
    /// A path climbing more than one level is refused with the `crate::` path to write.
    #[command(verbatim_doc_comment)]
    Lint {
        /// Project directory to inspect (default: current directory).
        #[arg(long, short = 'p')]
        path: Option<PathBuf>,
    },

    /// Print the CLI version.
    Version,

    /// Print NestRS metadata (tagline, docs, license, author).
    About,

    /// Report the project the current directory sits in.
    ///
    /// `about` is the framework; `info` is your tree — layout, root, apps,
    /// features, the framework version the manifests pin, the env prefix in
    /// force, and the toolchain. Outside a project it says so rather than
    /// failing.
    Info {
        /// Project directory to inspect (default: current directory).
        #[arg(long, short = 'p')]
        path: Option<PathBuf>,
    },

    /// Print the documentation this CLI ships, at the release the project builds.
    ///
    /// With no page it lists every page; with one it prints that page as the
    /// site's source wrote it (MDX):
    ///   nestrs docs
    ///   nestrs docs fundamentals/modules
    /// Inside a project it prints only on the release line this CLI was cut from,
    /// read off `Cargo.lock` (off `Cargo.toml` before a first build); on another it
    /// refuses, naming the CLI to install where one ships that line's docs.
    /// An upgrade guide (`upgrading`, `upgrading-<name>`) also prints in a project
    /// on an earlier line, the one it is written for.
    #[command(verbatim_doc_comment)]
    Docs {
        /// The page, by its path on nestrs.dev (e.g. `fundamentals/modules`); a link
        /// copied from another page, or the page's nestrs.dev URL with or without
        /// `https://`, works as written.
        page: Option<String>,

        /// Project directory to inspect (default: current directory).
        #[arg(long, short = 'p')]
        path: Option<PathBuf>,
    },

    /// Install the latest nestrs CLI from crates.io when a newer version exists.
    Update {
        /// Reinstall from `crates/nest-rs-cli` in the nestrs monorepo instead of crates.io.
        #[arg(long)]
        from_path: bool,

        /// Monorepo root when using `--from-path` (default: auto-discover).
        #[arg(long, requires = "from_path")]
        workspace: Option<PathBuf>,

        /// Reinstall even when already on the latest version (`cargo install --force`).
        #[arg(long, short = 'f')]
        force: bool,
    },

    /// Generate features, resources, and transport adapters (workspace only).
    #[command(subcommand, visible_aliases = ["g"])]
    Generate(GenerateCommand),

    /// Run a project task through `just` (bootstraps the dev toolchain on first use).
    ///
    /// Forwards the recipe and its arguments verbatim:
    ///   nestrs run dev      → just dev
    ///   nestrs run test     → just test
    ///   nestrs run db up    → just db up
    ///   nestrs run          → list available recipes
    #[command(verbatim_doc_comment)]
    Run {
        /// Skip the first-run toolchain bootstrap (CI / offline).
        #[arg(long)]
        no_bootstrap: bool,

        /// Recipe and arguments forwarded to `just` (omit to list recipes).
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

/// Shared positional + flags for every generator.
#[derive(Args, Debug)]
pub struct GenTarget {
    /// Name (e.g. `posts`).
    pub name: String,

    /// Workspace root or working directory (default: auto-discover from cwd).
    #[arg(long, short = 'p')]
    pub path: Option<PathBuf>,

    /// Print what would be written without touching the filesystem.
    #[arg(long)]
    pub dry_run: bool,
}

/// What a generator wiring its output into an app takes: [`GenTarget`]'s,
/// plus the app.
#[derive(Args, Debug)]
pub struct WiredTarget {
    /// Name (e.g. `posts`).
    pub name: String,

    /// Workspace root or working directory (default: auto-discover from cwd).
    #[arg(long, short = 'p')]
    pub path: Option<PathBuf>,

    /// App to wire it into (default: the app the working directory is in, else
    /// the workspace's only app).
    #[arg(long, value_name = "APP")]
    pub app: Option<String>,

    /// Print what would be written without touching the filesystem.
    #[arg(long)]
    pub dry_run: bool,
}

/// What `g resource` takes: [`WiredTarget`]'s, plus the columns its table
/// holds.
#[derive(Args, Debug)]
pub struct ResourceTarget {
    /// Name (e.g. `posts`).
    pub name: String,

    /// The table's columns beside its key and timestamps, each
    /// `<name>:<type>`, or `<name>:<type>:nullable` for one a row may leave
    /// empty; the type one of string, text, integer, bigint, float, boolean,
    /// uuid, date, datetime (default: `name:string`).
    #[arg(value_name = "COLUMN")]
    pub columns: Vec<String>,

    /// Workspace root or working directory (default: auto-discover from cwd).
    #[arg(long, short = 'p')]
    pub path: Option<PathBuf>,

    /// App to wire it into (default: the app the working directory is in, else
    /// the workspace's only app).
    #[arg(long, value_name = "APP")]
    pub app: Option<String>,

    /// Print what would be written without touching the filesystem.
    #[arg(long)]
    pub dry_run: bool,
}

/// `g entity` takes a two-part target: the feature it joins, and — when the
/// feature's own singular is not the entity's name — the entity itself. A
/// struct of its own rather than [`GenTarget`] so `--help` spells that grammar
/// at the positional, where the reader is looking.
#[derive(Args, Debug)]
pub struct EntityTarget {
    /// Feature the entity joins, optionally with its own name:
    /// `posts` (⇒ `Post`) or `posts/comment` (⇒ `Comment`).
    pub target: String,

    /// Workspace root or working directory (default: auto-discover from cwd).
    #[arg(long, short = 'p')]
    pub path: Option<PathBuf>,

    /// Print what would be written without touching the filesystem.
    #[arg(long)]
    pub dry_run: bool,
}

/// What `g migration` takes: [`GenTarget`]'s, plus what a draft of a list of SQL files asks.
#[derive(Args, Debug)]
pub struct MigrationTarget {
    /// Name (e.g. `create_posts`).
    #[arg(required_unless_present = "check")]
    pub name: Option<String>,

    /// Workspace root or working directory (default: auto-discover from cwd).
    #[arg(long, short = 'p')]
    pub path: Option<PathBuf>,

    /// Print what would be written without touching the filesystem.
    #[arg(long)]
    pub dry_run: bool,

    /// What no entity says any more is what one says now: `post.title=heading`.
    #[arg(long, value_name = "OLD=NEW", hide = true)]
    pub rename: Vec<String>,

    /// An entity's table that is missing is a new one, and none that stands: `badge`.
    #[arg(long, value_name = "TABLE", hide = true)]
    pub new: Vec<String>,

    /// What no entity says any more stays: `post.title`.
    #[arg(long, value_name = "WHAT", hide = true)]
    pub keep: Vec<String>,

    /// What no entity says any more leaves, with what it holds: `post.title`.
    #[arg(long, value_name = "WHAT", hide = true)]
    pub drop: Vec<String>,

    /// A type takes the order its labels have in the enum: `post_status`.
    #[arg(long, value_name = "WHAT", hide = true)]
    pub reorder: Vec<String>,

    /// Write one file to fill by hand, drafting nothing.
    #[arg(long, hide = true, conflicts_with_all = ["rename", "new", "keep", "drop", "reorder"])]
    pub empty: bool,

    /// Write one file in place of every migration listed, or of those SeaORM applied.
    #[arg(long, hide = true, conflicts_with_all = ["rename", "new", "keep", "drop", "reorder", "empty"])]
    pub squash: bool,

    /// Take back the migration of that name and each one listed after it, where the database of
    /// development holds none of them.
    #[arg(long, hide = true, conflicts_with_all = ["rename", "new", "keep", "drop", "reorder", "empty", "squash"])]
    pub remove: bool,

    /// Print what a draft would be, and exit with 1 where a migration is missing.
    #[arg(long, hide = true, conflicts_with_all = ["name", "dry_run", "rename", "new", "keep", "drop", "reorder", "empty", "squash", "remove"])]
    pub check: bool,
}

/// `g mail` takes the feature a mail joins and the mail's own name, or `--layout` in their place.
#[derive(Args, Debug)]
pub struct MailTarget {
    /// Feature the mail joins and its name: `posts/post_published` (⇒ `PostPublishedMail`).
    #[arg(required_unless_present = "layout")]
    pub target: Option<String>,

    /// Write what stands around every mail, `src/mails/layout.html`, to be changed.
    #[arg(long, conflicts_with = "target")]
    pub layout: bool,

    /// Workspace root or working directory (default: auto-discover from cwd).
    #[arg(long, short = 'p')]
    pub path: Option<PathBuf>,

    /// Print what would be written without touching the filesystem.
    #[arg(long)]
    pub dry_run: bool,
}

/// `g auth` takes no name — a workspace has exactly one auth adapter.
#[derive(Args, Debug)]
pub struct AuthTarget {
    /// Workspace root or working directory (default: auto-discover from cwd).
    #[arg(long, short = 'p')]
    pub path: Option<PathBuf>,

    /// App to serve its token route (default: the app the working directory is
    /// in, else the workspace's only app).
    #[arg(long, value_name = "APP")]
    pub app: Option<String>,

    /// Print what would be written without touching the filesystem.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand, Debug)]
pub enum GenerateCommand {
    /// A transport-agnostic port (mod + module + service).
    Feature(GenTarget),
    /// A DB-backed CRUD slice (entity + CrudService + guarded HTTP adapter), its
    /// table's migration and its round trip.
    Resource(ResourceTarget),
    /// One `#[expose]` entity in an existing feature, without the CRUD slice.
    ///
    /// Placement follows the feature: its first entity is the lone `entity.rs`,
    /// and a feature already keeping several in `entities/` gets one more file
    /// there. The name after the slash is the entity's own — `g entity posts`
    /// writes `Post`, `g entity posts/comment` writes `Comment`.
    Entity(EntityTarget),
    /// A mail in an existing feature: its type, its HTML beside it, and a test that draws it.
    Mail(MailTarget),
    /// The app's authn/authz adapter (Claims, AuthnGuard, AuthzAbility, AuthzGuard).
    Auth(AuthTarget),
    /// A SeaORM migration, registered in both lib.rs and migrator.rs (`nestrs_outbox`,
    /// `nestrs_schedule_claims`: the framework's own, in migrator.rs alone).
    Migration(MigrationTarget),
    /// Add an HTTP controller adapter to an existing feature.
    Http(WiredTarget),
    /// Add a GraphQL resolver adapter to an existing feature.
    Graphql(WiredTarget),
    /// Add a WebSocket gateway adapter to an existing feature.
    Ws(WiredTarget),
    /// Add a queue processor adapter to an existing feature.
    Queue(WiredTarget),
    /// Add a scheduled-tasks adapter to an existing feature.
    Schedule(WiredTarget),
    /// Add an MCP tool adapter to an existing feature.
    Mcp(WiredTarget),
    /// Add an event listener adapter to an existing feature.
    Events(WiredTarget),
}

pub fn run(cli: Cli) -> CliResult<()> {
    dispatch(cli)?;
    // It did all it was asked, and a signal may have come meanwhile.
    crate::process::unless_stopped()?;
    crate::print::unless_refused()
}

fn dispatch(cli: Cli) -> CliResult<()> {
    match cli.command {
        Command::New {
            name,
            output,
            env_prefix,
            check,
            dry_run,
        } => {
            let names = Names::parse(&name);
            let opts = commands::NewOptions {
                name,
                output: output.clone(),
                env_prefix,
                dry_run,
            };
            commands::run_new(opts.clone())?;
            if check && !dry_run {
                run_check(&names, &output)?;
            }
            Ok(())
        }
        Command::Doctor { path } => {
            commands::run_doctor(commands::DoctorOptions { path })?;
            Ok(())
        }
        Command::Lint { path } => {
            commands::run_lint(commands::LintOptions { path })?;
            Ok(())
        }
        Command::Version => {
            print_version();
            Ok(())
        }
        Command::About => {
            print_about();
            Ok(())
        }
        Command::Info { path } => commands::run_info(commands::InfoOptions { path }),
        Command::Docs { page, path } => commands::run_docs(commands::DocsOptions { page, path }),
        Command::Update {
            from_path,
            workspace,
            force,
        } => commands::run_update(commands::UpdateOptions {
            from_path,
            path: workspace,
            force,
        }),
        Command::Generate(cmd) => run_generate(cmd),
        Command::Run { no_bootstrap, args } => {
            commands::run_task(commands::RunOptions { args, no_bootstrap })
        }
    }
}

fn run_generate(cmd: GenerateCommand) -> CliResult<()> {
    use GenerateCommand::*;
    match cmd {
        Feature(t) => commands::run_feature(commands::FeatureOptions {
            name: t.name,
            path: t.path,
            dry_run: t.dry_run,
        }),
        Resource(t) => commands::run_resource(commands::ResourceOptions {
            name: t.name,
            columns: t.columns,
            path: t.path,
            app: t.app,
            dry_run: t.dry_run,
        }),
        Entity(t) => commands::run_entity(commands::EntityOptions {
            target: t.target,
            path: t.path,
            dry_run: t.dry_run,
        }),
        Mail(t) => commands::run_mail(t.target.as_deref(), t.path, t.dry_run),
        Auth(t) => commands::run_auth(commands::AuthOptions {
            path: t.path,
            app: t.app,
            dry_run: t.dry_run,
        }),
        Migration(t) => commands::run_migration(commands::MigrationOptions {
            name: t.name,
            path: t.path,
            dry_run: t.dry_run,
            answers: commands::Answers {
                rename: t.rename,
                new: t.new,
                keep: t.keep,
                drop: t.drop,
                reorder: t.reorder,
            },
            empty: t.empty,
            squash: t.squash,
            remove: t.remove,
        }),
        Http(t) => adapter(Transport::Http, t),
        Graphql(t) => adapter(Transport::Graphql, t),
        Ws(t) => adapter(Transport::Ws, t),
        Queue(t) => adapter(Transport::Queue, t),
        Schedule(t) => adapter(Transport::Schedule, t),
        Mcp(t) => adapter(Transport::Mcp, t),
        Events(t) => adapter(Transport::Events, t),
    }
}

fn adapter(transport: Transport, t: WiredTarget) -> CliResult<()> {
    commands::run_adapter(
        transport,
        commands::AdapterOptions {
            name: t.name,
            path: t.path,
            app: t.app,
            dry_run: t.dry_run,
        },
    )
}

fn run_check(names: &Names, output: &std::path::Path) -> CliResult<()> {
    if let Some(ws) = crate::context::NestrsWorkspace::discover(output)? {
        let mut check = std::process::Command::new("cargo");
        check
            .args(["check", "-p", &names.kebab])
            .current_dir(&ws.root);
        let status = crate::process::run(&mut check, "cargo")?;
        if !status.success() {
            return Err(crate::error::CliError::Anyhow(anyhow::anyhow!(
                "cargo check -p {} failed",
                names.kebab
            )));
        }
    } else {
        commands::run_cargo_check(&output.join(&names.kebab))?;
    }
    println!("cargo check passed.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--help` is where a reader finds the column grammar: it names every
    /// type word the parser reads.
    #[test]
    fn the_resource_help_names_every_column_type() {
        use clap::CommandFactory;

        let mut cli = Cli::command();
        let help = cli
            .find_subcommand_mut("generate")
            .and_then(|generate| generate.find_subcommand_mut("resource"))
            .expect("g resource")
            .render_long_help()
            .to_string();
        for word in crate::column::type_words() {
            assert!(help.contains(word), "{word}: {help}");
        }
        assert!(help.contains(":nullable"), "{help}");
    }

    /// A binary outlives its line's turn at the site's bare routes, so the footer
    /// names the reference under the line it was cut from.
    #[test]
    fn the_help_footer_names_the_cli_reference_on_this_binary_s_line() {
        use clap::CommandFactory;

        let link = crate::docs::url_of("cli");
        assert!(
            link.ends_with(concat!("/", env!("CARGO_PKG_VERSION_MAJOR"), ".x/cli/")),
            "{link}"
        );
        assert!(
            crate::docs::pages().iter().any(|page| page.slug == "cli"),
            "no page is held under `cli`, the slug the footer links"
        );
        let footer = after_help();
        assert_eq!(
            footer,
            format!(
                "Documentation: {link}\nRepository:    {}",
                env!("CARGO_PKG_REPOSITORY")
            )
        );
        assert!(about().contains(&format!("\n{footer}\n")), "{}", about());
        let mut cli = Cli::command();
        for help in [
            cli.render_help().to_string(),
            cli.render_long_help().to_string(),
        ] {
            assert!(help.trim_end().ends_with(&footer), "{help}");
        }
    }

    /// What follows the host, to the end of its line, at each link to the site
    /// `text` writes off this binary's line (`docs::on_line`).
    fn links_off_the_line(text: &str) -> Vec<&str> {
        crate::docs::site_links(text)
            .into_iter()
            .filter(|rest| !crate::docs::on_line(rest))
            .map(|rest| rest.lines().next().unwrap_or_default())
            .collect()
    }

    /// The site's bare routes serve whichever major is the latest: no command's
    /// help, nor `about`, sends a reader there.
    #[test]
    fn no_help_nor_about_names_the_site_outside_this_binary_s_line() {
        use clap::CommandFactory;

        fn walk(command: &mut clap::Command, helps: &mut Vec<String>) {
            helps.push(command.render_long_help().to_string());
            for sub in command.get_subcommands_mut() {
                walk(sub, helps);
            }
        }

        let (site, host) = crate::docs::site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        let (shouted_site, shouted) = (site.to_ascii_uppercase(), host.to_ascii_uppercase());
        let line = concat!("/", env!("CARGO_PKG_VERSION_MAJOR"), ".x/");
        // Finding nothing reads exactly like finding nothing wrong.
        let control = format!(
            "Home: {site}\nSee {site}.\n{host}/cli/\nDocs: {site}{line}cli/\nits path on {host} (e.g. `x`)\nDocs: {shouted_site}{line}cli/\n{shouted}/api/\n[x](//{host})\n//{host}{line}cli/\nhttps://docs.{host}/cli/\n{site}post.example/\n[up]({site}{line}../cli/)\n{site}{line}%2e%2e/cli/\n{site}{line}cli\n({site}{line}cli/).\n{site}{line}cli/diagnostics/#docs,\n[docs](https://u@{host}:443/)\n{host}:443{line}cli/\n//u@{host}{line}cli/\nmail u@{host}, port {host}:443\n"
        );
        assert_eq!(
            links_off_the_line(&control),
            [
                String::new(),
                ".".to_owned(),
                "/cli/".to_owned(),
                "/api/".to_owned(),
                ")".to_owned(),
                format!("{line}../cli/)"),
                format!("{line}%2e%2e/cli/"),
                format!("{line}cli"),
                ":443/)".to_owned(),
                format!(":443{line}cli/"),
            ]
        );

        let mut helps = Vec::new();
        walk(&mut Cli::command(), &mut helps);
        assert!(
            helps.len() >= 20,
            "the walk rendered {} helps: it stopped descending",
            helps.len()
        );
        helps.push(about());
        assert!(
            helps.iter().any(|help| crate::docs::site_links(help)
                .iter()
                .any(|rest| crate::docs::on_line(rest))),
            "no help links the site under {line}"
        );
        let stray: Vec<&str> = helps
            .iter()
            .flat_map(|help| links_off_the_line(help))
            .collect();
        assert!(
            stray.is_empty(),
            "these links to the site are outside {line}: {stray:?}"
        );
    }
}
