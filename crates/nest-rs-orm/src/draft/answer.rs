//! [`Answer`] — what the developer says of what no entity says any more.

use std::fmt;

/// One answer, each name as they typed it.
#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2, and each is a flag the command takes"
)]
pub enum Answer {
    /// The first is what the second is now.
    Rename(String, String),
    /// An entity's table that is missing is none of those that stand.
    New(String),
    /// It stays.
    Keep(String),
    /// It leaves, with what it holds.
    Drop(String),
    /// A type of labels takes the order of its enum.
    Reorder(String),
}

impl Answer {
    /// The rename `word` says, `post.title=heading`, cut at its last `=`: a name may hold one.
    pub(super) fn rename(word: &str) -> Option<Self> {
        let (old, new) = word.rsplit_once('=')?;
        (!old.is_empty() && !new.is_empty()).then(|| Self::Rename(old.into(), new.into()))
    }
}

/// The flag as a shell reads it: `--rename post.title=heading`.
impl fmt::Display for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (flag, word) = match self {
            Self::Rename(old, new) => ("rename", format!("{old}={new}")),
            Self::New(what) => ("new", what.clone()),
            Self::Keep(what) => ("keep", what.clone()),
            Self::Drop(what) => ("drop", what.clone()),
            Self::Reorder(what) => ("reorder", what.clone()),
        };
        write!(f, "--{flag} {}", shell(&word))
    }
}

/// `word` as a shell reads it back.
pub(super) fn shell(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '=');
    match word.chars().all(plain) {
        true => word.to_owned(),
        false => format!("'{}'", word.replace('\'', r"'\''")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_is_cut_at_its_last_sign_and_printed_as_a_shell_reads_it() {
        let cases = [
            ("post.title=heading", "--rename post.title=heading"),
            ("state.a=b=c", "--rename state.a=b=c"),
            (
                "state.in review=it's",
                r"--rename 'state.in review=it'\''s'",
            ),
        ];
        for (word, printed) in cases {
            let answer = Answer::rename(word).expect(word);
            assert_eq!(answer.to_string(), printed);
        }
        assert_eq!(
            Answer::rename("state.a=b=c"),
            Some(Answer::Rename("state.a=b".into(), "c".into()))
        );
        assert_eq!(
            ["", "a", "a=", "=b"].map(Answer::rename),
            [const { None }; 4]
        );
        assert_eq!(
            Answer::Drop("order.$x".into()).to_string(),
            "--drop 'order.$x'"
        );
    }
}
