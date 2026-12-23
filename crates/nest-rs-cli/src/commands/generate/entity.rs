//! `nestrs g entity <feature>[/<name>]` — one `#[expose]`d SeaORM entity in an
//! existing feature, without the `CrudService` and guarded controller that
//! `g resource` brings with it.
//!
//! The positional is the feature; the optional `/<name>` tail names the entity
//! when the feature's singular is not it (`g entity posts/comment` ⇒ `Comment`).
//! No entity yet ⇒ the lone `entity.rs`; an `entities` module its `mod.rs` declares ⇒
//! one more file in its folder, declared by its index, `entities/mod.rs` or
//! `entities.rs`. The layout and what else the port holds are read off its module tree
//! ([`Port`]), as an adapter reads them: a file no `mod` declares is none of it. A lone
//! `entity.rs` becoming the first of several moves into `entities/` in the same
//! transaction ([`Promotion`]), its paths rewritten — or the run is refused naming what it
//! cannot carry over with certainty. A port whose `#[capability]`, written by
//! `g graphql|mcp`, holds the entity's name has it retired in the same transaction, every
//! operation gated on it re-gated on the entity — or the run is refused naming the file
//! edited beyond what the generator wrote. A type the entity brings ([`entity::TYPES`]) that
//! the port already names from anywhere else refuses the run, naming the file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use syn::spanned::Spanned;

use super::adapter::{adapter_renderer, templates_for};
use super::cargo::{ensure_features_deps, ensure_workspace_deps, entity_deps};
use super::migration::{refuse_reserved, repeated_by};
use super::port::Port;
use super::promotion::Promotion;
use super::support::finish;
use crate::column::{self, Column, table_name};
use crate::commands::resolve_start;
use crate::context::{Context, NestrsWorkspace};
use crate::error::{CliError, CliResult, read_if_exists};
use crate::naming::{Names, Transport, is_module_stem, path_segment};
use crate::scaffold::{
    Renderer, Scaffold, Transform, ensure_decl, ensure_lines, rel, rustfmt_source, standing,
};
use crate::templates::{entity, feature};

pub(crate) struct EntityOptions {
    /// `<feature>` or `<feature>/<entity>`.
    pub target: String,
    pub path: Option<PathBuf>,
    pub dry_run: bool,
}

/// Where the entity file goes — decided by the feature, never by a flag.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Placement {
    /// `<feature>/entity.rs`: the feature owns no entity yet.
    Lone,
    /// `<feature>/entities/<stem>.rs`: the port declares `entities`.
    Folder,
    /// `<feature>/entities/<stem>.rs`, the lone `entity.rs` moved beside it as
    /// `entities/<moved>.rs`: the feature owned one, `re_exported` where the port's
    /// `mod.rs` re-exports it.
    Promote { moved: String, re_exported: bool },
}

/// The two names a target carries: the feature it joins, and the entity itself.
struct Target {
    feature: Names,
    entity: Names,
}

impl Target {
    fn parse(raw: &str) -> CliResult<Self> {
        let mut segments = raw.split('/');
        let feature = segments.next().unwrap_or_default();
        let entity = segments.next().unwrap_or(feature);
        if segments.next().is_some() {
            return Err(CliError::InvalidEntityTarget(raw.to_owned()));
        }
        // The shared validator rejects a path separator, so `..` or a nested path in
        // either half never reaches the filesystem.
        for segment in [feature, entity] {
            crate::naming::validate_feature_name(segment).map_err(CliError::InvalidFeatureName)?;
        }
        Ok(Self {
            feature: Names::parse(feature),
            entity: Names::parse(entity),
        })
    }

    /// The bare file name an entity takes inside `entities/` — snake singular,
    /// so `user_identities` lands as `user_identity.rs` beside `user.rs`.
    fn stem(&self) -> String {
        self.entity.table()
    }
}

/// What a next step would name a generator for, and the workspace holds already, so
/// that generator would refuse it.
struct Existing {
    /// Whether the feature has its `graphql/` adapter.
    graphql: bool,
    /// The registered migration creating the entity's table, relative to the
    /// workspace root.
    migration: Option<PathBuf>,
}

impl Existing {
    fn read(ws: &NestrsWorkspace, root: &Path, port: &Port, entity: &Names) -> CliResult<Self> {
        let edge = Transport::Graphql.folder();
        let create = Names::parse(&format!("create_{}", entity.snake));
        Ok(Self {
            graphql: root.join(edge).exists() || port.child(edge).is_some(),
            migration: repeated_by(ws, &create)?.map(|repeated| repeated.path),
        })
    }
}

pub(crate) fn run(opts: EntityOptions) -> CliResult<()> {
    let ctx = Context::detect(&resolve_start(opts.path))?;
    let ws = ctx.workspace.ok_or(CliError::NotNestrsWorkspace)?;

    let target = Target::parse(&opts.target)?;
    refuse_reserved(&target.entity.snake, &target.stem())?;
    if !ws.feature_exists(&target.feature.snake) {
        return Err(CliError::FeatureNotFound {
            name: target.feature.snake.clone(),
        });
    }

    let root = ws.feature_root(&target.feature.snake);
    let mut port = Port::read(&root, &target.feature)?;
    let placement = placement(&port, &root, &target.feature)?;
    if let Placement::Promote { moved, .. } = &placement
        && *moved == target.stem()
    {
        return Err(CliError::AlreadyExists(root.join("entity.rs")));
    }
    // An `entity` the port holds in a form this run cannot write is the scaffold's to
    // refuse, before anything else the port holds is asked for.
    let writes_lone = placement == Placement::Lone && port.child("entity").is_none();
    let retirement = if writes_lone && port.holds_capability(&target.entity.entity()) {
        let retirement = Retirement::read(&root, &ws.root, &port, &target.feature)?;
        port.retire_capability(&retirement.name);
        Some(retirement)
    } else {
        None
    };
    let stem = target.stem();
    // A lone entity's module is `entity`, whatever its table.
    if placement != Placement::Lone && !is_module_stem(&stem) {
        return Err(CliError::InvalidEntityName(stem));
    }
    let module = path_segment(&stem);

    let r = Renderer::new(&target.entity)
        .with("stem", module.clone())
        .with("columns", column::fields(&[Column::placeholder()]));
    // A type the port already names would win over the glob below, in silence.
    if writes_lone {
        for name in entity::TYPES.map(|name| r.render(name)) {
            if let Some(file) = port.holder(&[], &name) {
                return Err(CliError::PortTypeExists {
                    feature: target.feature.snake.clone(),
                    path: file.to_path_buf(),
                    name,
                });
            }
        }
    }
    let mut s = Scaffold::new();

    let mod_rs = root.join("mod.rs");
    let mut port_lines = Vec::new();

    let file = match &placement {
        Placement::Lone => {
            port_lines.push("mod entity;".to_owned());
            port_lines.push("pub use entity::*;".to_owned());
            root.join("entity.rs")
        }
        Placement::Promote { moved, .. } => {
            let index = format!("pub mod {};\npub mod {module};\n", path_segment(moved));
            s.create(root.join("entities/mod.rs"), index);
            root.join(format!("entities/{stem}.rs"))
        }
        Placement::Folder => {
            match port.index("entities") {
                Some(index) => s.edit(index, ensure_decl(&format!("pub mod {module};"))),
                None => s.create(root.join("entities/mod.rs"), r.render(entity::ENTITIES_MOD)),
            };
            port_lines.push("mod entities;".to_owned());
            // The module, not a glob: two entities re-exported flat would collide on
            // `Entity`, `Model` and `Column`.
            port_lines.push(format!("pub use entities::{module};"));
            root.join(format!("entities/{stem}.rs"))
        }
    };
    s.create(file, r.render(entity::ENTITY));
    match &placement {
        // The move folds the re-export into its own edit of `mod.rs`.
        Placement::Promote { moved, .. } => Promotion::new(&root, &target.feature.snake, moved)
            .queue(&mut s, vec![format!("pub use entities::{module};")])?,
        Placement::Lone | Placement::Folder => match &retirement {
            Some(retirement) => retirement.queue(&mut s, &root, mod_rs, port_lines),
            None => {
                s.edit(mod_rs, ensure_lines(port_lines));
            }
        },
    }

    let deps = entity_deps();
    s.edit_manifest(
        ws.root.join("Cargo.toml"),
        ensure_workspace_deps(deps.clone()),
    );
    s.edit_manifest(ws.features_cargo(), ensure_features_deps(deps));
    s.edit(
        ws.features_lib(),
        ensure_decl(&format!("pub mod {};", target.feature.snake)),
    );

    let existing = Existing::read(&ws, &root, &port, &target.entity)?;
    finish(
        s,
        opts.dry_run,
        &ws.root,
        &format!(
            "entity `{}` in `{}`",
            target.entity.entity(),
            target.feature.snake
        ),
    )?;
    print_next_steps(&target, &placement, &stem, retirement.as_ref(), &existing);
    Ok(())
}

/// The port's `#[capability]`, written by `g graphql|mcp` under the name the
/// entity takes, retired as it was written: the file and its two lines in
/// `mod.rs` go, and each operation gated on it is gated on the entity.
struct Retirement {
    /// The capability's name, the port's singular.
    name: String,
    /// `mod.rs`'s two lines declaring and re-exporting it.
    lines: [String; 2],
    /// Each handler gated on it, by its path, as it reads gated on the entity.
    regated: Vec<(PathBuf, String)>,
}

impl Retirement {
    /// What retiring `feature`'s capability takes, read off its `port` at `root`;
    /// refused, naming the file, when the capability, its lines in `mod.rs` or an
    /// edge gating operations on it is no longer what the generator wrote.
    fn read(root: &Path, ws_root: &Path, port: &Port, feature: &Names) -> CliResult<Self> {
        let name = feature.entity();
        let edited = |file: &Path| CliError::CapabilityEdited {
            feature: feature.snake.clone(),
            name: name.clone(),
            file: rel(file, ws_root),
        };

        let capability = root.join("capability.rs");
        let written = Renderer::new(feature).render(feature::CAPABILITY);
        let held = port.child("capability").unwrap_or(&capability);
        if held != capability || !as_generated(&capability, &written)? {
            return Err(edited(held));
        }
        let lines = [
            "mod capability;".to_owned(),
            format!("pub use capability::{name};"),
        ];
        let index = root.join("mod.rs");
        let source = read_if_exists(&index)?.unwrap_or_default();
        let starts = first_lines(&source).map_err(CliError::invalid_port_file(&index))?;
        if !lines.iter().all(|line| starts.contains_key(line.as_str())) {
            return Err(edited(&index));
        }

        let mut regated = Vec::new();
        for transport in [Transport::Graphql, Transport::Mcp] {
            let Some(held) = port.child(transport.folder()) else {
                continue;
            };
            let folder = root.join(transport.folder());
            let handler = folder.join(transport.handler_file());
            if held != folder.join("mod.rs") || !handler.is_file() {
                return Err(edited(held));
            }
            let (template, _) = templates_for(transport, false);
            let on_capability = adapter_renderer(feature, transport, false, false).render(template);
            if !as_generated(&handler, &on_capability)? {
                return Err(edited(&handler));
            }
            let on_entity = adapter_renderer(feature, transport, false, true).render(template);
            regated.push((handler, on_entity));
        }
        Ok(Self {
            name,
            lines,
            regated,
        })
    }

    /// Queue the retirement, `port_lines` joining `mod_rs` in its one edit.
    fn queue(&self, s: &mut Scaffold, root: &Path, mod_rs: PathBuf, port_lines: Vec<String>) {
        s.remove(root.join("capability.rs"));
        let retired = self.lines.clone();
        let declare = ensure_lines(port_lines);
        let index: Transform = Box::new(move |current: &str| {
            let declared = declare(current)?.unwrap_or_else(|| current.to_owned());
            without(&declared, &retired).map(Some)
        });
        s.edit(mod_rs, index);
        for (handler, on_entity) in &self.regated {
            let on_entity = on_entity.clone();
            s.edit(handler, Box::new(move |_| Ok(Some(on_entity.clone()))));
        }
    }
}

/// Each line an item of `source` starts on, with its index there, where nothing is said of it
/// right above: only another item, a blank line or the file's own attributes stand there. An
/// attribute or a doc comment starts its item and a comment belongs to none: left there, each
/// would pass to the next.
fn first_lines(source: &str) -> syn::Result<HashMap<&str, usize>> {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let file = syn::parse_file(source)?;
    let own = file.attrs.iter().map(|held| held.span().end().line);
    let ends: Vec<usize> = own
        .chain(file.items.iter().map(|item| item.span().end().line))
        .collect();
    // An item's index in `lines` is the number of the line above it.
    let starts = file.items.iter().map(|item| item.span().start().line - 1);
    Ok(starts
        .filter(|at| *at == 0 || lines[at - 1].is_empty() || ends.contains(at))
        .filter_map(|at| Some((*lines.get(at)?, at)))
        .collect())
}

/// `source` without `lines`, each taken out where an item of the file itself starts on it
/// ([`first_lines`]): the same words in an inline module or in a comment stay.
fn without(source: &str, lines: &[String]) -> syn::Result<String> {
    let starts = first_lines(source)?;
    let gone: Vec<usize> = lines
        .iter()
        .filter_map(|line| starts.get(line.as_str()).copied())
        .collect();
    Ok(source
        .split_inclusive('\n')
        .enumerate()
        .filter(|(at, _)| !gone.contains(at))
        .map(|(_, line)| line)
        .collect())
}

/// Whether `file` holds `written`, a template's rendering, as the generator
/// left it: formatted by rustfmt, or not when it could not run.
fn as_generated(file: &Path, written: &str) -> CliResult<bool> {
    let Some(on_disk) = read_if_exists(file)? else {
        return Ok(false);
    };
    Ok(on_disk == written || rustfmt_source(written).is_some_and(|formatted| on_disk == formatted))
}

/// Which layout the port's `mod.rs` declares, and whether its lone entity moves to make
/// room for a second. An index no `mod` declares is written as the run's own, which the
/// scaffold refuses by the file that stands.
fn placement(port: &Port, root: &Path, feature: &Names) -> CliResult<Placement> {
    let lone = root.join("entity.rs");
    // An `entities` no run can write into is refused by the line declaring it, which a
    // promotion would turn into a second `mod entities;`.
    let unwritable = port.declares("entities") && port.index("entities").is_none();
    if !unwritable && port.index("entity") == Some(lone.as_path()) {
        return Ok(Placement::Promote {
            // The existing entity's new file name, read from its own `table_name`: the
            // feature's singular is wrong once someone renamed it.
            moved: existing_stem(&lone)?.unwrap_or_else(|| feature.table()),
            re_exported: port.names_entity,
        });
    }
    if port.declares("entities") || standing(&root.join("entities/mod.rs")).is_some() {
        return Ok(Placement::Folder);
    }
    Ok(Placement::Lone)
}

/// The bare file name a lone `entity.rs` would take inside `entities/`, read
/// from the `#[sea_orm(table_name = "…")]` it already declares.
fn existing_stem(entity_rs: &Path) -> CliResult<Option<String>> {
    let Some(source) = read_if_exists(entity_rs)? else {
        return Ok(None);
    };
    Ok(table_name(&source))
}

fn print_next_steps(
    target: &Target,
    placement: &Placement,
    stem: &str,
    retirement: Option<&Retirement>,
    existing: &Existing,
) {
    let feature = &target.feature.snake;
    let (file, type_path) = match placement {
        Placement::Lone => (
            format!("crates/features/src/{feature}/entity.rs"),
            format!("crate::{feature}::Entity"),
        ),
        Placement::Folder | Placement::Promote { .. } => (
            format!("crates/features/src/{feature}/entities/{stem}.rs"),
            format!("crate::{feature}::{}::Entity", path_segment(stem)),
        ),
    };

    println!();
    if let Some(retirement) = retirement {
        let handlers: Vec<String> = retirement
            .regated
            .iter()
            .filter_map(|(handler, _)| {
                let edge = handler.parent()?.file_name()?.to_string_lossy();
                let file = handler.file_name()?.to_string_lossy();
                Some(format!("`{edge}/{file}`"))
            })
            .collect();
        println!(
            "`{name}` stood in for the entity in `{feature}/capability.rs`, which is retired: {}.",
            if handlers.is_empty() {
                "nothing was gated on it".to_owned()
            } else {
                format!(
                    "{} gate on `crate::{feature}::Entity` now",
                    handlers.join(" and ")
                )
            },
            name = retirement.name,
        );
        println!();
    }
    if let Placement::Promote { moved, re_exported } = placement {
        let named = if *re_exported {
            format!(": `crate::{feature}::Entity` still names it")
        } else {
            String::new()
        };
        println!(
            "`{feature}`'s first entity moved to `entities/{moved}.rs`, its paths rewritten{named}."
        );
        println!();
    }
    println!("Next steps:");
    match &existing.migration {
        Some(migration) => {
            println!("  1. Fill in `{file}` columns as the migration");
            println!(
                "     `{}` creates them: it is registered already.",
                migration.display()
            );
        }
        None => println!(
            "  1. Fill in `{file}` columns, then:  nestrs g migration create_{}",
            target.entity.snake
        ),
    }
    match placement {
        Placement::Lone => {
            let service = target.feature.service();
            println!("  2. Give it its service: `{service}` implementing `CrudService`, its");
            println!(
                "     `type Entity` this one. For GraphQL, the entity's `#[expose(...)]` then takes"
            );
            if existing.graphql {
                println!(
                    "     `graphql, service = crate::{feature}::{service}`: add it by hand, since the"
                );
                println!("     feature has its `graphql/` adapter already.");
            } else {
                println!("     `graphql, service = crate::{feature}::{service}`, which");
                println!(
                    "     `nestrs g graphql {feature}` writes, run once the service implements it."
                );
            }
        }
        Placement::Folder | Placement::Promote { .. } => {
            println!(
                "  2. Give it a service of its own: a `CrudService` owns exactly one entity, and"
            );
            println!(
                "     this feature's already owns another. For GraphQL its `#[expose]` names that"
            );
            println!("     service beside the flag: `graphql, service = …`.");
        }
    }
    println!();
    println!("  3. Grant the ability in `define`, in `crates/features/src/authz/ability.rs`, its");
    println!("     `_ab` parameter becoming `ab`, once something reads it — `Repo` filters every");
    println!("     read by the caller's ambient `Ability`:");
    println!();
    println!("       ab.can(nest_rs::authz::Action::Manage, {type_path});");
    if let Some(retirement) = retirement {
        println!();
        println!(
            "     A grant of `crate::{feature}::{}` there names a capability that is gone: grant",
            retirement.name
        );
        println!("     the entity in its place, which no generator does for you:");
        println!();
        println!("       ab.can(nest_rs::authz::Action::Read, {type_path});");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_target_names_the_entity_after_the_feature() {
        let target = Target::parse("posts").expect("valid");
        assert_eq!(target.feature.snake, "posts");
        assert_eq!(target.entity.entity(), "Post");
        assert_eq!(target.stem(), "post");
    }

    #[test]
    fn a_slash_names_the_entity_itself() {
        let target = Target::parse("posts/user-identities").expect("valid");
        assert_eq!(target.feature.snake, "posts");
        assert_eq!(target.entity.entity(), "UserIdentity");
        assert_eq!(target.stem(), "user_identity");
    }

    #[test]
    fn a_target_is_one_slash_at_most_and_never_a_path() {
        assert!(matches!(
            Target::parse("a/b/c"),
            Err(CliError::InvalidEntityTarget(_))
        ));
        assert!(matches!(
            Target::parse("../escape"),
            Err(CliError::InvalidFeatureName(_))
        ));
        assert!(matches!(
            Target::parse("posts/.."),
            Err(CliError::InvalidFeatureName(_))
        ));
        assert!(matches!(
            Target::parse("posts/"),
            Err(CliError::InvalidFeatureName(_))
        ));
    }

    #[test]
    fn a_line_is_its_item_s_alone_unless_something_is_said_of_it() {
        let alone = |source: &str| {
            let held = first_lines(source).expect("parses");
            held.contains_key("mod capability;")
        };
        for source in [
            "mod capability;\n",
            "\nmod capability;\n",
            "//! Posts.\nmod capability;\n",
            "#![allow(dead_code)]\nmod capability;\n",
            "mod audio; // The sound.\nmod capability;\n",
            "pub use audio::{\n    Track,\n};\nmod capability;\n",
            "// The port.\n\nmod capability;\n",
        ] {
            assert!(alone(source), "{source}");
        }
        for source in [
            "// The tool's.\nmod capability;\n",
            "/* The tool's. */\nmod capability;\n",
            "mod audio;\n/*\n * The tool's.\n */\nmod capability;\n",
            "/// The tool's.\nmod capability;\n",
            "#[cfg(unix)]\nmod capability;\n",
            "mod capability; // The tool's.\n",
        ] {
            assert!(!alone(source), "{source}");
        }
    }
}
