//! A template's file, and a place in it, said as rustc says one.

use std::cell::RefCell;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A template as read.
#[derive(Clone)]
pub(crate) struct File {
    /// Its path as rustc prints one, from the folder cargo runs it in.
    pub(crate) path: PathBuf,
    pub(crate) text: String,
    /// Whether what a mail client drops is left to who wrote it: a page of its own, and
    /// the framework's frame.
    pub(crate) is_free: bool,
}

impl File {
    pub(crate) fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(&self.path)
    }
}

/// A stretch of a template.
#[derive(Clone)]
pub(crate) struct At {
    pub(crate) file: Rc<File>,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// What a template does wrong, and where.
pub(crate) struct Refused {
    at: At,
    said: String,
}

pub(crate) type Read<T> = Result<T, Refused>;

/// All a mail's templates do wrong, said at once.
#[derive(Default)]
pub(crate) struct Refusals(RefCell<Vec<String>>);

impl Refusals {
    /// Keep `refused`, once: a style is read at each element it names, and a layout in each
    /// language.
    pub(crate) fn say(&self, refused: impl ToString) {
        let (refused, mut kept) = (refused.to_string(), self.0.borrow_mut());
        if !kept.contains(&refused) {
            kept.push(refused);
        }
    }

    /// What `read` holds, or nothing with its refusal kept.
    pub(crate) fn kept<T>(&self, read: Read<T>) -> Option<T> {
        read.map_err(|refused| self.say(refused)).ok()
    }

    pub(crate) fn take(&self) -> Vec<String> {
        self.0.take()
    }
}

impl At {
    pub(crate) fn whole(file: &Rc<File>) -> Self {
        Self {
            file: Rc::clone(file),
            start: 0,
            end: file.text.len(),
        }
    }

    pub(crate) fn start(file: &Rc<File>) -> Self {
        Self {
            end: 0,
            ..Self::whole(file)
        }
    }

    /// What stands there.
    pub(crate) fn said(&self) -> &str {
        &self.file.text[self.start..self.end]
    }

    /// The bytes `start..end` of what stands there, without the spaces around them.
    pub(crate) fn part(&self, start: usize, end: usize) -> Self {
        let part = &self.said()[start..end];
        let start = self.start + start + part.len() - part.trim_start().len();
        Self {
            file: Rc::clone(&self.file),
            start,
            end: start + part.trim().len(),
        }
    }

    /// Its line and its column, each from 1.
    pub(crate) fn line_column(&self) -> (usize, usize) {
        let before = &self.file.text[..self.start];
        let line = before.rsplit('\n').next().unwrap_or(before);
        (before.matches('\n').count() + 1, line.chars().count() + 1)
    }

    pub(crate) fn refused(&self, said: impl Into<String>) -> Refused {
        Refused {
            at: self.clone(),
            said: said.into(),
        }
    }
}

/// `src/posts/digest.html:4:12`.
impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (line, column) = self.line_column();
        write!(f, "{}:{line}:{column}", self.file.path.display())
    }
}

/// The sentence, then the line of the template it is about, drawn as rustc draws one.
impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { at, said } = self;
        let (line, column) = at.line_column();
        let source = at.file.text.lines().nth(line - 1).unwrap_or_default();
        let marked = at.said().lines().next().unwrap_or_default().chars().count();
        let gutter = " ".repeat(line.to_string().len());
        write!(
            f,
            "{said}\n{gutter}--> {at}\n{gutter} |\n{line} | {source}\n{gutter} | {}{}",
            " ".repeat(column - 1),
            "^".repeat(marked.max(1)),
        )
    }
}
