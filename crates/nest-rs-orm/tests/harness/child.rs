//! `migrate` as a deployment runs it: a process of its own, over a folder of `.sql`
//! files, with its output, its signals and its exit code.

use std::ffi::OsStr;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use nest_rs_codegen::__private::{MigrationDown, MigrationFile, MigrationPart};
use nest_rs_config::{Environment, var_name};
use nest_rs_core::EnvPrefix;
use nest_rs_orm::__private::{Down, Migration, Part, Waits, run_migrate};

/// What the child reads: the folder, then the words and the waits.
const FOLDER: &str = "NEST_RS_ORM_CHILD_FOLDER";
const WORDS: &str = "NEST_RS_ORM_CHILD_WORDS";
pub(crate) const WAITS: &str = "NEST_RS_ORM_CHILD_WAITS";

/// libtest writes on the child's first line: what it printed itself follows this one.
pub(crate) const MARKER: &str = "NEST-RS-ORM-CHILD";

/// The app's `sql/`, written by the test.
pub(crate) struct Folder(tempfile::TempDir);

impl Folder {
    pub(crate) fn new(files: &[(&str, &str)]) -> Self {
        let folder = Self(tempfile::tempdir().expect("a folder"));
        for (name, text) in files {
            folder.write(name, text);
        }
        folder
    }

    pub(crate) fn write(&self, name: &str, text: &str) {
        std::fs::write(self.file(name), text).expect("a file");
    }

    pub(crate) fn path(&self) -> &Path {
        self.0.path()
    }

    pub(crate) fn file(&self, name: &str) -> PathBuf {
        self.path().join(format!("{name}.sql"))
    }

    /// `migrate` over this folder on the database at `url`, in development, writing text.
    pub(crate) fn on(&self, url: &str) -> Migrate {
        let set = |name: String, value: &str| (name, value.to_owned());
        Migrate(vec![
            set(FOLDER.to_owned(), &self.path().to_string_lossy()),
            set("RUST_LOG".to_owned(), "info"),
            set(Environment::var_name(), "development"),
            set(EnvPrefix::var("LOG_FORMAT"), "text"),
            set(var_name("database", "URL"), url),
        ])
    }
}

/// The variables a run starts with; the last one set under a name counts.
#[derive(Clone)]
pub(crate) struct Migrate(Vec<(String, String)>);

impl Migrate {
    pub(crate) fn var(mut self, name: String, value: &str) -> Self {
        self.0.push((name, value.to_owned()));
        self
    }

    pub(crate) fn words(self, words: &str) -> Self {
        self.var(WORDS.to_owned(), words)
    }

    pub(crate) fn start(&self, words: &str) -> Running {
        self.clone().words(words).start_test("child::the_command")
    }

    /// `test`, of this binary, in a process of its own.
    pub(crate) fn start_test(&self, test: &str) -> Running {
        let mut command = self.command(std::env::current_exe().expect("the test binary"));
        command.args(["--exact", test, "--nocapture"]);
        Running(command.spawn().expect("the child starts"))
    }

    /// `program`, given these variables, and its input and its output held by the test.
    pub(crate) fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .envs(self.0.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        command
    }

    /// What it printed, once it exited with `code`.
    #[track_caller]
    pub(crate) fn run(&self, words: &str, code: i32) -> String {
        self.start(words).exits(code)
    }
}

pub(crate) struct Running(pub(crate) Child);

impl Running {
    /// Its code, none where a signal killed it, and what it printed.
    pub(crate) fn end(mut self) -> (Option<i32>, String) {
        let mut printed = String::new();
        let mut stdout = self.0.stdout.take().expect("its output");
        stdout.read_to_string(&mut printed).expect("UTF-8");
        let code = self.0.wait().expect("its status").code();
        let (_, printed) = printed
            .split_once(&format!("{MARKER}\n"))
            .unwrap_or_else(|| panic!("the child ran no command: {printed}"));
        (code, printed.to_owned())
    }

    #[track_caller]
    pub(crate) fn exits(self, code: i32) -> String {
        let (exited, printed) = self.end();
        assert_eq!(exited, Some(code), "{printed}");
        printed
    }

    /// Send it the signal `name`, by the thread its command runs on: the kernel has the one it is sent by
    /// handle it, the main one in an app, where libtest gives a test one of its own. A thread that test
    /// starts takes its name, so it is the first of that name; before it, the main one.
    pub(crate) fn signal(&self, name: &str) {
        assert!(self.signalled(name), "SIG{name} was delivered");
    }

    /// The same, and whether it was still there to be sent it.
    pub(crate) fn signalled(&self, name: &str) -> bool {
        let tasks = std::fs::read_dir(format!("/proc/{}/task", self.0.id())).expect("it runs");
        let named_as_a_test = tasks.map(|task| task.expect("a thread")).filter(|task| {
            let named = std::fs::read_to_string(task.path().join("comm"));
            named.is_ok_and(|named| named.contains("::"))
        });
        let ids = named_as_a_test.map(|task| {
            let id = task.file_name().into_string().expect("a number");
            id.parse::<u32>().expect("a number")
        });
        let thread = ids.min().unwrap_or(self.0.id());
        let sent = Command::new("kill")
            .arg(format!("-{name}"))
            .arg(thread.to_string())
            .status()
            .expect("`kill` runs");
        sent.success()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the parent test hands the child what to run through the environment"
)]
pub(crate) fn given(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

#[test]
fn the_command() {
    if let Some(list) = given_list() {
        std::process::exit(command(list, given_words(), given_waits()).into());
    }
}

/// The words of its command.
pub(crate) fn given_words() -> Vec<String> {
    let words = given(WORDS).unwrap_or_default();
    words.split_whitespace().map(str::to_owned).collect()
}

/// The list a parent test hands this process, where one does.
pub(crate) fn given_list() -> Option<&'static [Migration]> {
    given(FOLDER).map(|folder| compiled(Path::new(&folder)))
}

pub(crate) fn given_waits() -> Waits {
    let Some(given) = given(WAITS) else {
        return Waits::default();
    };
    let mut millis = given
        .split(' ')
        .map(|millis| Duration::from_millis(millis.parse().expect("a wait")));
    let mut next = || millis.next().expect("each wait");
    Waits {
        lock: next(),
        say: next(),
        table: next(),
        stop: next(),
        answer: next(),
    }
}

#[nest_rs_core::main]
async fn command(list: &'static [Migration], words: Vec<String>, waits: Waits) -> u8 {
    println!("\n{MARKER}");
    run_migrate(list, &words, waits).await
}

/// What `migrations!` compiles under its variable, read from `folder` by the same reader.
pub(crate) fn compiled(folder: &Path) -> &'static [Migration] {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .expect("the folder")
        .map(|entry| entry.expect("a file").path())
        .collect();
    files.sort();
    let migrations: Vec<Migration> = files
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).expect("a file");
            let name = leaked(path.file_stem().expect("a name").to_string_lossy());
            if MigrationFile::is_unfinished(&text) {
                return Migration::unfinished(name);
            }
            let file = MigrationFile::read(&text).expect("a migration");
            Migration {
                name,
                unfinished: false,
                outside: file.outside,
                replaces: file
                    .replaces
                    .into_iter()
                    .map(leaked)
                    .collect::<Vec<_>>()
                    .leak(),
                up: part(file.up),
                down: match file.down {
                    MigrationDown::Sql(down) => Down::Sql(part(down)),
                    MigrationDown::Never { why } => Down::Never { why: leaked(why) },
                },
            }
        })
        .collect();
    migrations.leak()
}

fn part(part: MigrationPart) -> Part {
    Part {
        sql: leaked(part.sql),
        line: part.line,
        statements: part.statements.leak(),
    }
}

fn leaked(text: impl Into<String>) -> &'static str {
    text.into().leak()
}
