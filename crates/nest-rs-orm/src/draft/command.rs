//! [`Command`] — what the binary was asked, read whole before anything is dialled.

use std::path::PathBuf;

use super::answer::Answer;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Command {
    /// The name of the first file.
    pub(super) name: String,
    /// The folder the files are written in.
    pub(super) into: PathBuf,
    pub(super) answers: Vec<Answer>,
}

/// What a word it does not take is answered: never quoted, since it may be a URL pasted with its
/// password.
pub(super) const TAKES: &str = "draft takes <name> --into <folder> [--rename <old>=<new>]… \
                                [--new <table>]… [--keep <what>]… [--drop <what>]… \
                                [--reorder <what>]…";

impl Command {
    pub(super) fn read(words: &[String]) -> Result<Self, &'static str> {
        let (name, flags) = words.split_first().ok_or(TAKES)?;
        let (mut into, mut answers) = (None, Vec::new());
        for flag in flags.chunks(2) {
            let [flag, word] = flag else {
                return Err(TAKES);
            };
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
        Ok(Self {
            name: name.clone(),
            into: into.ok_or(TAKES)?,
            answers,
        })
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
        let command = Command {
            name: "add_slug".into(),
            into: "/tmp/a b".into(),
            answers,
        };
        assert_eq!(read, Ok(command));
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
            &["add_slug", "--into", "/tmp", "postgres://user:secret@host"],
        ] {
            assert_eq!(read(words), Err(TAKES), "{words:?}");
        }
    }
}
