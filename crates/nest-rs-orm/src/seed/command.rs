//! [`Command`] — what the binary was asked, read whole before anything is dialled.

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Command {
    /// The last seeder to run: all of them where none is named.
    pub(crate) until: Option<String>,
    /// The environment `--in` says.
    pub(crate) named: Option<String>,
}

/// What a word it does not take is answered: never quoted, since it may be a URL pasted
/// with its password.
const TAKES: &str = "seed takes [<seeder>] [--in <environment>]";

impl Command {
    pub(crate) fn read(words: &[String]) -> Result<Self, &'static str> {
        let (words, named) = match words {
            [words @ .., flag, named] if flag == "--in" => (words, Some(named.clone())),
            _ => (words, None),
        };
        let until = match words {
            [] => None,
            // Any other word is refused before the database is dialled.
            [until] if until.chars().all(|c| c.is_alphanumeric() || c == '_') => {
                Some(until.clone())
            }
            _ => return Err(TAKES),
        };
        Ok(Self { until, named })
    }

    /// It as it is typed, before its `--in`: a word that names no seeder is not said back.
    pub(crate) fn typed(&self, names_one: impl FnOnce(&str) -> bool) -> String {
        match self.until.as_deref().filter(|until| names_one(until)) {
            Some(until) => format!("seed {until}"),
            None => "seed".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &str) -> Result<Command, &'static str> {
        let words: Vec<String> = words.split_whitespace().map(str::to_owned).collect();
        Command::read(&words)
    }

    #[test]
    fn each_word_says_what_it_does() {
        for (words, until, named, typed) in [
            ("", None, None, "seed"),
            ("posts", Some("posts"), None, "seed posts"),
            ("s3cr3t", Some("s3cr3t"), None, "seed"),
            ("--in staging", None, Some("staging"), "seed"),
            (
                "posts --in production",
                Some("posts"),
                Some("production"),
                "seed posts",
            ),
        ] {
            let command = read(words).expect(words);
            assert_eq!(command.until.as_deref(), until, "{words}");
            assert_eq!(command.named.as_deref(), named, "{words}");
            let names_one = |word: &str| word == "posts";
            assert_eq!(command.typed(names_one), typed, "{words}");
        }
    }

    #[test]
    fn any_other_word_is_refused_with_the_list() {
        for words in [
            "orgs posts",
            "--in",
            "posts --in",
            "--in staging posts",
            "--in staging --in production",
            "--fresh",
            "postgres://app:s3cr3t@db/app",
        ] {
            assert_eq!(read(words), Err(TAKES), "{words}");
        }
    }
}
