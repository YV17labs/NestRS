//! One migration, as `migrations!` compiles it from its file.

use aws_lc_rs::digest::{SHA256, SHA256_OUTPUT_LEN, digest};
use nest_rs_core::__private::hex;

/// One change of the database, read from `sql/<name>.sql`.
#[derive(Clone, Copy, Debug)]
pub struct Migration {
    /// Its file's name, without `.sql`: what the database records it under.
    pub name: &'static str,
    /// Its file still has a line to write: a binary that lists one answers `status`, and does nothing
    /// else.
    pub unfinished: bool,
    /// Neither part runs in a transaction, and each is one statement at most.
    pub outside: bool,
    /// Each migration it stands for: a database that holds them all records it, and runs nothing.
    pub replaces: &'static [&'static str],
    /// What applies it.
    pub up: Part,
    /// What undoes it.
    pub down: Down,
}

impl Migration {
    /// The one named `name`, whose file still has a line to write.
    pub const fn unfinished(name: &'static str) -> Self {
        Self {
            name,
            unfinished: true,
            outside: false,
            replaces: &[],
            up: Part {
                sql: "",
                line: 1,
                statements: &[],
            },
            down: Down::Never {
                why: "a line is left to write",
            },
        }
    }

    /// The SHA-256 of what applies it: a corrected `down` says nothing.
    pub(crate) fn checksum(&self) -> String {
        let of = digest(&SHA256, self.up.sql.trim().as_bytes());
        hex(of.as_ref(), &mut [0; 2 * SHA256_OUTPUT_LEN]).to_owned()
    }

    /// The SQL undoing it, where there is any.
    pub(crate) fn undone_by(&'static self) -> Option<&'static Part> {
        match &self.down {
            Down::Sql(part) if !part.statements.is_empty() => Some(part),
            _ => None,
        }
    }
}

/// One part of a migration's file, as written.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    /// Its text, comments included.
    pub sql: &'static str,
    /// The file's line it begins on, from 1.
    pub line: usize,
    /// Each statement's first byte in `sql`, and the byte after its last.
    pub statements: &'static [(usize, usize)],
}

impl Part {
    /// The file's line `byte` is on.
    pub(crate) fn line_of(&self, byte: usize) -> usize {
        self.line + self.sql[..byte].matches('\n').count()
    }
}

/// How a migration is undone.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Down {
    /// By this SQL; one holding no statement means there is nothing to undo.
    Sql(Part),
    /// Never.
    Never {
        /// What whoever runs `down` reads.
        why: &'static str,
    },
}
