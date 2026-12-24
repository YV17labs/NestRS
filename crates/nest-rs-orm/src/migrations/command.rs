//! [`Command`] — what the binary was asked, read whole before anything is dialled.

use std::num::NonZeroUsize;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Print where each migration stands.
    Status,
    /// Print what [`Change::Up`] would run.
    DryUp {
        to: Option<String>,
    },
    /// Print what [`Change::Down`] would run.
    DryDown {
        steps: NonZeroUsize,
    },
    Change(Change),
}

/// What changes the database, under the lock.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Apply what is pending, `to` this one included.
    Up { to: Option<String> },
    /// Undo the last `steps` applied. Here and below, `named` is the environment `--in` says.
    Down {
        steps: NonZeroUsize,
        named: Option<String>,
    },
    /// Drop every table, then apply every migration.
    Fresh { named: Option<String> },
    /// Undo every migration, then apply them again.
    Refresh { named: Option<String> },
    /// Undo every migration.
    Reset { named: Option<String> },
}

/// What a word it does not take is answered: never quoted, since it may be a URL pasted
/// with its password.
const TAKES: &str = "migrate takes up [--to <name>] [--dry-run], down [N] [--dry-run | --in <environment>], status, or fresh, refresh or reset [--in <environment>]";

impl Command {
    /// Whether it may start from a database that does not exist yet.
    pub(crate) fn creates(&self) -> bool {
        matches!(
            self,
            Self::Change(Change::Up { .. } | Change::Fresh { .. } | Change::Refresh { .. })
        )
    }

    pub(crate) fn read(words: &[String]) -> Result<Self, &'static str> {
        let words = words.iter().map(String::as_str);
        let (dry, words): (Vec<_>, Vec<_>) = words.partition(|word| *word == "--dry-run");
        let (words, named) = match words[..] {
            [ref words @ .., "--in", named] => (words, Some(named.to_owned())),
            _ => (&words[..], None),
        };
        let change = match *words {
            ["status"] if dry.is_empty() && named.is_none() => return Ok(Self::Status),
            ["up"] if named.is_none() => Change::Up { to: None },
            ["up", "--to", name] if named.is_none() => Change::Up {
                to: Some(name.to_owned()),
            },
            ["down"] => Change::Down {
                steps: NonZeroUsize::MIN,
                named,
            },
            ["down", steps] => Change::Down {
                steps: steps.parse().ok().ok_or(TAKES)?,
                named,
            },
            ["fresh"] => Change::Fresh { named },
            ["refresh"] => Change::Refresh { named },
            ["reset"] => Change::Reset { named },
            _ => return Err(TAKES),
        };
        match (dry.len(), change) {
            (0, change) => Ok(Self::Change(change)),
            (1, Change::Up { to }) => Ok(Self::DryUp { to }),
            (1, Change::Down { steps, named: None }) => Ok(Self::DryDown { steps }),
            _ => Err(TAKES),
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
        let count = |steps| NonZeroUsize::new(steps).expect("a count");
        let down = |steps| {
            Command::Change(Change::Down {
                steps: count(steps),
                named: None,
            })
        };
        let named = || Some("20260101_000000_create_post".to_owned());
        for (words, command) in [
            ("up", Command::Change(Change::Up { to: None })),
            ("status", Command::Status),
            ("up --dry-run", Command::DryUp { to: None }),
            (
                "up --dry-run --to 20260101_000000_create_post",
                Command::DryUp { to: named() },
            ),
            ("down 2 --dry-run", Command::DryDown { steps: count(2) }),
            (
                "down 2 --in staging",
                Command::Change(Change::Down {
                    steps: count(2),
                    named: Some("staging".to_owned()),
                }),
            ),
            (
                "fresh --in production",
                Command::Change(Change::Fresh {
                    named: Some("production".to_owned()),
                }),
            ),
            ("refresh", Command::Change(Change::Refresh { named: None })),
            ("reset", Command::Change(Change::Reset { named: None })),
            (
                "up --to 20260101_000000_create_post",
                Command::Change(Change::Up { to: named() }),
            ),
            ("down", down(1)),
            ("down 3", down(3)),
        ] {
            assert_eq!(read(words), Ok(command), "{words}");
        }
    }

    #[test]
    fn any_other_word_is_refused_with_the_list() {
        for words in [
            "",
            "Up",
            "up 3",
            "up --to",
            "up --to a b",
            "up up",
            "down 0",
            "down -1",
            "down x",
            "down 1 2",
            "status --dry-run",
            "status --in production",
            "up --in production",
            "fresh --dry-run",
            "fresh --in",
            "fresh 2",
            "down --in production --dry-run",
            "up --dry-run --dry-run",
            "postgres://app:s3cr3t@db/app",
        ] {
            assert_eq!(read(words), Err(TAKES), "{words}");
        }
    }
}
