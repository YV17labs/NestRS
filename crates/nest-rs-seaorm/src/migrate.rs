//! [`migrate()`] — the one command an app's `migrate` binary runs over its
//! migrations, read whole before a connection opens.

use std::num::NonZeroU32;

use nest_rs_config::Environment;
use nest_rs_core::logging::{LogSettings, install_console};
use sea_orm::DatabaseConnection;
use sea_orm_migration::MigratorTrait;

use crate::error::RepoError;
use crate::module::connect_from_env;

/// Run the command this process was started with over `M`'s migrations, on the
/// database `<PREFIX>_SEAORM__*` names: the whole of an app's `migrate` binary.
///
/// | Command | What it does | Where it runs |
/// |---|---|---|
/// | `up` | applies every pending migration | everywhere |
/// | `down [N]` | undoes the last `N` applied, one without `N` | everywhere |
/// | `status` | logs each migration, applied or pending, at `info` | everywhere |
/// | `fresh` | drops every table, then applies every migration | development and test, elsewhere with `--in` |
/// | `refresh` | undoes every migration, then applies them again | as `fresh` |
/// | `reset` | undoes every migration | as `fresh` |
///
/// `--in` names the environment the process is in: `migrate fresh --in
/// production`. A process declaring none is in production.
///
/// # Errors
///
/// A command or an argument it does not take, and a `fresh`, `refresh` or `reset`
/// its environment does not admit, are refused before a connection opens; a `down`
/// past what is applied, before a migration is undone. Returned from `main`, any
/// error exits `1`, so `0` says everything asked was done.
///
/// ```no_run
/// use sea_orm_migration::{MigrationTrait, MigratorTrait};
///
/// struct Migrator;
///
/// impl MigratorTrait for Migrator {
///     fn migrations() -> Vec<Box<dyn MigrationTrait>> {
///         Vec::new()
///     }
/// }
///
/// #[nest_rs_core::main]
/// async fn main() -> anyhow::Result<()> {
///     nest_rs_seaorm::migrate::<Migrator>().await
/// }
/// ```
pub async fn migrate<M: MigratorTrait>() -> anyhow::Result<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let command = Command::read(&words, Environment::from_env())?;

    install_console(&LogSettings::from_env()?);
    command.run::<M>(&connect_from_env().await?).await
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Up,
    Down(NonZeroU32),
    Status,
    Fresh,
    Refresh,
    Reset,
}

impl Command {
    fn read(words: &[&str], environment: Environment) -> Result<Self, MigrateError> {
        let (command, name, destroys, named) = match *words {
            ["up"] => return Ok(Self::Up),
            ["status"] => return Ok(Self::Status),
            ["down"] => return Ok(Self::Down(NonZeroU32::MIN)),
            ["down", steps] => {
                return steps.parse().map(Self::Down).or(Err(MigrateError::Unknown));
            }
            ["fresh", ref named @ ..] => (Self::Fresh, "fresh", "drops every table", named),
            ["refresh", ref named @ ..] => (
                Self::Refresh,
                "refresh",
                "undoes every migration, dropping its tables, then applies them again",
                named,
            ),
            ["reset", ref named @ ..] => (
                Self::Reset,
                "reset",
                "undoes every migration, dropping its tables",
                named,
            ),
            _ => return Err(MigrateError::Unknown),
        };
        match *named {
            [] if !environment.is_deployed() => Ok(command),
            ["--in", named] if named == environment.as_str() => Ok(command),
            [] | ["--in", _] => Err(MigrateError::Unnamed {
                name,
                destroys,
                environment: environment.as_str(),
            }),
            _ => Err(MigrateError::Unknown),
        }
    }

    async fn run<M: MigratorTrait>(self, db: &DatabaseConnection) -> anyhow::Result<()> {
        let ran = match self {
            Self::Up => M::up(db, None).await,
            Self::Down(steps) => {
                // SeaORM undoes what there is and answers a success.
                let applied = M::get_applied_migrations(db)
                    .await
                    .map_err(RepoError::from)?
                    .len();
                if applied < steps.get() as usize {
                    return Err(MigrateError::PastApplied { steps, applied }.into());
                }
                M::down(db, Some(steps.get())).await
            }
            Self::Status => M::status(db).await,
            Self::Fresh => M::fresh(db).await,
            Self::Refresh => M::refresh(db).await,
            Self::Reset => M::reset(db).await,
        };
        Ok(ran.map_err(RepoError::from)?)
    }
}

/// Why a command was refused. No word typed is quoted: one may be a URL pasted
/// with its password.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum MigrateError {
    #[error(
        "nothing was run: migrate takes up, down [N], status, or fresh, refresh or reset \
         [--in <environment>]"
    )]
    Unknown,
    #[error(
        "{name} {destroys}, and this process is in {environment}: to go on, \
         migrate {name} --in {environment}"
    )]
    Unnamed {
        name: &'static str,
        destroys: &'static str,
        environment: &'static str,
    },
    #[error("nothing was undone: down {steps} asked, {applied} applied")]
    PastApplied { steps: NonZeroU32, applied: usize },
}

#[cfg(test)]
mod tests {
    use Environment::{Development, Production, Staging, Test};

    use super::*;

    const EVERYWHERE: [Environment; 4] = [Development, Test, Staging, Production];

    #[test]
    fn up_down_and_status_run_in_every_environment() {
        let three = NonZeroU32::new(3).expect("three is not zero");
        for environment in EVERYWHERE {
            for (words, command) in [
                (&["up"][..], Command::Up),
                (&["status"], Command::Status),
                (&["down"], Command::Down(NonZeroU32::MIN)),
                (&["down", "3"], Command::Down(three)),
            ] {
                assert_eq!(Command::read(words, environment), Ok(command), "{words:?}");
            }
        }
    }

    #[test]
    fn a_word_no_command_takes_is_refused() {
        for words in [
            &[][..],
            &["upp"],
            &["up", "3"],
            &["status", "1"],
            &["down", "0"],
            &["down", "two"],
            &["down", "1", "2"],
            &["fresh", "production"],
            &["fresh", "--in"],
            &["fresh", "--in", "development", "now"],
        ] {
            let read = Command::read(words, Development);
            assert_eq!(read, Err(MigrateError::Unknown), "{words:?}");
        }
    }

    #[test]
    fn a_command_that_destroys_runs_in_development_and_test_or_where_it_is_named() {
        for (name, command) in [
            ("fresh", Command::Fresh),
            ("refresh", Command::Refresh),
            ("reset", Command::Reset),
        ] {
            for environment in EVERYWHERE {
                let read = Command::read(&[name], environment);
                assert_eq!(read.is_ok(), !environment.is_deployed(), "{environment:?}");
                for named in EVERYWHERE {
                    let read = Command::read(&[name, "--in", named.as_str()], environment);
                    assert_eq!(read.is_ok(), named == environment, "{environment:?}");
                }
            }
            let named = Command::read(&[name, "--in", "production"], Production);
            assert_eq!(named, Ok(command));
        }
    }

    #[test]
    fn the_refusal_says_what_is_destroyed_and_the_line_that_goes_on() {
        for (name, sentence) in [
            (
                "fresh",
                "fresh drops every table, and this process is in production: to go on, \
                 migrate fresh --in production",
            ),
            (
                "refresh",
                "refresh undoes every migration, dropping its tables, then applies them again, \
                 and this process is in production: to go on, migrate refresh --in production",
            ),
            (
                "reset",
                "reset undoes every migration, dropping its tables, and this process is in \
                 production: to go on, migrate reset --in production",
            ),
        ] {
            let refusal = Command::read(&[name], Production).expect_err("no environment is named");
            assert_eq!(refusal.to_string(), sentence);
        }
    }
}
