//! `nestrs g migration <name> --remove`: the migration of that name and each one listed after it leave
//! where the app's own `migrate`, here a `cargo` of the test's, knows none of them once they are off
//! the list.

use std::fs;
use std::path::Path;

use super::draft::{Workspace, list};
use crate::harness::{ENV_PREFIX_VAR, files_under};

const NAMES: [&str; 3] = [
    "20260101_000000_init",
    "20260102_000000_add_slug",
    "20260102_000001_index_slug",
];

const SQL: &str = "SELECT 1;\n\n-- down\nSELECT 2;\n";

/// What `migrate status` does: it is not compiled where a file listed is not there or has a line to
/// write, and it says each migration held, `unknown` where the list no longer names it. `meanwhile`
/// runs first.
fn status(held: &[&str], meanwhile: &str) -> String {
    format!(
        "cd crates/migrations && {meanwhile}\n\
         for name in $(grep -v '^//' src/lib.rs | grep -o '\"[^\"]*\"' | tr -d '\"'); do\n  \
           if [ ! -f \"sql/$name.sql\" ] || grep -q -e '-- to write:' \"sql/$name.sql\"; then\n    \
             echo \"error: $name\" >&2; exit 101\n  \
           fi\n\
         done\n\
         echo 'app, as me'\n\
         for name in {}; do\n  \
           grep -q \"\\\"$name\\\"\" src/lib.rs && state=applied || state=unknown\n  \
           echo \"  $state     $name  2026-01-02, development\"\n\
         done\n\
         echo '0 pending'",
        held.join(" ")
    )
}

/// One listing [`NAMES`], each with its file, whose database holds those `held`.
fn listing(held: &[&str]) -> Workspace {
    answering(&status(held, ":"))
}

fn answering(script: &str) -> Workspace {
    let [init, add, index] = NAMES;
    let names = format!("\n    \"{init}\", // the first\n    \"{add}\",\n    \"{index}\",\n");
    let workspace = Workspace::new(&names, &[], 0).running(script);
    for name in NAMES {
        fs::write(workspace.file(name), SQL).unwrap();
    }
    workspace
}

/// The list once those after the first left.
fn shortened() -> String {
    list(&format!("\n    \"{}\", // the first\n", NAMES[0]))
}

#[test]
fn the_one_named_and_each_after_it_leave_with_their_files_and_each_is_printed() {
    let gone = "  - crates/migrations/sql/20260102_000000_add_slug.sql\n  \
                - crates/migrations/sql/20260102_000001_index_slug.sql\n  \
                ~ crates/migrations/src/lib.rs\n";
    let sql = SQL.trim_end();
    let printed = format!(
        "-- {}.sql\n{sql}\n\n-- {}.sql\n{sql}\n\n",
        NAMES[1], NAMES[2]
    );
    // By its own name, or as the command that wrote it printed it.
    for name in ["add_slug", NAMES[1]] {
        let workspace = listing(&NAMES[..1]);
        let before = files_under(&workspace.root());
        let said = workspace.ok(&[name, "--remove", "--dry-run"]);
        let shown = format!("{printed}Would remove 2 files\nDry run — no files written.\n\n{gone}");
        assert_eq!(said, shown);
        assert_eq!(files_under(&workspace.root()), before);

        let said = workspace.ok(&[name, "--remove"]);
        assert_eq!(said, format!("{printed}Removed 2 files\n{gone}"));
        let given = workspace.given();
        assert_eq!(given[1], "development");
        assert_eq!(
            given[2..].join(" "),
            "run -p migrations --bin migrate -- status"
        );
        assert_eq!(workspace.lib(), shortened());
        let files = NAMES.map(|name| workspace.file(name).exists());
        assert_eq!(files, [true, false, false]);
    }
}

#[test]
fn what_keeps_the_app_from_compiling_is_taken_back() {
    // The next one was never finished, and the file of the last is gone.
    let workspace = listing(&NAMES[..1]);
    fs::write(workspace.file(NAMES[1]), "-- to write: it\n\n-- down\n").unwrap();
    fs::remove_file(workspace.file(NAMES[2])).unwrap();
    let said = workspace.ok(&["add_slug", "--remove"]);
    assert!(said.contains("Removed 1 file\n"), "{said}");
    assert_eq!(workspace.lib(), shortened());
    assert!(!workspace.file(NAMES[1]).exists());
}

#[test]
fn the_database_asked_is_the_one_the_recipes_apply_them_to() {
    let workspace = listing(&NAMES);
    let output = workspace.run(&["add_slug", "--remove"], &[("NESTRS_ENV", "test")]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(workspace.given()[1], "development");
}

#[test]
fn none_leaves_where_the_database_holds_one() {
    for held in [&NAMES[..2], &NAMES, &NAMES[2..]] {
        let count = held.iter().filter(|name| **name != NAMES[0]).count();
        let them = if count == 1 { "it" } else { "them" };
        let why = format!(
            "nothing was removed: the database of `development` holds {count} of these. Undo {them} \
             first: nestrs run db down {count}\n"
        );
        for words in [
            &["add_slug", "--remove"][..],
            &["add_slug", "--remove", "--dry-run"],
        ] {
            let refused = listing(held).refused(words);
            assert!(refused.ends_with(&why), "{held:?}: {refused}");
        }
    }

    // Undoing it is no advice where nothing does.
    let kept = listing(&NAMES);
    fs::write(
        kept.file(NAMES[1]),
        "SELECT 1;\n\n-- cannot be undone: its values are gone\n",
    )
    .unwrap();
    let refused = kept.refused(&["add_slug", "--remove"]);
    let why = "nothing was removed: the database of `development` holds `20260102_000000_add_slug`, \
               which cannot be undone: its values are gone. Go on from it with a migration of its own";
    assert!(refused.contains(why), "{refused}");
}

#[test]
fn the_list_is_put_back_where_the_database_does_not_answer() {
    let silent = answering(
        "echo 'ERROR nothing was run'; echo '      why        it does not answer'; exit 1",
    );
    let before = files_under(&silent.root());
    let output = silent.run(&["add_slug", "--remove"], &[]);
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        said,
        "ERROR nothing was run\n      why        it does not answer\n"
    );
    assert_eq!(output.stderr, b"");
    assert_eq!(files_under(&silent.root()), before);

    // One that says nothing of what it holds is no answer.
    let refused = answering("echo hello").refused(&["add_slug", "--remove"]);
    assert!(
        refused.contains("nothing was removed: `migrate status` did not say"),
        "{refused}"
    );
}

#[test]
fn what_another_wrote_meanwhile_is_left_as_they_wrote_it() {
    let list = answering(&status(&[], "echo '// theirs' >> src/lib.rs"));
    let output = list.run(&["add_slug", "--remove"], &[]);
    let refused = String::from_utf8_lossy(&output.stderr);
    assert!(refused.contains("were edited meanwhile"), "{refused}");
    // It names what it could not put back.
    assert!(
        refused.contains("crates/migrations/src/lib.rs"),
        "{refused}"
    );
    assert_eq!(list.lib(), shortened() + "// theirs\n");
    assert!(NAMES.iter().all(|name| list.file(name).exists()));

    let edited = format!("echo '-- theirs' >> sql/{}.sql", NAMES[2]);
    let file = answering(&status(&[], &edited));
    let whole = file.lib();
    let output = file.run(&["add_slug", "--remove"], &[]);
    let refused = String::from_utf8_lossy(&output.stderr);
    assert!(refused.contains("were edited meanwhile"), "{refused}");
    assert_eq!(file.lib(), whole);
    let kept = fs::read_to_string(file.file(NAMES[2])).unwrap();
    assert_eq!(kept, format!("{SQL}-- theirs\n"));
}

fn never_ran(workspace: &Workspace) {
    let given: &Path = &workspace.root();
    // The `cargo` of the test writes down what it is given.
    assert!(
        !given.parent().unwrap().join("given").exists(),
        "the app ran"
    );
}

#[test]
fn one_that_stands_for_others_is_never_taken_back() {
    for words in [
        &["init", "--remove"][..],
        &["init", "--remove", "--dry-run"],
    ] {
        let workspace = listing(&[]);
        let squash = format!("-- replaces 1_a\n-- replaces 2_b\n\n{SQL}");
        fs::write(workspace.file(NAMES[1]), squash).unwrap();
        let refused = workspace.refused(words);
        let why = "nothing was removed: `20260102_000000_add_slug` stands for the migrations it \
                   replaced, and this gives none of them back. Git does";
        assert!(refused.contains(why), "{refused}");
        never_ran(&workspace);
    }
}

#[test]
fn what_is_not_there_to_take_back_is_refused_before_the_app_runs() {
    let workspace = listing(&[]);
    for name in ["add_title", "20260101_000000_add_slug"] {
        let refused = workspace.refused(&[name, "--remove"]);
        let why = format!("no migration listed is named `{name}`");
        assert!(refused.contains(&why), "{refused}");
    }
    for other in [
        &["--empty"][..],
        &["--squash"],
        &["--drop", "post.title"],
        &["--check"],
    ] {
        let refused = workspace.refused(&[&["add_slug", "--remove"], other].concat());
        assert!(refused.contains("cannot be used with"), "{refused}");
    }
    let env = [(ENV_PREFIX_VAR, "ACME"), ("ACME_ENV", "production")];
    let output = workspace.run(&["add_slug", "--remove"], &env);
    let refused = String::from_utf8_lossy(&output.stderr);
    let why = "`ACME_ENV` is `production` here";
    assert!(
        !output.status.success() && refused.contains(why),
        "{refused}"
    );
    never_ran(&workspace);
}

#[test]
fn of_two_of_one_name_the_last_leaves() {
    let names = "\"20260101_000000_fill\", \"20260102_000000_fill\"";
    let workspace = Workspace::new(names, &[], 0).running(&status(&["20260101_000000_fill"], ":"));
    for name in ["20260101_000000_fill", "20260102_000000_fill"] {
        fs::write(workspace.file(name), SQL).unwrap();
    }
    workspace.ok(&["fill", "--remove"]);
    assert_eq!(workspace.lib(), list("\"20260101_000000_fill\","));
}
