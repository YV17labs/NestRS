//! [`Upload`]: a file declared once, its size and its types, held alike by the edge receiving its
//! bytes and by the store a client sent them to.

use crate::__private::sentence::{FILE_EMPTY, FILE_TOO_LARGE, FILE_TYPE_REFUSED};
use crate::sentence::Sentence;
use crate::signature::{check_acceptable, content_type_of};
use crate::{Problem, code};

/// What `nest_rs::http::upload` declares on a struct: the file it receives.
pub trait Upload {
    /// The file, as its `#[file(…)]` declares it.
    const FILE: FileDeclaration;
}

/// The part a form sends a file under, how large the file may be, and the types it may be.
#[derive(Clone, Copy, Debug)]
pub struct FileDeclaration {
    part: &'static str,
    max_bytes: usize,
    accept: &'static [&'static str],
}

impl FileDeclaration {
    /// A file sent as `part`, of `max_bytes` at most and of one of the types `accept` names.
    ///
    /// # Panics
    ///
    /// When `max_bytes` is `0`, or `accept` is empty or names a type a file's bytes cannot show or
    /// one carrying scripts. Declared in a `const`, the panic is a compile error:
    ///
    /// ```compile_fail,E0080
    /// use nest_rs_core::FileDeclaration;
    ///
    /// const PAGE: FileDeclaration = FileDeclaration::new("page", 1024, &["text/html"]);
    /// ```
    #[track_caller]
    pub const fn new(
        part: &'static str,
        max_bytes: usize,
        accept: &'static [&'static str],
    ) -> Self {
        assert!(
            max_bytes > 0,
            "#[file] `max_bytes` is 0, which refuses every file"
        );
        assert!(
            !accept.is_empty(),
            "#[file] `accept` is empty, which refuses every file"
        );
        check_acceptable(accept);
        Self {
            part,
            max_bytes,
            accept,
        }
    }

    /// The name of the part holding it.
    pub const fn part(&self) -> &'static str {
        self.part
    }

    /// The most bytes it may hold.
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// The types it may be, read off its bytes.
    pub const fn accept(&self) -> &'static [&'static str] {
        self.accept
    }
}

/// The refusal of a file holding more than `file` takes: `413`.
pub fn file_too_large(file: &FileDeclaration) -> Problem {
    Problem::new(413, code::CONTENT_TOO_LARGE).__saying(Sentence::new(
        FILE_TOO_LARGE,
        [
            ("part", file.part.into()),
            ("max", file.max_bytes.to_string().into()),
        ],
    ))
}

/// The type the file starting with `head` shows, or its refusal where `file` does not take it.
pub fn file_type(file: &FileDeclaration, head: &[u8]) -> Result<&'static str, Problem> {
    if head.is_empty() {
        return Err(Problem::new(415, code::UNSUPPORTED_MEDIA_TYPE)
            .__saying(Sentence::new(FILE_EMPTY, [("part", file.part.into())])));
    }
    content_type_of(head)
        .filter(|shown| file.accept.contains(shown))
        .ok_or_else(|| file_type_refused(file))
}

/// The refusal of a file of no type `file` takes: `415`, saying nothing of what was sent.
pub fn file_type_refused(file: &FileDeclaration) -> Problem {
    Problem::new(415, code::UNSUPPORTED_MEDIA_TYPE).__saying(Sentence::new(
        FILE_TYPE_REFUSED,
        [
            ("part", file.part.into()),
            ("types", file.accept.join(", ").into()),
        ],
    ))
}
