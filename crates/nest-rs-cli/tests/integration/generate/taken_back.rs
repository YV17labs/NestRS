//! `nestrs g migration <name> --remove`: the migration of that name and each one listed after it leave
//! where the app's own `migrate`, here a `cargo` of the test's, says the database holds none of them.

use std::fs;
use std::path::Path;

use nest_rs_codegen::__private::unfinished_variable;

use super::draft::{Workspace, list};
use crate::harness::{ENV_PREFIX_VAR, files_under};

const NAMES: [&str; 3] = [
    "20260101_000000_init",
    "20260102_000000_add_slug",
    "20260102_000001_index_slug",
];

const SQL: &str = "SELECT 1;\n\n-- down\nSELECT 2;\n";

/// What `migrate status` does: it is not compiled where a file listed is not there, nor where one has a
/// line to write, unless `nestrs` says so, which it does for no other; and it says where each stands.
/// `meanwhile` runs first.
fn status(held: &[&str], meanwhile: &str) -> String {
    let variable = unfinished_variable();
    format!(
        "cd crates/migrations && {meanwhile}\n\
         names=$(grep -v '^//' src/lib.rs | grep -o '\"[^\"]*\"' | tr -d '\"')\n\
         for name in $names; do\n  \
           [ -f \"sql/$name.sql\" ] || {{ echo \"error: $name\" >&2; exit 101; }}\n  \
           ! grep -q -e '-- to write:' \"sql/$name.sql\" || unfinished=$name\n\
         done\n\
         [ -z \"$unfinished\" ] || [ -n \"${variable}\" ] || {{ echo \"error: $unfinished\" >&2; exit 101; }}\n\
         [ -n \"$unfinished\" ] || [ -z \"${variable}\" ] || {{ echo 'error: built anew' >&2; exit 101; }}\n\
         echo 'app, as me'\n\
         for name in $names; do\n  \
           case ' {} ' in\n    \
             *\" $name \"*) echo \"  applied     $name  2026-01-02, development\";;\n    \
             *) echo \"  pending     $name\";;\n  \
           esac\n\
         done\n\
         echo '2 pending'",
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
        let shown =
            format!("Would remove 2 files\nDry run — no files written.\n\n{gone}\n{printed}");
        assert_eq!(said, shown);
        assert_eq!(files_under(&workspace.root()), before);

        let said = workspace.ok(&[name, "--remove"]);
        assert_eq!(said, format!("Removed 2 files\n{gone}\n{printed}"));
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
fn one_with_a_line_to_write_is_taken_back_and_asked_about_like_any_other() {
    let unfinished = |held: &[&str]| {
        let workspace = listing(held);
        fs::write(workspace.file(NAMES[1]), "-- to write: it\n\n-- down\n").unwrap();
        workspace
    };
    // The one after it is whole, and another list may have applied it.
    let merged = unfinished(&NAMES[2..]);
    let before = files_under(&merged.root());
    let refused = merged.refused(&["add_slug", "--remove"]);
    let why = format!(
        "holds 1 of these, and the list compiles once each line left to write is written, in: {}. \
         Then undo it first: nestrs run db down 1\n",
        NAMES[1]
    );
    assert!(refused.ends_with(&why), "{refused}");
    assert_eq!(files_under(&merged.root()), before);

    // The variable is named as every other one of the process.
    let own = unfinished_variable().replace("NESTRS", "ACME");
    let renamed = format!("{}=${own}", unfinished_variable());
    let acme = answering(&status(&[], &renamed));
    fs::write(acme.file(NAMES[1]), "-- to write: it\n\n-- down\n").unwrap();
    let output = acme.run(&["add_slug", "--remove"], &[(ENV_PREFIX_VAR, "ACME")]);
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{said}");

    let workspace = unfinished(&NAMES[..1]);
    let said = workspace.ok(&["index_slug", "--remove"]);
    assert!(said.contains("Removed 1 file\n"), "{said}");
    let said = workspace.ok(&["add_slug", "--remove"]);
    assert!(said.contains("Removed 1 file\n"), "{said}");
    assert!(said.ends_with("-- to write: it\n\n-- down\n\n"), "{said}");
    assert_eq!(workspace.lib(), shortened());
}

#[test]
fn a_list_that_compiles_no_other_way_is_refused_as_the_compiler_says() {
    let workspace = listing(&[]);
    fs::remove_file(workspace.file(NAMES[2])).unwrap();
    let before = files_under(&workspace.root());
    let output = workspace.run(&["add_slug", "--remove"], &[]);
    assert_eq!(output.status.code(), Some(101));
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(said, format!("error: {}\n", NAMES[2]));
    assert_eq!(files_under(&workspace.root()), before);
}

#[test]
fn no_one_reading_what_it_says_is_no_failure() {
    for (words, left) in [(&["--dry-run"][..], 3), (&[], 1)] {
        let workspace = listing(&NAMES[..1]);
        let before = files_under(&workspace.root());
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let mut nestrs = workspace.command(&[&["add_slug", "--remove"], words].concat());
        let output = nestrs.stdout(writer).output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{said}");
        let files = NAMES.iter().filter(|name| workspace.file(name).exists());
        assert_eq!(files.count(), left);
        assert_eq!(files_under(&workspace.root()) == before, left == 3);
    }
}

/// What the system refuses to print is said once, and the command does its work and ends with 1.
#[cfg(target_os = "linux")]
#[test]
fn what_cannot_be_printed_is_said_once_and_ends_with_1() {
    let full = || fs::File::options().write(true).open("/dev/full").unwrap();
    let workspace = listing(&NAMES[..1]);
    let mut nestrs = workspace.command(&["add_slug", "--remove"]);
    let mut version = std::process::Command::new(env!("CARGO_BIN_EXE_nestrs"));
    let mut docs = std::process::Command::new(env!("CARGO_BIN_EXE_nestrs"));
    let empty = tempfile::tempdir().unwrap();
    docs.arg("docs").current_dir(empty.path());
    for command in [&mut nestrs, version.arg("--version"), &mut docs] {
        let output = command.stdout(full()).output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{command:?}: {said}");
        assert_eq!(said.matches("cannot write to stdout").count(), 1, "{said}");
    }
    assert_eq!(workspace.lib(), shortened());
    // Nor is there anywhere to say so on a terminal that closed.
    let workspace = listing(&NAMES[..1]);
    let mut nestrs = workspace.command(&["add_slug", "--remove"]);
    let ended = nestrs.stdout(full()).stderr(full()).status().unwrap();
    assert_eq!(ended.code(), Some(1));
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

    // Nor where a squash applied since took its place, on another branch.
    let said = format!(
        "  applied  {}  2026-01-02, development, replaced by 2_start\n",
        NAMES[1]
    );
    let said = format!("{said}  pending  {}\n1 pending", NAMES[2]);
    let replaced = answering(&format!("echo '{said}'"));
    let refused = replaced.refused(&["add_slug", "--remove"]);
    let why = "which cannot be undone: `2_start` replaced it there";
    assert!(refused.contains(why), "{refused}");
}

#[test]
fn nothing_leaves_where_the_database_does_not_answer() {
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
    for theirs in ["src/lib.rs".to_owned(), format!("sql/{}.sql", NAMES[2])] {
        let edited = format!("echo '// theirs' >> {theirs}");
        let workspace = answering(&status(&[], &edited));
        let before = files_under(&workspace.root());
        let output = workspace.run(&["add_slug", "--remove"], &[]);
        let refused = String::from_utf8_lossy(&output.stderr);
        assert!(refused.contains("were edited meanwhile"), "{refused}");
        let theirs = workspace.root().join("crates/migrations").join(theirs);
        let text = fs::read_to_string(&theirs).unwrap();
        let text = text.strip_suffix("// theirs\n").expect(&text);
        fs::write(&theirs, text).unwrap();
        assert_eq!(files_under(&workspace.root()), before);
    }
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

    // Only above its first statement: what a function says below is its own.
    let workspace = listing(&[]);
    let body = "CREATE FUNCTION f() RETURNS int LANGUAGE sql AS $$\n-- replaces the old one\n\
                SELECT 1 $$;\n\n-- down\nDROP FUNCTION f;\n";
    fs::write(workspace.file(NAMES[1]), body).unwrap();
    workspace.ok(&["add_slug", "--remove"]);
    assert_eq!(workspace.lib(), shortened());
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
