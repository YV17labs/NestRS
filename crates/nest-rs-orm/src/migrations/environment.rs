//! Whose a database is, by the environment each migration was applied in, and what must be
//! named to destroy it, or to write demonstration rows there.

use nest_rs_config::Environment;
use sqlx::AssertSqlSafe;

use super::record::{HELD, OTHER_RECORDS, Record};
#[cfg(feature = "seed")]
use super::record::{OWNER, READ};
use super::run::Run;
use super::session::{Halt, Session};
use crate::ended::Ended;

/// From the least to the most to lose. One it does not hold ranks above them all.
const ORDER: [Environment; 4] = [
    Environment::Development,
    Environment::Test,
    Environment::Staging,
    Environment::Production,
];

fn rank(environment: Environment) -> usize {
    let at = ORDER.iter().position(|one| *one == environment);
    at.unwrap_or(ORDER.len())
}

pub(crate) fn higher(one: Environment, other: Environment) -> Environment {
    if rank(one) > rank(other) { one } else { other }
}

impl Record {
    /// Where it was applied. A word not known is production.
    pub(crate) fn environment(&self) -> Environment {
        read_as(&self.environment)
    }
}

/// The environment a record writes as `word`.
fn read_as(word: &str) -> Environment {
    let known = ORDER.iter().find(|one| one.as_str() == word);
    known.copied().unwrap_or(Environment::Production)
}

/// The last applied of `records` in the highest environment among them.
pub(crate) fn highest<'a>(records: impl Iterator<Item = &'a Record>) -> Option<&'a Record> {
    records.max_by_key(|record| rank(record.environment()))
}

/// What the database says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FoundEnvironment {
    /// No row: nothing to lose.
    Nothing,
    /// Rows, and no record of who made all of them.
    Undeclared,
    /// The highest one a migration was applied in.
    Applied(Environment),
}

impl FoundEnvironment {
    /// By its `records`, and where there is none, by whether it holds rows.
    pub(crate) async fn of(session: &mut Session, records: &[Record]) -> Result<Self, Halt> {
        Ok(match highest(records.iter()) {
            Some(record) => Self::Applied(record.environment()),
            None if session.holds(HELD).await? => Self::Undeclared,
            None => Self::Nothing,
        })
    }

    /// The same of all it holds, for what reaches past the session's own schema: the highest its
    /// other schemas' records say too, and where one says none, or may not be read, nothing says
    /// whose the whole is.
    pub(crate) async fn whole(self, session: &mut Session) -> Result<Self, Halt> {
        let others: Vec<(Option<String>,)> = session.ask(sqlx::raw_sql(OTHER_RECORDS)).await?;
        let mut whole = self;
        for (read,) in others {
            let words: Vec<(Option<String>,)> = match read {
                Some(read) => session.ask(sqlx::raw_sql(AssertSqlSafe(read))).await?,
                None => Vec::new(),
            };
            let words: Option<Vec<String>> = words.into_iter().map(|(word,)| word).collect();
            let words = words.unwrap_or_default();
            let Some(highest) = words.iter().map(|word| read_as(word)).reduce(higher) else {
                return Ok(Self::Undeclared);
            };
            whole = match whole {
                Self::Undeclared => Self::Undeclared,
                Self::Nothing => Self::Applied(highest),
                Self::Applied(one) => Self::Applied(higher(one, highest)),
            };
        }
        Ok(whole)
    }

    /// The same, its record read first. One another role made is not: its rows are of none.
    #[cfg(feature = "seed")]
    pub(crate) async fn read(session: &mut Session) -> Result<Self, Halt> {
        let owner: Vec<(String, bool)> = session.ask(sqlx::raw_sql(OWNER.1)).await?;
        let records: Vec<Record> = match owner.first() {
            Some((_, true)) => session.ask(sqlx::raw_sql(READ)).await?,
            _ => Vec::new(),
        };
        Self::of(session, &records).await?.whole(session).await
    }

    /// Whether `process` may run `command` on `database`, `why` saying what that does which nobody
    /// takes back, and `named` being what `--in` says.
    pub(crate) fn allows(
        self,
        process: Environment,
        database: String,
        (command, why): (&str, &str),
        named: Option<&str>,
    ) -> Result<(), Ended> {
        self.opening(process, named).map_err(|(highest, said)| {
            let because = match said {
                Some(said) if highest == process => said,
                Some(said) => format!("{said}, and {}", here(process)),
                None => here(process),
            };
            unnamed(why, because, database, command, highest)
        })
    }

    /// What `process` applies here is recorded in.
    pub(crate) fn recorded_as(self, process: Environment) -> Environment {
        match self {
            Self::Undeclared => Environment::Production,
            Self::Nothing | Self::Applied(_) => process,
        }
    }

    /// Whether it may run, `named` being what `--in` says: otherwise the
    /// environment to name, and what the database says of it.
    fn opening(
        self,
        process: Environment,
        named: Option<&str>,
    ) -> Result<(), (Environment, Option<String>)> {
        let (database, said) = match self {
            Self::Nothing => (process, None),
            Self::Undeclared => (
                Environment::Production,
                Some("no record says whose its tables are".to_owned()),
            ),
            Self::Applied(one) => (
                one,
                Some(format!("its migrations were applied in {}", one.as_str())),
            ),
        };
        let highest = higher(process, database);
        match named {
            None if !highest.is_deployed() => Ok(()),
            Some(named) if named == highest.as_str() => Ok(()),
            _ => Err((highest, said.filter(|_| highest == database))),
        }
    }
}

/// Whether `process` may undo what was `applied` elsewhere: otherwise the environment to
/// name. What it applied itself, it undoes.
fn undoing(
    process: Environment,
    applied: Environment,
    named: Option<&str>,
) -> Result<(), Environment> {
    let highest = higher(process, applied);
    match named {
        None if highest == process || !applied.is_deployed() => Ok(()),
        Some(named) if named == highest.as_str() => Ok(()),
        _ => Err(highest),
    }
}

fn here(process: Environment) -> String {
    format!("this process is in {}", process.as_str())
}

/// Refused until `command` names the `highest` environment there is to lose.
fn unnamed(
    why: impl ToString,
    because: String,
    database: String,
    command: &str,
    highest: Environment,
) -> Ended {
    Ended::refused(why)
        .with("database", database)
        .with("because", because)
        .with("to_go_on", format!("{command} --in {}", highest.as_str()))
}

impl Run {
    /// Whether `command`, which `does` what cannot be taken back, may run here.
    pub(crate) fn may_destroy(
        &self,
        found: FoundEnvironment,
        command: &str,
        does: &str,
        named: Option<&str>,
    ) -> Result<(), Ended> {
        let (whole, why) = (format!("migrate {command}"), format!("{command} {does}"));
        let database = self.session.dialer().database();
        found.allows(self.process, database, (&whole, &why), named)
    }

    /// Whether the last `steps` of `records` may be undone from here.
    pub(crate) fn may_undo(
        &self,
        records: &[Record],
        steps: usize,
        named: Option<&str>,
    ) -> Result<(), Ended> {
        let Some(last) = highest(records.iter().rev().take(steps)) else {
            return Ok(());
        };
        let applied = last.environment();
        undoing(self.process, applied, named).map_err(|highest| {
            let command = match steps {
                1 => "down".to_owned(),
                steps => format!("down {steps}"),
            };
            let mut because = format!("it was applied in {}", applied.as_str());
            if applied != self.process {
                because = format!("{because}, and {}", here(self.process));
            }
            let why = format!("{command} undoes {}", last.name);
            let database = self.session.dialer().database();
            unnamed(
                why,
                because,
                database,
                &format!("migrate {command}"),
                highest,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Environment::*;
    use super::*;

    #[test]
    fn a_down_names_the_deployed_environment_above_its_own() {
        for (process, applied, named, answer) in [
            (Development, Development, None, Ok(())),
            (Development, Test, None, Ok(())),
            (Development, Staging, None, Err(Staging)),
            (Staging, Production, None, Err(Production)),
            (Production, Production, None, Ok(())),
            (Production, Staging, None, Ok(())),
            (Development, Production, Some("production"), Ok(())),
            (
                Development,
                Production,
                Some("development"),
                Err(Production),
            ),
            (Production, Production, Some("staging"), Err(Production)),
        ] {
            assert_eq!(
                undoing(process, applied, named),
                answer,
                "{process:?} {applied:?} {named:?}"
            );
        }
    }

    #[test]
    fn what_destroys_names_the_highest_environment_found() {
        for (at, process) in ORDER.into_iter().enumerate() {
            let applied = ORDER.into_iter().enumerate();
            let applied = applied.map(|(rank, one)| (rank, FoundEnvironment::Applied(one)));
            let undeclared = [
                (0, FoundEnvironment::Nothing),
                (3, FoundEnvironment::Undeclared),
            ];
            for (rank, found) in applied.chain(undeclared) {
                let highest = ORDER[at.max(rank)];
                let open = |named| found.opening(process, named).is_ok();
                assert_eq!(open(None), !highest.is_deployed(), "{process:?} {found:?}");
                for named in ORDER {
                    assert_eq!(
                        open(Some(named.as_str())),
                        named == highest,
                        "{process:?} {found:?} {named:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_is_applied_beside_tables_of_no_record_is_productions() {
        for (found, recorded) in [
            (FoundEnvironment::Nothing, Development),
            (FoundEnvironment::Undeclared, Production),
            (FoundEnvironment::Applied(Production), Development),
        ] {
            assert_eq!(found.recorded_as(Development), recorded, "{found:?}");
        }
    }

    #[test]
    fn a_word_not_known_is_production() {
        for (word, environment) in [
            ("development", Development),
            ("staging", Staging),
            ("preview", Production),
        ] {
            let record = Record {
                name: String::new(),
                checksum: None,
                interrupted: false,
                environment: word.to_owned(),
                at: String::new(),
                replaced_by: None,
            };
            assert_eq!(record.environment(), environment, "{word}");
        }
    }
}
