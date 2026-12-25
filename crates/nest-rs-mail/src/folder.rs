//! [`MailFolder`] — where a mail is kept, or drawn by a test, to be looked at.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::path::PathBuf;

use crate::preview;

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
        let lock = private(self.0.join(".lock"))?;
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
        private(new.clone())?.write_all(content)?;
        fs::rename(new, &path)?;
        Ok(path)
    }

    /// Put `row` first in the list, and let go of the mails past the last it keeps.
    pub(crate) fn keep(&self, row: &str) -> io::Result<()> {
        let listed = match fs::read_to_string(self.folder.list()) {
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            listed => listed?,
        };
        let name = |row: &str| row.split('"').nth(1).map(str::to_owned);
        // Kept again by each attempt at it, a mail is listed once.
        let rows = listed
            .lines()
            .filter(|line| line.starts_with(preview::ROW) && name(line) != name(row));
        let mut rows: Vec<&str> = std::iter::once(row).chain(rows).collect();
        for gone in rows
            .split_off(rows.len().min(KEPT))
            .into_iter()
            .filter_map(name)
        {
            for kind in ["eml", "html"] {
                match fs::remove_file(self.folder.0.join(format!("{gone}.{kind}"))) {
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    removed => removed?,
                }
            }
        }
        self.write(LIST, preview::list(&rows).as_bytes())?;
        Ok(())
    }
}

/// The file at `path`, empty, which its user alone reads.
fn private(path: PathBuf) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.write(true).create(true).truncate(true).open(path)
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
            turn.keep(&format!("{}{at}\"></tr>", preview::ROW))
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
}
