//! [`MailFolder`] — where a mail is kept, or drawn by a test, to be looked at.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use nest_rs_core::error_message;

use crate::{TARGET, preview};

/// How many mails a folder keeps: the last ones sent to it.
const KEPT: usize = 200;

/// The list of the mails kept, which a browser opens.
const LIST: &str = "mails.html";

/// A folder its user alone reads, since a mail may hold a secret, and which the processes of an
/// app share, its worker beside its API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MailFolder(pub(crate) PathBuf);

impl MailFolder {
    /// `mail` in the target folder this process was built in: one for each binary and each
    /// test of a workspace.
    pub(crate) fn built_in() -> Option<Self> {
        let binary = std::env::current_exe().ok()?;
        let holding = |name| binary.ancestors().find(|it| it.join(name).is_file());
        // Cargo tags the target folder it makes, and locks each profile's in any.
        let target = holding("CACHEDIR.TAG").or_else(|| holding(".cargo-lock")?.parent())?;
        Some(Self(target.join("mail")))
    }

    pub(crate) fn list(&self) -> PathBuf {
        self.0.join(LIST)
    }

    /// This process's turn in the folder, which is made where there is none.
    pub(crate) fn turn(&self) -> io::Result<Turn<'_>> {
        let mut folder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.recursive(true).create(&self.0)?;
        // Never emptied: another process may hold it, and a link there leads elsewhere.
        let lock = self.0.join(".lock");
        let lock = private().create(true).truncate(false).open(lock)?;
        lock.lock()?;
        Ok(Turn {
            folder: self,
            _lock: lock,
        })
    }
}

/// A turn in a folder, over once it is dropped: no other process writes there meanwhile.
pub(crate) struct Turn<'a> {
    folder: &'a MailFolder,
    _lock: File,
}

impl Turn<'_> {
    /// Write `content` as `name` in one step, so that a browser reads a whole page.
    pub(crate) fn write(&self, name: &str, content: &[u8]) -> io::Result<PathBuf> {
        let MailFolder(folder) = self.folder;
        let (new, path) = (folder.join(".new"), folder.join(name));
        removed(&new)?;
        // Not opened through what another user of the machine may put there.
        private().create_new(true).open(&new)?.write_all(content)?;
        fs::rename(new, &path)?;
        Ok(path)
    }

    /// Put `row`, if any, first in the list, and let go of the mails past the last it keeps.
    pub(crate) fn keep(&self, row: Option<&str>) -> io::Result<()> {
        let listed = match fs::read_to_string(self.folder.list()) {
            Ok(listed) => listed,
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            Err(error) => {
                tracing::warn!(
                    target: TARGET,
                    list = %self.folder.list().display(),
                    error = %error_message(&error),
                    "the list of the mails kept cannot be read, and starts again",
                );
                String::new()
            }
        };
        // Kept again by each attempt at it, a mail is listed once.
        let new = row.and_then(name);
        let rows = listed
            .lines()
            .filter(|row| name(row).is_some_and(|known| Some(known) != new));
        let mut rows: Vec<&str> = row.into_iter().chain(rows).collect();
        let gone = rows.split_off(rows.len().min(KEPT));
        for name in gone.into_iter().filter_map(name) {
            for kind in ["eml", "html"] {
                removed(&self.folder.0.join(format!("{name}.{kind}")))?;
            }
        }
        self.write(LIST, preview::list(&rows).as_bytes())?;
        Ok(())
    }
}

/// What the files of the mail `row` lists are named by, where it is a name and no path.
fn name(row: &str) -> Option<&str> {
    let name = row.strip_prefix(preview::ROW)?.split('"').next()?;
    let is_named = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    name.bytes().all(is_named).then_some(name)
}

/// Remove the file at `path`, if any.
fn removed(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// How a file its user alone reads is written.
fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.write(true);
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_the_last_mails_it_kept_and_each_once() {
        let held = tempfile::tempdir().expect("a folder");
        let folder = MailFolder(held.path().join("mail"));
        let keep = |at: usize| {
            let turn = folder.turn().expect("its turn");
            turn.write(&format!("{at}.eml"), b"kept").expect("written");
            turn.keep(Some(&format!("{}{at}\"></tr>", preview::ROW)))
                .expect("listed");
        };
        (0..KEPT + 2).for_each(keep);
        keep(KEPT);
        let listed = fs::read_to_string(folder.list()).expect("a list");
        let rows = listed
            .lines()
            .filter_map(|line| line.strip_prefix(preview::ROW));
        let rows: Vec<&str> = rows.filter_map(|row| row.split('"').next()).collect();
        assert_eq!(rows.len(), KEPT);
        assert_eq!(
            (rows[..3].join(" "), rows[KEPT - 1]),
            ("200 201 199".to_owned(), "2")
        );
        let is_kept = |at: usize| folder.0.join(format!("{at}.eml")).exists();
        assert_eq!([0, 1, 2].map(is_kept), [false, false, true]);
    }

    /// A folder another user of the machine, or an older release, wrote in.
    #[test]
    #[cfg(unix)]
    fn a_folder_leads_to_no_file_out_of_it() {
        let held = tempfile::tempdir().expect("a folder");
        let folder = MailFolder(held.path().join("mail"));
        let victim = held.path().join("victim.html");
        let names = std::iter::once("../victim".to_owned());
        let names = names.chain((0..KEPT).map(|at| at.to_string()));
        let row = |name: String| format!("{}{name}\"></tr>", preview::ROW);
        let rows: Vec<String> = names.map(row).rev().collect();
        fs::create_dir(&folder.0).expect("made");
        fs::write(folder.list(), rows.join("\n")).expect("listed");
        fs::write(&victim, "whole").expect("written");
        for name in [".new", ".lock"] {
            std::os::unix::fs::symlink(&victim, folder.0.join(name)).expect("linked");
        }
        let turn = folder.turn().expect("its turn");
        turn.keep(Some(&row("new".to_owned()))).expect("listed");
        assert_eq!(fs::read_to_string(&victim).expect("there"), "whole");
        let listed = fs::read_to_string(folder.list()).expect("a list");
        assert!(!listed.contains("victim"), "{listed}");

        fs::write(folder.list(), b"\xff").expect("no text");
        turn.keep(Some(&row("next".to_owned()))).expect("listed");
        let listed = fs::read_to_string(folder.list()).expect("a list");
        assert!(listed.contains("next"), "{listed}");
    }
}
