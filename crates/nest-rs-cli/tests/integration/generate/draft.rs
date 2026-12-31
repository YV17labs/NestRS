//! `nestrs g migration` where the migrations are files of SQL: the app's own `draft` binary, here a
//! `cargo` of the test's, drafts, and the command dates, lists and writes what it answered.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

use crate::harness::{
    ENV_PREFIX_VAR, files_under, run_err, write_fake_migrations_crate, write_fake_workspace,
};

const LIB: &str = "crates/migrations/src/lib.rs";

/// A workspace whose migrations are files of SQL, and the `cargo` it is run with.
pub(super) struct Workspace {
    dir: TempDir,
}

impl Workspace {
    /// One listing `names`, whose `cargo` writes `drafts` in the folder it is given and exits
    /// `code`.
    pub(super) fn new(names: &str, drafts: &[(&str, &str)], code: i32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Self { dir };
        let root = workspace.root();
        write_fake_workspace(&root);
        fs::create_dir_all(root.join("crates/migrations/src")).unwrap();
        fs::create_dir_all(root.join("crates/migrations/sql")).unwrap();
        fs::write(root.join(LIB), list(names)).unwrap();
        fs::create_dir_all(root.join("crates/seed/src/bin")).unwrap();
        fs::write(root.join("crates/seed/src/bin/draft.rs"), "fn main() {}\n").unwrap();

        let kept = workspace.dir.path().join("drafts");
        fs::create_dir_all(&kept).unwrap();
        for (name, sql) in drafts {
            fs::write(kept.join(name), sql).unwrap();
        }
        let given = workspace.dir.path().join("given");
        let stub = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$PWD\" \"$ACME_ENV$NESTRS_ENV\" \"$@\" > '{given}'\n\
             while [ $# -gt 0 ]; do [ \"$1\" = --into ] && into=$2; shift; done\n\
             cp '{kept}'/* \"$into\" 2>/dev/null\n\
             echo 'Post.slug: no column \"slug\"; added'\n\
             exit {code}\n",
            given = given.display(),
            kept = kept.display(),
        );
        let cargo = workspace.dir.path().join("bin/cargo");
        fs::create_dir_all(cargo.parent().unwrap()).unwrap();
        fs::write(&cargo, stub).unwrap();
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
        workspace
    }

    /// Have its `cargo` run `script`, whatever it is asked.
    pub(super) fn running(self, script: &str) -> Self {
        let cargo = self.dir.path().join("bin/cargo");
        let stub = fs::read_to_string(&cargo).unwrap();
        let stub = stub.replace("echo 'Post.slug: no column \"slug\"; added'", script);
        fs::write(&cargo, stub).unwrap();
        self
    }

    pub(super) fn root(&self) -> PathBuf {
        self.dir.path().join("acme")
    }

    /// `nestrs g migration <words>`, under this `cargo`.
    pub(super) fn command(&self, words: &[&str]) -> Command {
        let bin = self.dir.path().join("bin");
        let mut nestrs = Command::new(env!("CARGO_BIN_EXE_nestrs"));
        nestrs
            .args(["g", "migration"])
            .args(words)
            .current_dir(self.root())
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        nestrs
    }

    /// What it answers.
    pub(super) fn run(&self, words: &[&str], env: &[(&str, &str)]) -> Output {
        self.command(words)
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    pub(super) fn ok(&self, words: &[&str]) -> String {
        let output = self.run(words, &[]);
        let said = String::from_utf8_lossy_owned(output.stderr);
        assert!(output.status.success(), "{words:?}: {said}");
        String::from_utf8_lossy_owned(output.stdout)
    }

    /// What it is refused with, the tree left as it was.
    pub(super) fn refused(&self, words: &[&str]) -> String {
        let before = files_under(&self.root());
        let output = self.run(words, &[]);
        assert!(!output.status.success(), "{words:?}");
        assert_eq!(files_under(&self.root()), before, "{words:?}");
        String::from_utf8_lossy_owned(output.stderr)
    }

    /// Where the `cargo` ran, the environment it was in and the words it was given.
    pub(super) fn given(&self) -> Vec<String> {
        let given = fs::read_to_string(self.dir.path().join("given")).unwrap();
        given.lines().map(str::to_owned).collect()
    }

    pub(super) fn lib(&self) -> String {
        fs::read_to_string(self.root().join(LIB)).unwrap()
    }

    pub(super) fn file(&self, name: &str) -> PathBuf {
        let path = format!("crates/migrations/sql/{name}.sql");
        self.root().join(path)
    }

    fn sql(&self, name: &str) -> String {
        fs::read_to_string(self.file(name)).unwrap()
    }
}

pub(super) fn list(names: &str) -> String {
    format!(
        "//! The migrations.\n\nuse nest_rs::orm::{{Migration, migrations}};\n\n\
         pub const MIGRATIONS: &[Migration] = migrations![{names}];\n"
    )
}

/// Today, `days` later, as a migration is dated.
fn day(days: i64) -> String {
    let day = chrono::Utc::now() + chrono::Duration::days(days);
    day.format("%Y%m%d").to_string()
}

const ADD: &str =
    "ALTER TABLE post ADD COLUMN slug text;\n\n-- down\nALTER TABLE post DROP COLUMN slug;\n";
const FILL: &str = "-- to write: the slug of each row\n-- UPDATE post SET slug = … WHERE slug IS NULL;\n\n-- down\n-- nothing to undo\n";
const DRAFTS: [(&str, &str); 2] = [
    ("000000_add_slug.sql", ADD),
    ("000001_fill_post_slug.sql", FILL),
];

#[test]
fn a_draft_is_dated_listed_and_written_as_the_app_drafted_it() {
    let workspace = Workspace::new("\n    \"20260101_000000_init\", // the first\n", &DRAFTS, 0);
    let answers = [
        "--rename", "post.a=b", "--drop", "post.c", "--drop", "post.d",
    ];
    let said = workspace.ok(&[&["add_slug", "--keep", "post.e"], &answers[..]].concat());

    let given = workspace.given();
    let (into, words): (Vec<_>, Vec<_>) = given[2..]
        .iter()
        .map(String::as_str)
        .partition(|word| word.contains("/."));
    assert_eq!(
        fs::canonicalize(workspace.root()).unwrap(),
        Path::new(&given[0])
    );
    assert_eq!(given[1], "development");
    let expected = "run -p seed --bin draft -- add_slug --into --rename post.a=b --keep post.e \
                    --drop post.c --drop post.d";
    assert_eq!(words.join(" "), expected);
    assert!(!Path::new(into[0]).exists(), "{into:?} is left");

    let (add, fill) = (
        format!("{}_000000_add_slug", day(0)),
        format!("{}_000001_fill_post_slug", day(0)),
    );
    assert_eq!(workspace.sql(&add), ADD);
    assert_eq!(workspace.sql(&fill), FILL);
    assert_eq!(
        workspace.lib(),
        list(&format!(
            "\n    \"20260101_000000_init\", // the first\n    \"{add}\",\n    \"{fill}\",\n"
        ))
    );
    assert_eq!(
        said,
        format!(
            "Post.slug: no column \"slug\"; added\n\n\
             Wrote 2 files, so that the app keeps running while each is applied\n  \
             + crates/migrations/sql/{add}.sql\n  \
             + crates/migrations/sql/{fill}.sql\n  \
             ~ crates/migrations/src/lib.rs\n\
             Left to you: write the SQL, then delete the `-- to write:` note, or the build is \
             refused:\n  \
             crates/migrations/sql/{fill}.sql:1: the slug of each row\n\
             Then: nestrs run db up\n"
        )
    );
}

#[test]
fn a_check_ends_with_the_code_of_the_app_and_writes_nothing() {
    for code in [0, 1] {
        let workspace = Workspace::new("", &DRAFTS, code);
        let before = files_under(&workspace.root());
        let output = workspace.run(&["--check"], &[]);
        assert_eq!(output.status.code(), Some(code));
        assert_eq!(output.stderr, b"");
        assert_eq!(
            workspace.given()[2..].join(" "),
            "run -p seed --bin draft -- --check"
        );
        assert_eq!(files_under(&workspace.root()), before);
    }
    let workspace = Workspace::new("", &DRAFTS, 0);
    for other in [
        &["add_slug"][..],
        &["--dry-run"],
        &["--keep", "post.title"],
        &["--empty"],
        &["--squash"],
    ] {
        let refused = workspace.refused(&[&["--check"], other].concat());
        assert!(refused.contains("cannot be used with"), "{refused}");
    }
    let refused = workspace.refused(&[]);
    assert!(refused.contains("<NAME>"), "{refused}");
}

#[test]
fn a_draft_stands_after_the_last_listed_whatever_the_day() {
    let tomorrow = day(1);
    let cases = [
        ("", format!("{}_000000_add_slug", day(0))),
        (
            &format!("\"{}_000004_b\"", day(0)),
            format!("{}_000005_add_slug", day(0)),
        ),
        (
            &format!("\"{tomorrow}_000000_ahead\""),
            format!("{tomorrow}_000001_add_slug"),
        ),
    ];
    for (names, written) in cases {
        let workspace = Workspace::new(names, &DRAFTS[..1], 0);
        let said = workspace.ok(&["add_slug"]);
        assert_eq!(workspace.sql(&written), ADD, "{names}");
        assert!(workspace.lib().contains(&format!("\"{written}\",\n]")));
        assert!(
            said.ends_with("Read them, then: nestrs run db up\n"),
            "{said}"
        );
    }

    let undated = Workspace::new("\"m2026_x\"", &DRAFTS[..1], 0);
    let refused = undated.refused(&["add_slug"]);
    let why = format!(
        "`{}_000000_add_slug` would stand before `m2026_x`, the last listed: the list is in the \
         order of its names",
        day(0)
    );
    assert!(refused.contains(&why), "{refused}");
}

#[test]
fn nothing_is_written_where_the_app_drafts_nothing_refuses_or_is_only_asked_to_show() {
    let asked = Workspace::new("", &DRAFTS, 1);
    let before = files_under(&asked.root());
    let output = asked.run(&["add_slug"], &[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stderr, b"");
    assert_eq!(files_under(&asked.root()), before);

    let agreed = Workspace::new("", &[], 0);
    let before = files_under(&agreed.root());
    let said = agreed.ok(&["add_slug"]);
    assert_eq!(said, "Post.slug: no column \"slug\"; added\n");
    assert_eq!(files_under(&agreed.root()), before);

    let shown = Workspace::new("", &DRAFTS[..1], 0);
    let before = files_under(&shown.root());
    let said = shown.ok(&["add_slug", "--dry-run"]);
    assert!(
        said.contains(&format!("-- {}_000000_add_slug.sql\n{ADD}", day(0))),
        "{said}"
    );
    assert_eq!(files_under(&shown.root()), before);
}

#[test]
fn the_app_drafts_in_development_and_never_where_the_shell_names_a_deployment() {
    for (declared, given) in [
        (None, "development"),
        (Some(""), "development"),
        (Some("dev"), "development"),
        (Some("test"), "test"),
    ] {
        let workspace = Workspace::new("", &[], 0);
        let mut env = vec![(ENV_PREFIX_VAR, "ACME")];
        env.extend(declared.map(|declared| ("ACME_ENV", declared)));
        assert!(workspace.run(&["add_slug"], &env).status.success());
        assert_eq!(workspace.given()[1], given, "{declared:?}");
    }
    for declared in ["production", "prod", "staging", "live"] {
        let workspace = Workspace::new("", &DRAFTS, 0);
        let env = [(ENV_PREFIX_VAR, "ACME"), ("ACME_ENV", declared)];
        let output = workspace.run(&["add_slug"], &env);
        assert!(!output.status.success(), "{declared}");
        let said = String::from_utf8_lossy_owned(output.stderr);
        let why = format!("nothing was written: `ACME_ENV` is `{declared}` here");
        assert!(said.contains(&why), "{said}");
        assert!(!workspace.dir.path().join("given").exists(), "the app ran");
    }
}

#[test]
fn an_empty_migration_is_written_without_the_app() {
    let workspace = Workspace::new("", &DRAFTS, 1);
    workspace.ok(&["add_slug", "--empty"]);
    let sql = workspace.sql(&format!("{}_000000_add_slug", day(0)));
    assert_eq!(
        sql,
        "-- to write: what applies it\n\n-- down\n-- to write: what undoes it; or, in place of \
         the line above, why it cannot be undone\n"
    );
    let refused = workspace.refused(&["other", "--empty", "--drop", "post.title"]);
    assert!(refused.contains("cannot be used with"), "{refused}");
}

#[test]
fn a_squash_takes_the_place_of_the_list_and_of_its_files() {
    let dump = "\\restrict nestrs\n\nSET lock_timeout = 0;\nCREATE TABLE public.post (n integer);\n\
         ALTER TABLE public.post OWNER TO me;\nCREATE USER MAPPING FOR me SERVER s OPTIONS (\n    \
         password 'hunter2'\n);\n";
    let squash = [
        ("dump.sql", dump),
        ("replaces.txt", "20260101_000000_a\n20260102_000000_b"),
        ("role.txt", "me"),
    ];
    let sql = "-- replaces 20260101_000000_a\n-- replaces 20260102_000000_b\n\n\
               CREATE TABLE public.post (n integer);\n\n\
               RESET search_path;\n\n\
               -- cannot be undone: it stands for 2 migrations\n";
    let old = ["20260101_000000_a", "20260102_000000_b"];
    let names = "\n    \"20260101_000000_a\", // first\n    \"20260102_000000_b\",\n";
    let listing = |names, drafts: &[(&str, &str)]| {
        let workspace = Workspace::new(names, drafts, 0);
        for name in old {
            let file = format!("crates/migrations/sql/{name}.sql");
            fs::write(workspace.root().join(file), "SELECT 1;\n").unwrap();
        }
        workspace
    };
    // The name of one listed: it leaves with the list.
    let (workspace, name) = (listing(names, &squash), format!("{}_000000_a", day(0)));
    let before = files_under(&workspace.root());
    let said = workspace.ok(&["a", "--squash", "--dry-run"]);
    assert!(said.contains(&format!("-- {name}.sql\n{sql}")), "{said}");
    let left_out = "\nLeft out, since each may hold a secret; give them to each database by hand:\n  \
                    CREATE USER MAPPING FOR me SERVER s OPTIONS (…)\n";
    assert!(said.contains(left_out), "{said}");
    assert!(!said.contains("hunter2"), "{said}");
    assert_eq!(files_under(&workspace.root()), before);

    // What the list was read from is what a squash replaces, and what a draft was made over.
    let lib = workspace.root().join(LIB);
    for edited in [&lib, &workspace.file(old[1])] {
        let was = fs::read_to_string(edited).unwrap();
        let cargo = workspace.dir.path().join("bin/cargo");
        let stub = fs::read_to_string(&cargo).unwrap();
        let writes = format!("printf '\\n' >> '{}'\nexit 0\n", edited.display());
        fs::write(&cargo, stub.replace("exit 0\n", &writes)).unwrap();
        for words in [&["a", "--squash"][..], &["c"]] {
            let output = workspace.run(words, &[]);
            let said = String::from_utf8_lossy(&output.stderr);
            let why = "nothing was written: the migrations were edited meanwhile: run it again";
            assert!(!output.status.success() && said.contains(why), "{said}");
            assert_eq!(fs::read_to_string(edited).unwrap(), was.clone() + "\n");
            fs::write(edited, &was).unwrap();
        }
        fs::write(&cargo, stub).unwrap();
    }
    assert_eq!(files_under(&workspace.root()), before);

    workspace.ok(&["a", "--squash"]);
    let given = workspace.given();
    assert_eq!(given[8..10], ["a", "--into"]);
    assert_eq!(given[11..], ["--squash"]);
    assert_eq!(workspace.sql(&name), sql);
    assert_eq!(workspace.lib(), list(&format!("\"{name}\"")));
    for name in old {
        let file = format!("crates/migrations/sql/{name}.sql");
        assert!(!workspace.root().join(&file).exists(), "{file} is left");
    }

    // None listed: what stands beside the list is no one's, and stays.
    let arriving = listing("", &squash);
    arriving.ok(&["schema", "--squash"]);
    assert_eq!(arriving.sql(&format!("{}_000000_schema", day(0))), sql);
    assert_eq!(arriving.sql(old[0]), "SELECT 1;\n");

    let broken = listing(names, &[("dump.sql", "COMMIT;\n"), squash[1], squash[2]]);
    let refused = broken.refused(&["schema", "--squash"]);
    let why = "nothing was written: what `pg_dump` says is no migration, which ";
    assert!(refused.contains(why), "{refused}");
    for flag in [
        &["--empty"][..],
        &["--drop", "post.title"],
        &["--new", "post"],
    ] {
        let refused = broken.refused(&[&["schema", "--squash"], flag].concat());
        assert!(refused.contains("cannot be used with"), "{refused}");
    }
}

#[test]
fn a_name_or_a_workspace_no_draft_is_of_is_refused_before_the_app_runs() {
    let listed = Workspace::new("\"20260101_000000_add_slug\"", &DRAFTS, 0);
    let refused = listed.refused(&["add_slug"]);
    let at = "crates/migrations/sql/20260101_000000_add_slug.sql";
    assert!(refused.contains(at), "{refused}");
    let or = "or take that one back: nestrs g migration add_slug --remove";
    assert!(refused.contains(or), "{refused}");
    let refused = listed.refused(&["nestrs_x"]);
    let own =
        "`nestrs_x` starts with `nestrs_`, which names the framework's own: take another name";
    assert!(refused.contains(own), "{refused}");

    fs::remove_file(listed.root().join("crates/seed/src/bin/draft.rs")).unwrap();
    let refused = listed.refused(&["add_title"]);
    let missing = "`crates/seed/src/bin/draft.rs` is missing, and the draft runs in it. It holds:\n\n\
                   use features as _;\n";
    assert!(refused.contains(missing), "{refused}");

    let two = list("") + "mod other { const B: &[Migration] = migrations![]; }\n";
    fs::write(listed.root().join(LIB), two).unwrap();
    let refused = listed.refused(&["add_title"]);
    let lists = "`crates/migrations/src/lib.rs` holds 2 lists `migrations![…]`, and a draft goes \
                 at the end of one: keep one";
    assert!(refused.contains(lists), "{refused}");
    assert!(!listed.dir.path().join("given").exists(), "the app ran");
}

#[test]
fn a_seaorm_list_takes_none_of_what_a_draft_is_answered_with() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    write_fake_migrations_crate(dir.path());
    let before = files_under(dir.path());
    for words in [
        &["add_x", "--empty"][..],
        &["add_x", "--squash"],
        &["add_x", "--drop", "post.title"],
        &["--check"],
    ] {
        let refused = run_err(dir.path(), &[&["g", "migration"], words].concat());
        let why = "belong to a list of SQL files, `migrations![…]`, and \
                   `crates/migrations/src/lib.rs` holds none";
        assert!(refused.contains(why), "{refused}");
    }
    assert_eq!(files_under(dir.path()), before);
}
