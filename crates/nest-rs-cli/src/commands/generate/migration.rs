//! `nestrs g migration <name>` — a SeaORM migration file, registered in **both**
//! `crates/migrations/src/lib.rs` (the `mod` line) and `migrator.rs` (the
//! `MigratorTrait` vec). `migrator.rs` is regenerated from the module list so
//! the two registrations can never drift. A `create_<table>` migration over a
//! table an entity declares creates the columns its `Model` does; a name
//! registered already, or a table a registered `create_` migration creates, is
//! refused, the next change to a table taking a name of its own.
//!
//! The `nestrs_` prefix is the framework's: `g migration nestrs_outbox` and
//! `g migration nestrs_schedule_claims` each register a migration `nest_rs`
//! ships ([`FRAMEWORK`]) — one `migrator.rs` entry, no file — and regenerating
//! `migrator.rs` keeps every such entry it lists. Any other name or table under
//! it is refused, here and in `g resource` and `g entity` ([`refuse_reserved`]).

use std::path::{Path, PathBuf};

use super::cargo::{Dep, OUTBOX, SCHEDULE_CLAIMS, ensure_workspace_deps, migrations_deps};
use super::draft::{self, Answers};
use super::squash::squash;
use super::support::{finish, list_dir};
use super::taken_back::take_back;
use crate::column::{ModelColumns, Table, read_model, table_name};
use crate::commands::resolve_start;
use crate::context::{Context, NestrsWorkspace};
use crate::error::{CliError, CliResult, FileAction, read_if_exists};
use crate::migration_list::MigrationList;
use crate::naming::Names;
use crate::scaffold::{Renderer, Scaffold, Transform, ensure_decl, rel};
use crate::templates::{migration, workspace};

pub(crate) struct MigrationOptions {
    /// None where the list is only checked.
    pub name: Option<String>,
    pub path: Option<PathBuf>,
    pub dry_run: bool,
    pub answers: Answers,
    /// Write a file to fill by hand.
    pub empty: bool,
    /// Write one file in place of them all.
    pub squash: bool,
    /// Take back the one of that name, and each one after it.
    pub remove: bool,
}

impl MigrationOptions {
    /// Whether it asks nothing of a list of SQL files alone.
    fn is_plain(&self) -> bool {
        !self.empty && !self.squash && !self.remove && self.answers.are_none()
    }
}

/// The prefix of the framework's tables and of the names `g migration`
/// registers them under; no migration, resource or entity of the app's takes
/// it.
const RESERVED_PREFIX: &str = "nestrs_";

/// Refuse `name` when it, or the `table` it writes, takes the
/// [`RESERVED_PREFIX`], naming the framework's migrations `g migration`
/// registers under it.
pub(crate) fn refuse_reserved(name: &str, table: &str) -> CliResult<()> {
    if !name.starts_with(RESERVED_PREFIX) && !table.starts_with(RESERVED_PREFIX) {
        return Ok(());
    }
    Err(CliError::ReservedPrefix {
        name: name.to_string(),
        accepted: FRAMEWORK
            .iter()
            .map(|known| format!("`{}`", known.name))
            .collect::<Vec<_>>()
            .join(", "),
    })
}

/// A migration `nest_rs` ships: registered in an app's migrator under its
/// reserved name, written in no file of the app's.
pub(crate) struct FrameworkMigration {
    /// The name `g migration` registers it under.
    name: &'static str,
    /// Its `MigrationName`, which places it among the app's by date.
    version: &'static str,
    /// The type the migrator boxes, by its path through the umbrella.
    path: &'static str,
    /// The umbrella features that compile [`path`](Self::path).
    dep: &'static Dep,
}

impl FrameworkMigration {
    /// The name `g migration` registers it under.
    pub(crate) fn name(&self) -> &'static str {
        self.name
    }

    /// Whether `migrator` lists it, by its type's own name: by path or imported.
    fn listed_in(&self, migrator: &str) -> bool {
        migrator.contains(self.path.rsplit("::").next().unwrap_or(self.path))
    }
}

/// The outbox's table, where a job pushed inside a transaction waits for its
/// commit.
pub(crate) const OUTBOX_MIGRATION: FrameworkMigration = FrameworkMigration {
    name: "nestrs_outbox",
    version: "m20261009_000001_nestrs_outbox",
    path: "nest_rs::seaorm::queue::OutboxMigration",
    dep: &OUTBOX,
};

/// The occurrence lock's table, where a job declared `replicas = "one"` claims
/// each occurrence in Postgres.
pub(crate) const SCHEDULE_CLAIMS_MIGRATION: FrameworkMigration = FrameworkMigration {
    name: "nestrs_schedule_claims",
    version: "m20261205_000001_nestrs_schedule_claims",
    path: "nest_rs::seaorm::ScheduleClaimsMigration",
    dep: &SCHEDULE_CLAIMS,
};

/// Every migration the framework ships.
const FRAMEWORK: &[FrameworkMigration] = &[OUTBOX_MIGRATION, SCHEDULE_CLAIMS_MIGRATION];

/// What a migrator registers: the app's migration modules, and the framework's
/// migrations listed beside them.
#[derive(Default)]
pub(crate) struct Registered {
    mods: Vec<String>,
    framework: Vec<&'static FrameworkMigration>,
}

impl Registered {
    /// The app's modules `lib.rs` declares, and the framework's migrations
    /// `migrator` lists.
    fn read(lib: &str, migrator: &str) -> Self {
        Self {
            mods: read_migration_mods(lib),
            framework: FRAMEWORK
                .iter()
                .filter(|known| known.listed_in(migrator))
                .collect(),
        }
    }

    /// Every entry of `migrations()`, in the order the dates give: a module's
    /// path, or a framework migration's type.
    fn entries(&self) -> Vec<String> {
        let mut entries: Vec<(&str, String)> = self
            .mods
            .iter()
            .map(|m| (m.as_str(), format!("{m}::Migration")))
            .chain(
                self.framework
                    .iter()
                    .map(|f| (f.version, f.path.to_string())),
            )
            .collect();
        entries.sort();
        entries.into_iter().map(|(_, entry)| entry).collect()
    }
}

/// Queue the `migrations` + `seed` crates `db.just` names in every recipe,
/// registering `registered` in both `lib.rs` and `migrator.rs` — nothing from
/// `nestrs new`, the first migration from `g migration` on a workspace that
/// predates the crates; `lints` says whether that workspace declares the lints
/// their manifests inherit.
pub(crate) fn queue_db_crates(s: &mut Scaffold, root: &Path, registered: &Registered, lints: bool) {
    let manifest = |template: &str| {
        let mut manifest = template.to_owned();
        if lints {
            manifest.push_str(workspace::INHERITED_LINTS);
        }
        manifest
    };
    s.create(
        root.join("crates/migrations/Cargo.toml"),
        manifest(migration::CRATE_CARGO),
    );
    s.create(
        root.join("crates/migrations/clippy.toml"),
        migration::CRATE_CLIPPY.to_string(),
    );
    s.create(
        root.join("crates/migrations/src/lib.rs"),
        render_lib(&registered.mods),
    );
    s.create(
        root.join("crates/migrations/src/migrator.rs"),
        render_migrator(registered),
    );
    s.create(
        root.join("crates/migrations/src/bin/migrate.rs"),
        migration::CRATE_BIN.to_string(),
    );
    s.create(
        root.join("crates/seed/Cargo.toml"),
        manifest(migration::SEED_CARGO),
    );
    s.create(
        root.join("crates/seed/src/main.rs"),
        migration::SEED_BIN.to_string(),
    );
}

/// Queue `framework`'s entry in the migrator of a workspace that keeps one,
/// and the features compiling it into `deps` — the caller's one edit of the
/// root manifest, since a file takes one edit per scaffold. Answers whether
/// the workspace keeps a migrator.
pub(crate) fn queue_framework_entry(
    s: &mut Scaffold,
    ws: &NestrsWorkspace,
    framework: &'static FrameworkMigration,
    deps: &mut Vec<&'static Dep>,
) -> CliResult<bool> {
    let lib_path = ws.migrations_lib();
    if !lib_path.is_file() {
        return Ok(false);
    }
    let lib =
        std::fs::read_to_string(&lib_path).map_err(CliError::file(FileAction::Read, &lib_path))?;
    s.edit(ws.migrations_migrator(), regenerate(lib, Some(framework)));
    deps.push(framework.dep);
    Ok(true)
}

pub(crate) fn run(opts: MigrationOptions) -> CliResult<()> {
    let ctx = Context::detect(&resolve_start(opts.path.clone()))?;
    let ws = ctx.workspace.ok_or(CliError::NotNestrsWorkspace)?;

    let name = opts.name.as_deref();
    if let Some(name) = name
        && !opts.remove
    {
        crate::naming::validate_feature_name(name).map_err(CliError::InvalidFeatureName)?;
    }
    let lib = ws.migrations_lib();
    let source = read_if_exists(&lib)?.unwrap_or_default();
    let shown = lib.trim_prefix(&ws.root);
    let list = MigrationList::read(&source, shown)?;
    let name = match (name, list) {
        (None, Some(_)) => return draft::check(&ws),
        // Said as it was typed: it may be dated.
        (Some(name), Some(list)) if opts.remove => {
            return take_back(&ws, &list, name, opts.dry_run);
        }
        (Some(name), Some(list)) => {
            return in_sql(&ws, &list, &Names::parse(name).snake, &opts);
        }
        (Some(name), None) if opts.is_plain() => name,
        (_, None) => {
            return Err(CliError::NoMigrationList {
                path: shown.to_path_buf(),
            });
        }
    };
    let (names, subject) = (Names::parse(name), crate::naming::migration_subject(name));
    match framework_named(&names.snake, &subject.snake)? {
        Some(framework) => register(&ws, framework, opts.dry_run),
        None => generate(&ws, &names, &subject, opts.dry_run),
    }
}

/// Write `name` where the migrations are files of SQL, `list` naming them.
fn in_sql(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    opts: &MigrationOptions,
) -> CliResult<()> {
    if name.starts_with(RESERVED_PREFIX) {
        return Err(CliError::ReservedMigration(name.to_owned()));
    }
    if opts.squash {
        // Each name listed leaves with its file.
        return squash(ws, list, name, opts.dry_run);
    }
    if let Some(listed) = list.listed(name) {
        let path = ws.migrations_sql().join(format!("{listed}.sql"));
        return Err(CliError::MigrationExists {
            name: name.to_owned(),
            path: path.trim_prefix(&ws.root).to_path_buf(),
            or: format!(", or take that one back: nestrs g migration {name} --remove"),
        });
    }
    match opts.empty {
        true => draft::empty(ws, list, name, opts.dry_run),
        false => draft::draft(ws, list, name, &opts.answers, opts.dry_run),
    }
}

/// Write the app's migration `names`, about the table `subject`, and register
/// it in both files: the columns its entity declares for a `create_` one over
/// a table an entity declares, else the skeleton.
fn generate(ws: &NestrsWorkspace, names: &Names, subject: &Names, dry_run: bool) -> CliResult<()> {
    let table = subject.table();
    let entity = if created_table(&names.snake).is_some() {
        entity_declaring(ws, &table)?
    } else {
        Declared::Nowhere
    };
    let body = match &entity {
        Declared::Once { model, .. } => render_migration(subject, &model.table, false),
        Declared::Nowhere | Declared::Several(_) => {
            render_migration(subject, &Table::around(&[]), true)
        }
    };

    let mut s = Scaffold::new();
    let mut deps = Vec::new();
    let refuse = |repeated: Repeated| match repeated.table {
        Some(table) => CliError::TableMigrated {
            table,
            path: repeated.path,
        },
        None => CliError::MigrationExists {
            name: names.snake.clone(),
            path: repeated.path,
            or: String::new(),
        },
    };
    let stem = queue_migration(&mut s, ws, names, body, &mut deps, refuse)?;
    if !deps.is_empty() {
        s.edit_manifest(ws.root.join("Cargo.toml"), ensure_workspace_deps(deps));
    }

    finish(s, dry_run, &ws.root, &format!("migration `{stem}`"))?;
    print_next_steps(&stem, &table, &entity, &ws.root);
    Ok(())
}

/// The `create_table` migration over `subject`'s table, its columns those of
/// `table`; `skeleton` when no entity declared them, the rest left to fill.
pub(crate) fn render_migration(subject: &Names, table: &Table, skeleton: bool) -> String {
    Renderer::new(subject)
        .with(
            "note",
            if skeleton {
                migration::SKELETON_NOTE
            } else {
                ""
            },
        )
        .with("columns", table.builder(&subject.singular, skeleton))
        .with("variants", table.variants())
        .render(migration::MIGRATION)
}

/// A registered migration the one queued would repeat.
pub(crate) struct Repeated {
    /// Its file, relative to the workspace root.
    pub path: PathBuf,
    /// The table both create; `None` when only the name repeats.
    pub table: Option<String>,
}

/// The table a `create_<table>` migration creates — `create_posts`,
/// `create_post`, `create_posts_table` all create `post` — and `None` for any
/// other name, `create_index_on_posts` included.
fn created_table(name: &str) -> Option<String> {
    let rest = name.strip_prefix("create_")?;
    let rest = rest.trim_suffix("_table");
    let subject = crate::naming::migration_subject(name);
    (subject.snake == rest).then(|| subject.table())
}

/// The registered module `names` would repeat: one creating the same table,
/// for a `create_<table>` name, else one of the same name.
fn repeated<'a>(mods: &'a [String], names: &Names) -> Option<(&'a str, Option<String>)> {
    let table = created_table(&names.snake);
    mods.iter().find_map(|module| {
        let name = module.splitn(3, '_').nth(2)?;
        if table.is_some() && created_table(name) == table {
            Some((module.as_str(), table.clone()))
        } else {
            (name == names.snake).then_some((module.as_str(), None))
        }
    })
}

/// The registered migration `names` would repeat, if any: what `g migration`
/// refuses it for.
pub(crate) fn repeated_by(ws: &NestrsWorkspace, names: &Names) -> CliResult<Option<Repeated>> {
    let lib = read_if_exists(&ws.migrations_lib())?.unwrap_or_default();
    Ok(
        repeated(&read_migration_mods(&lib), names).map(|(taken, table)| {
            let path = ws.migrations_root().join(format!("{taken}.rs"));
            Repeated {
                path: path.trim_prefix(&ws.root).to_path_buf(),
                table,
            }
        }),
    )
}

/// Queue the app's migration `names` with its `body`: its file, and its
/// registration in `lib.rs` and `migrator.rs` — the crates themselves on a
/// workspace without them, whose root manifest gains `deps`, the caller's one
/// edit of it. A registered migration it would repeat is refused with what
/// `refuse` makes of it, the caller's remedy. Answers the migration's module
/// stem.
pub(crate) fn queue_migration(
    s: &mut Scaffold,
    ws: &NestrsWorkspace,
    names: &Names,
    body: String,
    deps: &mut Vec<&'static Dep>,
    refuse: impl FnOnce(Repeated) -> CliError,
) -> CliResult<String> {
    let lib_path = ws.migrations_lib();
    let bootstrapping = !lib_path.is_file();
    let lib = if bootstrapping {
        String::new()
    } else {
        std::fs::read_to_string(&lib_path).map_err(CliError::file(FileAction::Read, &lib_path))?
    };
    if let Some(taken) = repeated_by(ws, names)? {
        return Err(refuse(taken));
    }
    let mods = read_migration_mods(&lib);

    let date = chrono::Utc::now().format("%Y%m%d").to_string();
    let seq = next_seq(&mods, &format!("m{date}_"));
    let stem = format!("m{date}_{seq:06}_{}", names.snake);
    s.create(ws.migrations_root().join(format!("{stem}.rs")), body);
    if bootstrapping {
        // `create` writes are staged in memory, so an `edit` on a file this same
        // transaction creates would fail on disk: render into the created files.
        let registered = Registered {
            mods: vec![stem.clone()],
            ..Registered::default()
        };
        queue_db_crates(s, &ws.root, &registered, ws.lints);
        deps.extend(migrations_deps());
    } else {
        s.edit(lib_path, ensure_decl(&format!("mod {stem};")));
        s.edit(
            ws.migrations_migrator(),
            regenerate(format!("{lib}\nmod {stem};\n"), None),
        );
    }
    Ok(stem)
}

/// Which entity of the workspace's features declares a table.
enum Declared {
    Nowhere,
    /// One entity, by its file, and what its `Model` declares.
    Once {
        file: PathBuf,
        model: ModelColumns,
    },
    /// Several, by their files: none is read.
    Several(Vec<PathBuf>),
}

/// The entity declaring `table` among every feature's `entity.rs` and
/// `entities/*.rs`.
fn entity_declaring(ws: &NestrsWorkspace, table: &str) -> CliResult<Declared> {
    let mut found = Vec::new();
    for feature in list_dir(&ws.features_root())? {
        if !feature.is_dir() {
            continue;
        }
        let mut files = vec![feature.join("entity.rs")];
        let folder = feature.join("entities");
        if folder.is_dir() {
            files.extend(
                list_dir(&folder)?
                    .into_iter()
                    .filter(|f| f.extension().is_some_and(|e| e == "rs")),
            );
        }
        for file in files {
            if let Some(source) = read_if_exists(&file)?
                && table_name(&source).as_deref() == Some(table)
                && let Some(model) = read_model(
                    &syn::parse_file(&source).map_err(CliError::invalid_port_file(&file))?,
                )
            {
                found.push((file, model));
            }
        }
    }
    Ok(match found.len() {
        0 => Declared::Nowhere,
        1 => {
            let (file, model) = found.remove(0);
            Declared::Once { file, model }
        }
        _ => Declared::Several(found.into_iter().map(|(file, _)| file).collect()),
    })
}

/// Register the framework's migration `framework`: one `migrator.rs` entry,
/// and the features compiling it.
fn register(
    ws: &NestrsWorkspace,
    framework: &'static FrameworkMigration,
    dry_run: bool,
) -> CliResult<()> {
    let migrator = ws.migrations_migrator();
    if migrator.is_file() {
        let listed = std::fs::read_to_string(&migrator)
            .map_err(CliError::file(FileAction::Read, &migrator))?;
        if framework.listed_in(&listed) {
            println!(
                "`{}` is registered already: `migrator.rs` lists `{}`.",
                framework.name, framework.path
            );
            return Ok(());
        }
    }

    let mut s = Scaffold::new();
    let mut deps = Vec::new();
    if !queue_framework_entry(&mut s, ws, framework, &mut deps)? {
        let registered = Registered {
            framework: vec![framework],
            ..Registered::default()
        };
        queue_db_crates(&mut s, &ws.root, &registered, ws.lints);
        deps.extend(migrations_deps());
        deps.push(framework.dep);
    }
    s.edit_manifest(ws.root.join("Cargo.toml"), ensure_workspace_deps(deps));

    finish(
        s,
        dry_run,
        &ws.root,
        &format!("the framework's migration `{}`", framework.name),
    )?;
    println!();
    println!("Next steps:");
    println!(
        "  `{}` ships with the framework: `migrator.rs` lists it, and no file is yours.",
        framework.path
    );
    println!("  Apply it:  nestrs run db up");
    Ok(())
}

/// The framework migration a reserved `name` registers, `None` for an app's
/// own; refused when `name` or the `table` it writes takes the reserved prefix
/// for a migration the framework does not ship.
fn framework_named(name: &str, table: &str) -> CliResult<Option<&'static FrameworkMigration>> {
    if let Some(shipped) = FRAMEWORK.iter().find(|known| known.name == name) {
        return Ok(Some(shipped));
    }
    refuse_reserved(name, table)?;
    Ok(None)
}

/// Rewrite `migrator.rs` from `lib`'s module list, keeping the framework's
/// migrations it lists and adding `framework`; no change when `framework` is
/// listed already.
fn regenerate(lib: String, framework: Option<&'static FrameworkMigration>) -> Transform {
    Box::new(move |current: &str| {
        if framework.is_some_and(|f| f.listed_in(current)) {
            return Ok(None);
        }
        let mut registered = Registered::read(&lib, current);
        registered.framework.extend(framework);
        Ok(Some(render_migrator(&registered)))
    })
}

/// Migration module names (`m<date>_<seq>_<desc>`) declared in the crate's
/// `lib.rs`, excluding the `migrator` module itself, sorted and once each.
fn read_migration_mods(lib: &str) -> Vec<String> {
    let mut mods: Vec<String> = lib
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix("mod ")?.strip_suffix(';')?;
            (rest.starts_with('m') && rest != "migrator").then(|| rest.to_string())
        })
        .collect();
    mods.sort();
    mods.dedup();
    mods
}

/// Next 6-digit sequence for the day `prefix` opens a name with, one past the highest already used
/// that day (so same-day migrations stay ordered); `000000` when it's the first.
pub(super) fn next_seq(existing: &[String], prefix: &str) -> u32 {
    existing
        .iter()
        .filter_map(|m| m.strip_prefix(prefix))
        .filter_map(|rest| rest.split('_').next())
        .filter_map(|seq| seq.parse::<u32>().ok())
        .max()
        .map(|max| max + 1)
        .unwrap_or(0)
}

/// Render `lib.rs` from the sorted module list — the `mod` registry `g
/// migration` appends to and [`render_migrator`] reads back.
fn render_lib(mods: &[String]) -> String {
    let decls = mods
        .iter()
        .map(|m| format!("mod {m};\n"))
        .collect::<String>();
    format!(
        "{decls}mod migrator;\n\
         \n\
         pub use migrator::{{Migrator, migrate}};\n"
    )
}

/// Render `migrator.rs` from what it registers — the whole file, so the
/// `use super::{…}` import and the vec always match `lib.rs`.
fn render_migrator(registered: &Registered) -> String {
    let mods = &registered.mods;
    // An empty crate has nothing to import; `use super::{};` would not compile.
    let imports = if mods.is_empty() {
        String::new()
    } else {
        let list = mods
            .iter()
            .map(|m| format!("    {m},"))
            .collect::<Vec<_>>()
            .join("\n");
        format!("\nuse super::{{\n{list}\n}};\n")
    };
    let boxed = registered
        .entries()
        .iter()
        .map(|entry| format!("            Box::new({entry}),\n"))
        .collect::<String>();
    format!(
        "use nest_rs::seaorm::RepoError;\n\
         use sea_orm_migration::prelude::*;\n\
         {imports}\
         \n\
         pub struct Migrator;\n\
         \n\
         #[async_trait::async_trait]\n\
         impl MigratorTrait for Migrator {{\n\
         \x20   fn migrations() -> Vec<Box<dyn MigrationTrait>> {{\n\
         \x20       vec![\n{boxed}\
         \x20       ]\n\
         \x20   }}\n\
         }}\n\
         \n\
         pub async fn migrate(conn: &sea_orm::DatabaseConnection) -> Result<(), RepoError> {{\n\
         \x20   Migrator::up(conn, None).await.map_err(RepoError::from)\n\
         }}\n"
    )
}

fn print_next_steps(stem: &str, table: &str, entity: &Declared, root: &Path) {
    println!();
    println!("Next steps:");
    match entity {
        Declared::Once { file, model } => {
            println!(
                "  Its columns are the ones `{}` declares, in the builder and in the enum.",
                rel(file, root)
            );
            for field in &model.untyped {
                println!(
                    "  `{}` ({}) is no column the builder types: add it to the builder and the \
                     enum by hand.",
                    field.field, field.what
                );
            }
            println!("  Apply it:  nestrs run db up   (or `db reset` to re-seed).");
            return;
        }
        Declared::Several(files) => {
            let files: Vec<String> = files
                .iter()
                .map(|f| format!("`{}`", rel(f, root)))
                .collect();
            println!(
                "  Several entities declare `{table}` ({}): the builder reads none of them.",
                files.join(", ")
            );
        }
        Declared::Nowhere => {}
    }
    println!("  1. Fill in `crates/migrations/src/{stem}.rs` (columns).");
    println!("     Add each column to the builder AND as a variant of the identifier enum;");
    println!("     it writes the `{table}` table — rename the enum if your entity disagrees,");
    println!("     or swap the create-table body for an `alter_table` on an existing one.");
    println!("  2. Apply it:  nestrs run db up   (or `db reset` to re-seed).");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_migration_mods_and_skips_migrator() {
        let lib = "mod m20260101_000000_create_a;\nmod m20260102_000000_create_b;\nmod migrator;\n\npub use migrator::Migrator;";
        assert_eq!(
            read_migration_mods(lib),
            vec!["m20260101_000000_create_a", "m20260102_000000_create_b"]
        );
    }

    #[test]
    fn next_seq_increments_within_the_day() {
        let mods = vec![
            "m20260718_000000_a".to_string(),
            "m20260718_000001_b".to_string(),
            "m20260717_000000_c".to_string(),
        ];
        assert_eq!(next_seq(&mods, "m20260718_"), 2);
        assert_eq!(next_seq(&mods, "m20260719_"), 0);
    }

    #[test]
    fn the_skeleton_names_the_table_not_the_migration() {
        let rendered = render_migration(
            &crate::naming::migration_subject("create_widgets"),
            &Table::around(&[]),
            true,
        );

        assert!(
            rendered.contains("enum Widget {") && rendered.contains(".table(Widget::Table)"),
            "the enum and the table must be the entity's, not the migration's: {rendered}"
        );
        assert!(
            !rendered.contains("CreateWidgets"),
            "a migration name must never reach the DDL as an identifier: {rendered}"
        );
        assert!(
            !rendered.contains("{{"),
            "every placeholder is substituted: {rendered}"
        );
    }

    #[test]
    fn a_create_migration_names_the_table_it_creates_however_it_is_spelled() {
        for name in ["create_posts", "create_post", "create_posts_table"] {
            assert_eq!(created_table(name).as_deref(), Some("post"), "{name}");
        }
        for name in [
            "create_index_on_posts",
            "add_title_to_posts",
            "posts",
            "create",
        ] {
            assert_eq!(created_table(name), None, "{name}");
        }
    }

    #[test]
    fn a_migration_repeats_a_registered_one_by_its_table_or_its_name() {
        let mods = [
            "m20260101_000000_create_posts".to_owned(),
            "m20260101_000001_add_title_to_posts".to_owned(),
        ];
        let repeats = |name: &str| repeated(&mods, &Names::parse(name));

        for name in ["create_posts", "create_post", "create_posts_table"] {
            assert_eq!(
                repeats(name),
                Some(("m20260101_000000_create_posts", Some("post".to_owned()))),
                "{name}"
            );
        }
        assert_eq!(
            repeats("add_title_to_posts"),
            Some(("m20260101_000001_add_title_to_posts", None))
        );
        for name in [
            "create_index_on_posts",
            "create_comments",
            "add_body_to_posts",
        ] {
            assert_eq!(repeats(name), None, "{name}");
        }
    }

    #[test]
    fn regenerated_migrator_lists_every_module_once() {
        let out = render_migrator(&Registered {
            mods: vec!["m1_a".to_string(), "m2_b".to_string()],
            ..Registered::default()
        });
        assert!(out.contains("use super::{\n    m1_a,\n    m2_b,\n};"));
        assert!(out.contains("Box::new(m1_a::Migration),"));
        assert!(out.contains("Box::new(m2_b::Migration),"));
        assert!(out.contains("pub async fn migrate"));
    }

    /// The helper an app runs its migrations with says what the server refused as a
    /// `RepoError`, never as the `DbErr` whose message quotes the row.
    #[test]
    fn the_migrate_helper_answers_a_repo_error() {
        let out = render_migrator(&Registered::default());
        assert!(
            out.starts_with("use nest_rs::seaorm::RepoError;\n"),
            "{out}"
        );
        assert!(
            out.contains(
                "pub async fn migrate(conn: &sea_orm::DatabaseConnection) -> Result<(), RepoError> \
                 {\n    Migrator::up(conn, None).await.map_err(RepoError::from)\n}\n"
            ),
            "{out}"
        );
        assert!(!out.contains("anyhow"), "{out}");
    }

    /// The CLI places the framework's migration by the name the framework
    /// gives it.
    #[test]
    fn the_outbox_entry_is_the_framework_s_own_migration() {
        use sea_orm_migration::MigrationName;

        assert_eq!(
            OUTBOX_MIGRATION.version,
            nest_rs_seaorm::queue::OutboxMigration.name()
        );
    }

    /// The same for the occurrence lock's table.
    #[test]
    fn the_schedule_claims_entry_is_the_framework_s_own_migration() {
        use sea_orm_migration::MigrationName;

        assert_eq!(
            SCHEDULE_CLAIMS_MIGRATION.version,
            nest_rs_seaorm::ScheduleClaimsMigration.name()
        );
    }

    #[test]
    fn a_migrator_listing_the_framework_s_migration_by_its_type_keeps_it() {
        let lib = "mod m20260101_000000_a;\nmod migrator;\n";
        let migrator = "use nest_rs::seaorm::queue::OutboxMigration;\n\
                        vec![Box::new(m20260101_000000_a::Migration), Box::new(OutboxMigration)]";
        let registered = Registered::read(lib, migrator);
        assert_eq!(
            registered.entries(),
            [
                "m20260101_000000_a::Migration",
                "nest_rs::seaorm::queue::OutboxMigration"
            ]
        );
    }

    #[test]
    fn only_the_framework_takes_the_reserved_prefix() {
        assert!(matches!(
            framework_named("nestrs_outbox", "nestrs_outbox"),
            Ok(Some(framework)) if framework.version == OUTBOX_MIGRATION.version
        ));
        assert!(matches!(
            framework_named("create_widgets", "widgets"),
            Ok(None)
        ));
        for (name, table) in [
            ("nestrs_foo", "nestrs_foo"),
            ("create_nestrs_foo", "nestrs_foo"),
        ] {
            let Err(CliError::ReservedPrefix { accepted, .. }) = framework_named(name, table)
            else {
                panic!("`{name}` takes the reserved prefix");
            };
            assert_eq!(accepted, "`nestrs_outbox`, `nestrs_schedule_claims`");
        }
    }

    /// A resource or an entity never writes a framework table, the outbox's
    /// included: only `g migration` registers a shipped one.
    #[test]
    fn a_table_under_the_reserved_prefix_is_refused_whoever_writes_it() {
        assert!(refuse_reserved("widget", "widget").is_ok());
        for (name, table) in [
            ("nestrs_widget", "nestrs_widget"),
            ("nestrs_outbox", "nestrs_outbox"),
        ] {
            assert!(
                matches!(
                    refuse_reserved(name, table),
                    Err(CliError::ReservedPrefix { .. })
                ),
                "`{name}` writes the table `{table}`"
            );
        }
    }
}
