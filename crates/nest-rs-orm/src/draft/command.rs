//! [`Command`] — what the binary was asked, read whole before anything is dialled.

use std::path::PathBuf;

use super::answer::Answer;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    /// Write what the entities say and no migration makes.
    Draft {
        /// The name of the first file.
        name: String,
        /// The folder the files are written in.
        into: PathBuf,
        answers: Vec<Answer>,
    },
    /// Say whether it would write one, and write none.
    Check,
    /// Write what one migration in place of them all is made of.
    Squash { into: PathBuf },
}

/// What a word it does not take is answered: never quoted, since it may be a URL pasted with its
/// password.
pub(super) const TAKES: &str = "draft takes <name> --into <folder> [--squash | [--rename <old>=<new>]… \
                                [--new <table>]… [--keep <what>]… [--drop <what>]… \
                                [--reorder <what>]…], or --check alone";

impl Command {
    pub(super) fn read(words: &[String]) -> Result<Self, &'static str> {
        let (name, flags) = words.split_first().ok_or(TAKES)?;
        if name == "--check" && flags.is_empty() {
            return Ok(Self::Check);
        }
        let (mut into, mut squash, mut answers) = (None, false, Vec::new());
        let mut flags = flags.iter();
        while let Some(flag) = flags.next() {
            if flag == "--squash" {
                squash = true;
                continue;
            }
            let word = flags.next().ok_or(TAKES)?;
            match flag.as_str() {
                "--into" if into.is_none() => into = Some(PathBuf::from(word)),
                "--rename" => answers.push(Answer::rename(word).ok_or(TAKES)?),
                "--new" => answers.push(Answer::New(word.clone())),
                "--keep" => answers.push(Answer::Keep(word.clone())),
                "--drop" => answers.push(Answer::Drop(word.clone())),
                "--reorder" => answers.push(Answer::Reorder(word.clone())),
                _ => return Err(TAKES),
            }
        }
        // It names a file.
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        if name.is_empty() || name.starts_with('-') || !name.chars().all(plain) {
            return Err(TAKES);
        }
        let (name, into) = (name.clone(), into.ok_or(TAKES)?);
        match (squash, answers.is_empty()) {
            (false, _) => Ok(Self::Draft {
                name,
                into,
                answers,
            }),
            (true, true) => Ok(Self::Squash { into }),
            (true, false) => Err(TAKES),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &[&str]) -> Result<Command, &'static str> {
        let words: Vec<_> = words.iter().map(ToString::to_string).collect();
        Command::read(&words)
    }

    #[test]
    fn each_answer_is_read_in_its_order() {
        let read = read(&[
            "add_slug",
            "--rename",
            "state.in review=it's",
            "--into",
            "/tmp/a b",
            "--keep",
            "post.title",
            "--drop",
            "--odd",
            "--reorder",
            "state",
            "--new",
            "badge",
        ]);
        let answers = vec![
            Answer::Rename("state.in review".into(), "it's".into()),
            Answer::Keep("post.title".into()),
            Answer::Drop("--odd".into()),
            Answer::Reorder("state".into()),
            Answer::New("badge".into()),
        ];
        let command = Command::Draft {
            name: "add_slug".into(),
            into: "/tmp/a b".into(),
            answers,
        };
        assert_eq!(read, Ok(command));
    }

    #[test]
    fn a_squash_is_answered_nothing() {
        for words in [["--squash", "--into", "/a"], ["--into", "/a", "--squash"]] {
            let squash = Command::Squash { into: "/a".into() };
            assert_eq!(read(&[&["schema"], &words[..]].concat()), Ok(squash));
        }
    }

    #[test]
    fn a_check_is_asked_alone() {
        assert_eq!(read(&["--check"]), Ok(Command::Check));
    }

    #[test]
    fn a_word_it_does_not_take_is_answered_by_those_it_takes() {
        for words in [
            &[][..],
            &["add_slug"],
            &["--into", "/tmp"],
            &["../add_slug", "--into", "/tmp"],
            &["add_slug", "--into"],
            &["add_slug", "--into", "/tmp", "--into", "/tmp"],
            &["add_slug", "--into", "/tmp", "--rename", "title"],
            &["add_slug", "--into", "/tmp", "--squash", "--drop", "a"],
            &["add_slug", "--into", "/tmp", "--check"],
            &["--check", "--drop", "a"],
            &["add_slug", "--into", "/tmp", "postgres://user:secret@host"],
        ] {
            assert_eq!(read(words), Err(TAKES), "{words:?}");
        }
    }
}
