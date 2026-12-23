//! `nestrs g entity` — one entity in an existing feature: where it lands, what
//! it deliberately does not name, and the layout it refuses to make ambiguous.

use crate::harness::{
    files_under, migration_named, run_err, run_ok, write_fake_migrations_crate,
    write_fake_workspace,
};
use std::fs;
use std::process::Command;

/// A `g feature` port whose entities already live in `entities/` — the shape
/// `demo/crates/features/src/users/` carries, and the one a second entity joins.
fn write_feature_with_entities_folder(root: &std::path::Path, feature: &str) {
    run_ok(
        root,
        &["g", "feature", feature, "-p", root.to_str().unwrap()],
    );
    let dir = root.join("crates/features/src").join(feature);
    fs::create_dir_all(dir.join("entities")).unwrap();
    fs::write(dir.join("entities/mod.rs"), "pub mod post;\n").unwrap();
    fs::write(dir.join("entities/post.rs"), "// the first entity\n").unwrap();
    let mod_rs = fs::read_to_string(dir.join("mod.rs"))
        .unwrap()
        .replace("mod module;", "mod entities;\nmod module;")
        .replace(
            "pub use module::",
            "pub use entities::post::*;\npub use module::",
        );
    fs::write(dir.join("mod.rs"), mod_rs).unwrap();
}

/// The first two next steps `nestrs g entity` prints: the columns, then the service and
/// what GraphQL takes.
fn columns_and_service(printed: &str) -> &str {
    let (_, steps) = printed.split_once("\nNext steps:\n").unwrap();
    let (steps, _) = steps.split_once("\n\n  3. ").unwrap();
    steps
}

#[test]
fn generate_entity_writes_the_lone_entity_and_wires_the_port() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);

    run_ok(dir.path(), &["g", "entity", "posts", "-p", path]);

    let feature = dir.path().join("crates/features/src/posts");
    assert!(feature.join("entity.rs").is_file());
    assert!(!feature.join("entities").exists());

    let entity = fs::read_to_string(feature.join("entity.rs")).unwrap();
    assert!(entity.contains("#[expose("), "{entity}");
    assert!(entity.contains("name = \"Post\""), "{entity}");
    assert!(entity.contains("table_name = \"post\""), "{entity}");
    assert!(entity.contains("DeriveEntityModel"), "{entity}");

    let mod_rs = fs::read_to_string(feature.join("mod.rs")).unwrap();
    assert!(mod_rs.contains("mod entity;"), "{mod_rs}");
    assert!(mod_rs.contains("pub use entity::*;"), "{mod_rs}");

    // `seaorm` is the single feature behind `#[expose]`.
    let root_cargo = fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(features_cargo.contains("\"seaorm\""), "{features_cargo}");
    assert!(root_cargo.contains("\"seaorm\""), "{root_cargo}");
    assert!(root_cargo.contains("sea-orm"), "{root_cargo}");
    assert!(features_cargo.contains("sea-orm"), "{features_cargo}");
    assert!(
        !features_cargo.contains("serde") && !root_cargo.contains("serde"),
        "`#[expose]` writes the wire type's serde, so an entity derives none: \
         {root_cargo}\n{features_cargo}",
    );
    assert!(
        !features_cargo.contains("authz"),
        "an entity alone needs no authz feature: {features_cargo}",
    );
    assert!(
        !features_cargo.contains("\"http\"") && !root_cargo.contains("\"http\""),
        "an entity alone serves nothing over HTTP: {root_cargo}\n{features_cargo}",
    );
}

/// One entity's text, whichever generator writes it.
#[test]
fn generate_entity_writes_the_entity_generate_resource_writes() {
    let entity_after = |runs: &[&[&str]]| {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        for args in runs {
            run_ok(dir.path(), args);
        }
        fs::read_to_string(dir.path().join("crates/features/src/posts/entity.rs")).unwrap()
    };

    let by_resource = entity_after(&[&["g", "resource", "posts"]]);
    let by_entity = entity_after(&[&["g", "feature", "posts"], &["g", "entity", "posts"]]);

    assert_eq!(by_entity, by_resource);
    assert!(
        by_resource.contains("\n#[expose(name = \"Post\", soft_delete, timestamps)]\n"),
        "{by_resource}"
    );
}

/// `#[expose(service = …)]` is left out: the key goes beside `graphql`, and
/// `g graphql` writes both.
#[test]
fn generate_entity_names_no_service_it_could_not_name_truthfully() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);

    let stdout = run_ok(dir.path(), &["g", "entity", "posts", "-p", path]);

    let entity =
        fs::read_to_string(dir.path().join("crates/features/src/posts/entity.rs")).unwrap();
    assert!(
        !entity.contains("service ="),
        "the entity names no service: {entity}",
    );
    assert_eq!(
        columns_and_service(&stdout),
        r#"  1. Fill in `crates/features/src/posts/entity.rs` columns, then:  nestrs g migration create_posts
  2. Give it its service: `PostsService` implementing `CrudService`, its
     `type Entity` this one. For GraphQL, the entity's `#[expose(...)]` then takes
     `graphql, service = crate::posts::PostsService`, which
     `nestrs g graphql posts` writes, run once the service implements it."#,
        "{stdout}"
    );
    assert!(
        stdout.contains("ab.can(nest_rs::authz::Action::Manage, crate::posts::Entity);"),
        "…plus the ability grant its reads need: {stdout}",
    );
}

/// Where the `graphql/` adapter or the table's migration is there already, the step
/// says what is left to do in place of a command the generator would refuse.
#[test]
fn a_next_step_names_no_generator_the_workspace_refuses() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    write_fake_migrations_crate(dir.path());
    let path = dir.path().to_str().unwrap();
    let on_posts = ["g", "graphql", "posts", "-p", path];
    let creating_posts = ["g", "migration", "create_posts", "-p", path];
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &on_posts);
    run_ok(dir.path(), &creating_posts);
    let (stem, _) = migration_named(dir.path(), "create_posts");

    let printed = run_ok(dir.path(), &["g", "entity", "posts", "-p", path]);

    assert_eq!(
        columns_and_service(&printed),
        format!(
            r#"  1. Fill in `crates/features/src/posts/entity.rs` columns as the migration
     `crates/migrations/src/{stem}.rs` creates them: it is registered already.
  2. Give it its service: `PostsService` implementing `CrudService`, its
     `type Entity` this one. For GraphQL, the entity's `#[expose(...)]` then takes
     `graphql, service = crate::posts::PostsService`: add it by hand, since the
     feature has its `graphql/` adapter already."#
        ),
        "{printed}"
    );
    assert!(
        !printed.contains("nestrs g graphql") && !printed.contains("nestrs g migration"),
        "{printed}"
    );
    run_err(dir.path(), &on_posts);
    run_err(dir.path(), &creating_posts);

    // The edge in a file of its own, over a port with no subject.
    run_ok(dir.path(), &["g", "feature", "tags", "-p", path]);
    let tags = dir.path().join("crates/features/src/tags");
    fs::write(tags.join("graphql.rs"), "").unwrap();
    declare(&tags, "mod graphql;\n");
    let printed = run_ok(dir.path(), &["g", "entity", "tags", "-p", path]);
    assert!(
        printed.contains("add it by hand") && !printed.contains("nestrs g graphql"),
        "{printed}"
    );
}

/// A directory in its place stands for any registry the process cannot read.
#[test]
fn a_migrations_registry_that_cannot_be_read_refuses_the_entity() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    fs::create_dir_all(dir.path().join("crates/migrations/src/lib.rs")).unwrap();
    let before = files_under(dir.path());

    let refused = run_err(dir.path(), &["g", "entity", "posts", "-p", path]);

    assert!(
        refused.contains("crates/migrations/src/lib.rs"),
        "{refused}"
    );
    assert_eq!(files_under(dir.path()), before, "nothing is written");
}

#[test]
fn generate_entity_takes_its_own_name_after_the_slash() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);

    run_ok(dir.path(), &["g", "entity", "posts/comments", "-p", path]);

    let entity =
        fs::read_to_string(dir.path().join("crates/features/src/posts/entity.rs")).unwrap();
    assert!(entity.contains("name = \"Comment\""), "{entity}");
    assert!(entity.contains("table_name = \"comment\""), "{entity}");
}

#[test]
fn generate_entity_joins_a_feature_that_already_keeps_entities_in_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    write_feature_with_entities_folder(dir.path(), "posts");

    run_ok(
        dir.path(),
        &[
            "g",
            "entity",
            "posts/publications",
            "-p",
            dir.path().to_str().unwrap(),
        ],
    );

    let feature = dir.path().join("crates/features/src/posts");
    assert!(feature.join("entities/publication.rs").is_file());
    assert!(!feature.join("entity.rs").exists());

    let index = fs::read_to_string(feature.join("entities/mod.rs")).unwrap();
    assert!(index.contains("pub mod publication;"), "{index}");
    assert!(
        index.contains("pub mod post;"),
        "the first one survives: {index}"
    );

    let mod_rs = fs::read_to_string(feature.join("mod.rs")).unwrap();
    assert!(
        mod_rs.contains("pub use entities::publication;"),
        "{mod_rs}"
    );
    assert_eq!(
        mod_rs.matches("mod entities;").count(),
        1,
        "the module is declared once, not once per entity: {mod_rs}",
    );
}

#[test]
fn generate_entity_joins_an_entities_rs_index() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "feature", "posts"]);
    let feature = dir.path().join("crates/features/src/posts");
    fs::create_dir_all(feature.join("entities")).unwrap();
    fs::write(feature.join("entities.rs"), "pub mod post;\n").unwrap();
    fs::write(feature.join("entities/post.rs"), "").unwrap();
    declare(&feature, "mod entities;\n");

    run_ok(dir.path(), &["g", "entity", "posts/comments"]);

    assert!(feature.join("entities/comment.rs").is_file());
    let index = fs::read_to_string(feature.join("entities.rs")).unwrap();
    assert_eq!(index, "pub mod comment;\npub mod post;\n");
    assert!(!feature.join("entities/mod.rs").exists());
    assert!(!feature.join("entity.rs").exists());
}

/// A file no `mod` declares is one no build reads: neither moved, joined nor written over.
#[test]
fn generate_entity_refuses_an_entity_or_an_index_no_mod_declares() {
    let stale = "#[sea_orm(table_name = \"stale\")]\npub struct Model;\n";
    for (module, file, source) in [
        ("entity", "entity.rs", stale),
        ("entities", "entities/mod.rs", "pub mod post;\n"),
        ("entities", "entities.rs", "pub mod post;\n"),
    ] {
        for target in ["posts", "posts/comments"] {
            let dir = tempfile::tempdir().unwrap();
            write_fake_workspace(dir.path());
            run_ok(dir.path(), &["g", "feature", "posts"]);
            let written = dir.path().join("crates/features/src/posts").join(file);
            fs::create_dir_all(written.parent().unwrap()).unwrap();
            fs::write(written, source).unwrap();
            let before = files_under(dir.path());

            let refused = run_err(dir.path(), &["g", "entity", target]);

            assert!(
                refused.contains(&format!("module `{module}` already exists at"))
                    && refused.contains(&format!("posts/{file}")),
                "{target} over {file}: {refused}"
            );
            assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
        }
    }
}

#[test]
fn generate_entity_refuses_an_entities_module_it_cannot_join() {
    for ((lines, files, form), beside_a_lone_entity) in [
        ("mod entities {\n    pub mod post;\n}\n", &[][..], "inline"),
        (
            "#[path = \"rows/mod.rs\"]\nmod entities;\n",
            &[("rows/mod.rs", "pub mod post;\n"), ("rows/post.rs", "")][..],
            "under a `#[path]`",
        ),
    ]
    .into_iter()
    .flat_map(|case| [(case, false), (case, true)])
    {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        run_ok(dir.path(), &["g", "feature", "posts"]);
        if beside_a_lone_entity {
            run_ok(dir.path(), &["g", "entity", "posts"]);
        }
        let feature = dir.path().join("crates/features/src/posts");
        for (file, source) in files {
            let file = feature.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, source).unwrap();
        }
        declare(&feature, lines);
        let index = fs::read_to_string(feature.join("mod.rs")).unwrap();
        let at = index
            .lines()
            .position(|line| line.starts_with("mod entities"))
            .unwrap();
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "entity", "posts/comments"]);

        for said in [
            "posts/mod.rs".to_owned(),
            format!("line {}", at + 1),
            format!("`entities` is declared here {form}"),
        ] {
            assert!(refused.contains(&said), "`{said}`: {refused}");
        }
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

/// `crate::<feature>::Entity` names the moved entity through the port's re-export alone.
#[test]
fn generate_entity_says_the_flat_name_only_where_it_names_the_entity() {
    let moved = "`posts`'s first entity moved to `entities/post.rs`, its paths rewritten";
    for (re_exported, said) in [
        (
            true,
            format!("{moved}: `crate::posts::Entity` still names it.\n"),
        ),
        (false, format!("{moved}.\n")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        run_ok(dir.path(), &["g", "feature", "posts"]);
        run_ok(dir.path(), &["g", "entity", "posts"]);
        if !re_exported {
            let index = dir.path().join("crates/features/src/posts/mod.rs");
            let written = fs::read_to_string(&index).unwrap();
            let without = written.replace("pub use entity::*;\n", "");
            assert_ne!(without, written);
            fs::write(index, without).unwrap();
        }

        let printed = run_ok(dir.path(), &["g", "entity", "posts/comments"]);

        assert!(printed.contains(&said), "{printed}");
        assert_eq!(printed.contains("still names it"), re_exported, "{printed}");
    }
}

/// `lines` below what `feature`'s `mod.rs` holds.
fn declare(feature: &std::path::Path, lines: &str) {
    let index = feature.join("mod.rs");
    let written = fs::read_to_string(&index).unwrap();
    fs::write(index, format!("{written}{lines}")).unwrap();
}

/// A port its crate does not declare is one no build reads.
#[test]
fn generate_entity_declares_its_port_in_the_features_crate() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "feature", "posts"]);
    let lib = dir.path().join("crates/features/src/lib.rs");
    let declared = fs::read_to_string(&lib).unwrap();
    let undeclared = declared.replace("pub mod posts;\n", "");
    assert_ne!(undeclared, declared);
    fs::write(&lib, undeclared).unwrap();

    run_ok(dir.path(), &["g", "entity", "posts"]);

    let wired = fs::read_to_string(&lib).unwrap();
    assert_eq!(wired.matches("pub mod posts;").count(), 1, "{wired}");
}

/// An edge the developer laid out by hand may gate on the subject in words no generator
/// reads, so the subject stays until they move it.
#[test]
fn generate_entity_leaves_a_subject_an_edge_laid_out_by_hand_may_name() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "feature", "posts"]);
    run_ok(dir.path(), &["g", "mcp", "posts"]);
    let feature = dir.path().join("crates/features/src/posts");
    fs::write(feature.join("graphql.rs"), "").unwrap();
    declare(&feature, "mod graphql;\n");

    let refused_leaving_all = || {
        let before = files_under(dir.path());
        let refused = run_err(dir.path(), &["g", "entity", "posts"]);
        assert!(
            refused.contains("crates/features/src/posts/graphql.rs"),
            "{refused}"
        );
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    };
    refused_leaving_all();

    // The handler a generator wrote, left beside it, is one no build reads.
    let graphql = tempfile::tempdir().unwrap();
    write_fake_workspace(graphql.path());
    run_ok(graphql.path(), &["g", "feature", "posts"]);
    run_ok(graphql.path(), &["g", "graphql", "posts"]);
    fs::create_dir_all(feature.join("graphql")).unwrap();
    fs::copy(
        graphql
            .path()
            .join("crates/features/src/posts/graphql/resolver.rs"),
        feature.join("graphql/resolver.rs"),
    )
    .unwrap();
    refused_leaving_all();
}

/// A module holds either one `entity.rs` or an `entities/` folder, so a second
/// entity moves the first into `entities/`, in the same run: its `super::`
/// paths are written from the crate's root, and every path naming it follows.
#[test]
fn generate_entity_moves_the_lone_entity_beside_the_second() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    let feature = dir.path().join("crates/features/src/posts");
    let read = |file: &str| fs::read_to_string(feature.join(file)).unwrap();
    let generated = read("entity.rs");
    let linked = generated.replacen(
        "#[expose(name = \"Post\", soft_delete, timestamps)]",
        "#[expose(\n    name = \"Post\",\n    service = super::service::PostsService,\n    graphql,\n    soft_delete,\n    timestamps\n)]",
        1,
    );
    assert_ne!(linked, generated);
    fs::write(feature.join("entity.rs"), linked).unwrap();
    let declared = read("mod.rs");
    let commented = declared.replacen("mod entity;", "mod entity; // the row", 1);
    assert_ne!(commented, declared);
    fs::write(feature.join("mod.rs"), commented).unwrap();

    let printed = run_ok(dir.path(), &["g", "entity", "posts/comments", "-p", path]);

    assert_eq!(
        columns_and_service(&printed),
        r#"  1. Fill in `crates/features/src/posts/entities/comment.rs` columns, then:  nestrs g migration create_comments
  2. Give it a service of its own: a `CrudService` owns exactly one entity, and
     this feature's already owns another. For GraphQL its `#[expose]` names that
     service beside the flag: `graphql, service = …`."#,
        "{printed}"
    );

    assert!(!feature.join("entity.rs").exists());
    let moved = read("entities/post.rs");
    assert!(
        moved.contains("service = crate::posts::service::PostsService"),
        "the moved entity reaches its service from the crate's root: {moved}"
    );
    let entities = read("entities/mod.rs");
    for line in ["pub mod post;", "pub mod comment;"] {
        assert!(entities.contains(line), "{line}: {entities}");
    }
    assert!(read("entities/comment.rs").contains("name = \"Comment\""));
    let index = read("mod.rs");
    for line in [
        "mod entities; // the row",
        "pub use entities::post::*;",
        "pub use entities::comment;",
    ] {
        assert!(index.contains(line), "{line}: {index}");
    }
    assert!(!index.contains("mod entity;"), "{index}");
    assert!(
        read("service.rs").contains("use super::entities::post::{"),
        "{}",
        read("service.rs")
    );
    assert!(
        printed.contains(
            "> crates/features/src/posts/entity.rs → crates/features/src/posts/entities/post.rs"
        ),
        "the run reports the move: {printed}"
    );
}

/// A table may be named for a Rust keyword: its file takes the bare word, and every path
/// to its module the `r#` Rust reads it by, the one moved and each added beside it.
#[test]
fn generate_entity_spells_a_module_named_for_a_keyword_raw() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "resource", "matches"]);

    let printed = run_ok(dir.path(), &["g", "entity", "matches/moves"]);
    run_ok(dir.path(), &["g", "entity", "matches/types"]);

    let feature = dir.path().join("crates/features/src/matches");
    let read = |file: &str| fs::read_to_string(feature.join(file)).unwrap();
    for file in ["match.rs", "move.rs", "type.rs"] {
        assert!(feature.join("entities").join(file).is_file(), "{file}");
    }
    for (file, lines) in [
        (
            "entities/mod.rs",
            &["pub mod r#match;", "pub mod r#move;", "pub mod r#type;"][..],
        ),
        (
            "mod.rs",
            &[
                "pub use entities::r#match::*;",
                "pub use entities::r#move;",
                "pub use entities::r#type;",
            ],
        ),
        ("service.rs", &["use super::entities::r#match::{"]),
    ] {
        let source = read(file);
        for line in lines {
            assert!(source.contains(line), "{file} {line}: {source}");
        }
    }
    assert!(
        printed.contains("crate::matches::r#move::Entity"),
        "{printed}"
    );
}

/// What the move cannot rewrite with certainty, in the feature's files or in the one it
/// moves, refuses the run, naming its file and line and what to write there, and writes
/// nothing.
#[test]
fn generate_entity_refuses_a_move_it_cannot_rewrite_with_certainty() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "entity", "posts/articles", "-p", path]);
    let feature = dir.path().join("crates/features/src/posts");
    let pointed = "Point it at `entities::article` yourself (in the moved file, a `super::` \
                   path is written `crate::posts::`), then re-run";
    let inline = "an inline module, whose `super::` paths count from it";
    for (file, opening, line, reason, advice) in [
        (
            "service.rs",
            "use super::entity;\n",
            1,
            "an import of the `entity` module itself",
            pointed,
        ),
        (
            "entity.rs",
            "use super::{\n    super::orgs::Entity as Orgs,\n    service::PostsService,\n};\n",
            2,
            "a path climbing more than one level through a `{…}` group",
            "Give it a `use` of its own, then re-run",
        ),
        (
            "entity.rs",
            "mod tests {\n    use super::*;\n}\n",
            1,
            inline,
            pointed,
        ),
        (
            "entity.rs",
            "const MAX: usize = 80;\npub(crate) mod title {\n    use super::MAX;\n}\n",
            2,
            inline,
            pointed,
        ),
        (
            "entity.rs",
            "#[cfg(test)]\nmod tests;\n",
            2,
            "a `mod` or an `include` naming a file from where `entity.rs` stands",
            "Take it out of `entity.rs`, then re-run",
        ),
    ] {
        let edited = feature.join(file);
        let standing = fs::read_to_string(&edited).unwrap();
        fs::write(&edited, format!("{opening}{standing}")).unwrap();
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "entity", "posts/comments", "-p", path]);

        for said in [
            &format!("crates/features/src/posts/{file}:{line}"),
            reason,
            advice,
            "entities/article.rs",
        ] {
            assert!(refused.contains(said), "{opening}: {said}: {refused}");
        }
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
        fs::write(&edited, standing).unwrap();
    }
}

/// A module of `entities/` is named for its entity's table, which `super`, `mod` and what
/// is no identifier name none: the entity added and the one moved are both refused before
/// anything is written, and one alone in `entity.rs` is not.
#[test]
fn generate_entity_refuses_a_table_no_module_in_entities_can_take() {
    let workspace = |in_folder: bool| {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        if in_folder {
            write_feature_with_entities_folder(dir.path(), "posts");
        } else {
            run_ok(dir.path(), &["g", "feature", "posts"]);
        }
        dir
    };

    for in_folder in [false, true] {
        let dir = workspace(in_folder);
        if !in_folder {
            run_ok(dir.path(), &["g", "entity", "posts"]);
        }
        let before = files_under(dir.path());
        for (target, table) in [("posts/supers", "super"), ("posts/mods", "mod")] {
            let refused = run_err(dir.path(), &["g", "entity", target]);
            assert!(
                refused.contains(&format!("no module there can be `{table}`")),
                "{target}: {refused}"
            );
            assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
        }
    }

    for table in ["super", "mod", "blog-post"] {
        let dir = workspace(false);
        run_ok(dir.path(), &["g", "entity", "posts"]);
        let entity = dir.path().join("crates/features/src/posts/entity.rs");
        let standing = fs::read_to_string(&entity).unwrap();
        let named = format!("table_name = \"{table}\"");
        let renamed = standing.replace("table_name = \"post\"", &named);
        assert_ne!(renamed, standing);
        fs::write(&entity, &renamed).unwrap();
        let line = renamed.lines().position(|l| l.contains(&named)).unwrap() + 1;
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "entity", "posts/comments"]);

        for said in [
            &format!("crates/features/src/posts/entity.rs:{line}`"),
            "a table no module in `entities/` can be named for",
            "Move the entity to `entities/` yourself, under a name of your own, then re-run",
        ] {
            assert!(refused.contains(said), "{table}: {said}: {refused}");
        }
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }

    let dir = workspace(false);
    run_ok(dir.path(), &["g", "entity", "posts/mods"]);
    assert!(
        dir.path()
            .join("crates/features/src/posts/entity.rs")
            .is_file()
    );
}

/// `g graphql|mcp` over a port with no entity wrote its `#[subject]` under the
/// port's singular, the name the entity's wire type takes. `g entity` retires
/// it as written: the file and its two lines in `mod.rs` go, each operation
/// is gated on the entity instead, and the grant is printed, never written —
/// `ability.rs` is the developer's.
#[test]
fn generate_entity_retires_the_subject_the_generators_wrote() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);
    let feature = dir.path().join("crates/features/src/posts");
    let read = |file: &str| fs::read_to_string(feature.join(file)).unwrap();
    let ability = dir.path().join("crates/features/src/authz/ability.rs");
    let policy = fs::read_to_string(&ability).unwrap();
    assert!(feature.join("subject.rs").is_file());
    assert!(read("graphql/resolver.rs").contains("#[authorize(Read, Post)]"));

    let printed = run_ok(dir.path(), &["g", "entity", "posts", "-p", path]);

    assert!(
        !feature.join("subject.rs").exists(),
        "the subject is retired"
    );
    let index = read("mod.rs");
    for gone in ["mod subject;", "pub use subject::Post;"] {
        assert!(!index.contains(gone), "{gone}: {index}");
    }
    for line in ["mod entity;", "pub use entity::*;"] {
        assert!(index.contains(line), "{line}: {index}");
    }
    for file in ["graphql/resolver.rs", "mcp/tool.rs"] {
        let handler = read(file);
        assert!(
            handler.contains("#[authorize(Read, PostEntity)]")
                && handler.contains("Entity as PostEntity")
                && !handler.contains("#[authorize(Read, Post)]"),
            "{file} is gated on the entity: {handler}"
        );
    }
    assert_eq!(
        fs::read_to_string(&ability).unwrap(),
        policy,
        "the policy is the developer's: nothing granted"
    );
    assert!(
        printed.contains("ab.can(nest_rs::authz::Action::Read, crate::posts::Entity);")
            && printed.contains("crate::posts::Post"),
        "the run prints the grant that replaces the subject's: {printed}"
    );
}

/// A `subject.rs` that does not parse says nothing of the name it holds, so no entity
/// is written over a guess: the run names the file and its line.
#[test]
fn generate_entity_refuses_a_subject_that_does_not_parse() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);
    let subject = dir.path().join("crates/features/src/posts/subject.rs");
    let source = fs::read_to_string(&subject).unwrap();
    let line = source.lines().count() + 1;
    fs::write(&subject, format!("{source}fn half(\n")).unwrap();
    let before = files_under(dir.path());

    let refused = run_err(dir.path(), &["g", "entity", "posts", "-p", path]);

    assert!(
        refused.contains("subject.rs") && refused.contains(&format!("line {line}")),
        "line {line}: {refused}"
    );
    assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
}

/// A subject or a posture edited beyond what the generator wrote is the
/// developer's: `g entity` refuses, naming the file, and writes nothing. An
/// entity of another name joins the port beside its subject.
#[test]
fn generate_entity_refuses_a_subject_edited_beyond_the_template() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);
    let tool = dir.path().join("crates/features/src/posts/mcp/tool.rs");
    let edited = fs::read_to_string(&tool)
        .unwrap()
        .replace("#[authorize(Read, Post)]", "#[authorize(Update, Post)]");
    fs::write(&tool, edited).unwrap();
    let before = files_under(dir.path());

    let refused = run_err(dir.path(), &["g", "entity", "posts", "-p", path]);

    assert!(
        refused.contains("crates/features/src/posts/mcp/tool.rs") && refused.contains("`Post`"),
        "the refusal names the file edited beyond the template: {refused}"
    );
    assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");

    run_ok(dir.path(), &["g", "entity", "posts/comments", "-p", path]);
    let entity =
        fs::read_to_string(dir.path().join("crates/features/src/posts/entity.rs")).unwrap();
    assert!(entity.contains("name = \"Comment\""), "{entity}");
}

#[test]
fn generate_entity_requires_an_existing_feature() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["g", "entity", "ghost", "-p", dir.path().to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not found"), "{stderr}");
    assert!(
        stderr.contains("nestrs g feature ghost"),
        "the diagnostic names the remedy: {stderr}",
    );
}

#[test]
fn generate_entity_requires_a_workspace() {
    let dir = tempfile::tempdir().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["g", "entity", "posts", "-p", dir.path().to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not inside a nestrs workspace"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn generate_entity_dry_run_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);

    let stdout = run_ok(
        dir.path(),
        &["g", "entity", "posts", "--dry-run", "-p", path],
    );

    assert!(stdout.contains("Dry run — no files written."), "{stdout}");
    assert!(
        !dir.path()
            .join("crates/features/src/posts/entity.rs")
            .exists()
    );
    let mod_rs = fs::read_to_string(dir.path().join("crates/features/src/posts/mod.rs")).unwrap();
    assert!(!mod_rs.contains("mod entity;"), "{mod_rs}");
}

/// The `nestrs_` prefix names the framework's tables: an entity whose table
/// would take it, named after the slash or after its feature, is refused
/// before anything is written.
#[test]
fn an_entity_whose_table_takes_the_nestrs_prefix_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "shelf", "-p", path]);
    run_ok(dir.path(), &["g", "feature", "nestrs_crates", "-p", path]);
    let before = files_under(dir.path());

    for target in ["shelf/nestrs_crate", "shelf/nestrs_outbox", "nestrs_crates"] {
        let refused = run_err(dir.path(), &["g", "entity", target, "-p", path]);

        assert!(
            refused.contains("claims the `nestrs_` prefix, which names the framework's own tables"),
            "`{target}`: the refusal names the reserved prefix: {refused}"
        );
        assert!(
            files_under(dir.path()) == before,
            "`{target}`: nothing is written"
        );
    }
}
