//! [`Material`] — a variable's value as the deployment gave it, inline or through
//! the file its `<KEY>_FILE` names, and [`read_material`], the one bounded reader
//! for such a file.

use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::error::ConfigError;

/// The most a `<KEY>_FILE` is read for — a bound on a path naming `/dev/zero` or
/// a log file by mistake.
pub(crate) const MAX_MATERIAL_BYTES: u64 = 1024 * 1024;

/// The bytes read for one key through
/// [`ConfigService::material`](crate::ConfigService::material), and the file they
/// came from when the deployment named a path — what a reloading consumer
/// watches. `Debug` shows the path and the length, never the bytes.
#[derive(Clone)]
#[non_exhaustive]
pub struct Material {
    /// The material, as read.
    pub bytes: Vec<u8>,
    /// The file the bytes were read from, as the variable named it with
    /// surrounding whitespace trimmed; `None` when they were inline.
    pub path: Option<PathBuf>,
}

impl Material {
    /// `bytes` given inline, as a value pinned in code is: read from no file.
    pub fn inline(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
            path: None,
        }
    }

    /// The file `path` names, read through [`read_material`]: for a variable a
    /// specification defines as a path, where no `_FILE` spelling exists.
    pub fn from_file(path: &Path) -> io::Result<Self> {
        Ok(Self {
            bytes: read_material(path)?,
            path: Some(path.to_path_buf()),
        })
    }
}

impl fmt::Debug for Material {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Material")
            .field("bytes", &format_args!("<{} bytes>", self.bytes.len()))
            .field("path", &self.path)
            .finish()
    }
}

/// Read `path` if it is a regular file (symlinks followed — a Kubernetes secret
/// mount is one) of at most a mebibyte: the one reader for a value a deployment
/// names by path.
pub fn read_material(path: &Path) -> io::Result<Vec<u8>> {
    read_bounded(path, MAX_MATERIAL_BYTES)
}

/// Read `path` as [`read_material`] does, of at most `most` bytes: for a file that is no
/// value, whose reader knows how large it may be.
///
/// Opening a FIFO blocks forever, so on unix the file is opened **non-blocking**
/// and its kind checked on the handle, closing the look-then-open race; other
/// platforms only narrow it, checking the path before opening and the handle after.
pub fn read_bounded(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(not(unix))]
    let file = {
        if !std::fs::metadata(path)?.is_file() {
            return Err(not_a_regular_file());
        }
        std::fs::File::open(path)?
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(not_a_regular_file());
    }
    bounded(file, metadata.len(), most)
}

/// What `file` holds, `declared` bytes by its own account: held to `most` on that account,
/// before a byte is read, and again as they come, since a file may declare none, or grow.
fn bounded(file: impl Read, declared: u64, most: u64) -> io::Result<Vec<u8>> {
    let too_large = || {
        io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("the file is larger than {most} bytes"),
        )
    };
    if declared > most {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(usize::try_from(declared).unwrap_or_default())?;
    file.take(most + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > most {
        return Err(too_large());
    }
    Ok(bytes)
}

/// The bytes of `path`, the file `var` names.
pub(crate) fn read_named(var: &str, path: &Path) -> Result<Vec<u8>, ConfigError> {
    read_material(path).map_err(|source| ConfigError::File {
        var: var.to_owned(),
        source,
    })
}

#[cfg(all(test, unix))]
#[expect(
    clippy::let_underscore_must_use,
    reason = "the swapper and the watchdog are best-effort threads"
)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;

    /// A path flipped between a regular file and a FIFO while it is read: a
    /// check made before opening can be passed by the file and the open then
    /// land on the pipe, which blocks forever. The watchdog turns a hang into a
    /// failure instead of a stuck suite.
    #[test]
    fn a_path_swapped_to_a_fifo_never_blocks_the_read() {
        let scratch = tempfile::tempdir().expect("a scratch directory");
        let dir = scratch.path().to_path_buf();
        let regular = dir.join("regular.pem");
        std::fs::write(&regular, "material").expect("write");
        let fifo = dir.join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "a FIFO to swap in");
        let link = dir.join("link");
        std::os::unix::fs::symlink(&regular, &link).expect("symlink");

        let stop = Arc::new(AtomicBool::new(false));
        let swapper = {
            let (stop, dir, link) = (Arc::clone(&stop), dir.clone(), link.clone());
            std::thread::spawn(move || {
                let staged = dir.join("link.staged");
                while !stop.load(Ordering::Relaxed) {
                    for target in [&fifo, &regular] {
                        let _ = std::fs::remove_file(&staged);
                        let _ = std::os::unix::fs::symlink(target, &staged);
                        let _ = std::fs::rename(&staged, &link);
                    }
                }
            })
        };
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let link = link.clone();
            std::thread::spawn(move || {
                for _ in 0..2_000 {
                    if let Ok(bytes) = read_material(&link) {
                        assert_eq!(bytes, b"material", "only the regular file is ever read");
                    }
                }
                let _ = tx.send(());
            });
        }
        let outcome = rx.recv_timeout(Duration::from_secs(20));
        stop.store(true, Ordering::Relaxed);
        let _ = swapper.join();
        outcome.expect("every read returns while the path is swapped to a FIFO");
    }

    /// A file no byte of which may be read.
    struct Unread;

    impl Read for Unread {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("a byte was read"))
        }
    }

    #[test]
    fn a_file_declaring_more_than_its_ceiling_is_refused_unread() {
        let refused = bounded(Unread, 5, 4).expect_err("over the ceiling");
        assert_eq!(refused.kind(), io::ErrorKind::FileTooLarge);
        assert_eq!(refused.to_string(), "the file is larger than 4 bytes");
    }

    #[test]
    fn a_file_is_read_up_to_its_ceiling_whatever_it_declares() {
        assert_eq!(
            bounded(&b"four"[..], 4, 4).expect("at the ceiling"),
            b"four"
        );
        for declared in [0, 4] {
            let refused = bounded(&b"fives"[..], declared, 4).expect_err("over the ceiling");
            assert_eq!(refused.kind(), io::ErrorKind::FileTooLarge, "{declared}");
        }
    }

    #[test]
    fn a_file_takes_the_memory_it_declares_and_no_more() {
        let file = vec![7; 100_000];
        let read = bounded(&file[..], 100_000, 1_000_000).expect("under the ceiling");
        assert_eq!((read.len(), read.capacity()), (100_000, 100_000));
    }
}

fn not_a_regular_file() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "not a regular file — a directory, a device or a pipe",
    )
}
