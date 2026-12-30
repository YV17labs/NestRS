//! [`draft`] — the one command an app's `draft` binary runs over its migrations and its entities.

use std::fs;
use std::io;
use std::process::ExitCode;

use nest_rs_config::{Config as _, Environment};
use nest_rs_core::__private::StopSignal;
use nest_rs_core::error_message;
use nest_rs_database::__private::{DatabaseConfig, EntityInfo, linked_entities};

use super::command::{Asks, Command};
use super::drafting::drafted;
use super::file::DraftFile;
use super::outcome::Outcome;
use super::squash::squashed;
use crate::ended::Ended;
use crate::migrations::Migration;
use crate::process;
use crate::scratch_database::ScratchDatabase;

/// Draft what the entities this binary links say and `list` does not make: the whole of an app's
/// `draft` binary, which `nestrs g migration` runs. `use features as _;` in it links a crate that
/// declares some.
///
/// ```no_run
/// use nest_rs_orm::__private::{Migration, draft, migrations};
///
/// const LIST: &[Migration] = migrations!["20260101_000000_create_post"];
///
/// #[nest_rs_core::main]
/// async fn main() -> std::process::ExitCode {
///     draft(LIST).await
/// }
/// ```
///
/// It takes a name, `--into <folder>`, and `--squash` or an answer to each question of a former run:
/// `--rename <old>=<new>`, `--new <table>`, `--keep <what>`, `--drop <what>` or `--reorder <what>`.
/// The folder takes a file for each migration, `000000_add_slug.sql` first, not dated yet, and
/// stdout what each settles. A line says how far it is every two seconds.
///
/// `--squash` writes in the folder what one migration in place of the list is made of: `dump.sql`,
/// the schema and the rows it makes as `pg_dump` says them, passwords included, `role.txt`, who dumped
/// them, and `replaces.txt`, its names. A list of none stands for what SeaORM applied on the database
/// `<PREFIX>_DATABASE__URL` names: that one is read then, its schema alone, and stdout takes what
/// stays on it. The `pg_dump` of the `PATH` is as recent as the server.
///
/// The list is applied on a scratch database of the server `<PREFIX>_DATABASE__URL` names, made for
/// it and dropped after it: nothing of it stays there. The database that URL names is not changed,
/// nor read but for that squash. In staging and in production it refuses before it dials.
///
/// | Code | When |
/// |---|---|
/// | 0 | Each file is written, none where nothing differs. |
/// | 1 | It was refused or failed, or asks a question: no file is written. |
/// | 130, 143 | `SIGINT` or `SIGTERM` stopped it: no file is written. |
pub async fn draft(list: &'static [Migration]) -> ExitCode {
    ExitCode::from(run_draft(list, &process::words()).await)
}

/// [`draft`] on these `words`.
pub async fn run_draft(list: &'static [Migration], words: &[String]) -> u8 {
    let process = Environment::from_env();
    let work = |signal| asked(list, words, process, linked_entities(), signal);
    process::run("draft", Ended::unwritten, work).await
}

/// What `words` ask of `entities`, unless a signal comes before.
async fn asked(
    list: &'static [Migration],
    words: &[String],
    process: Environment,
    entities: Vec<&'static EntityInfo>,
    signal: StopSignal,
) -> Result<u8, Ended> {
    tokio::select! {
        biased;
        signal = signal.wait() => Err(nothing(Ended::stopped("draft stopped", signal))),
        done = whole(list, words, process, entities) => done,
    }
}

async fn whole(
    list: &'static [Migration],
    words: &[String],
    process: Environment,
    entities: Vec<&'static EntityInfo>,
) -> Result<u8, Ended> {
    let command = Command::read(words).map_err(Ended::unwritten)?;
    if process.is_deployed() {
        let why = format!(
            "a draft makes and drops a database on this server, and this process is in {}",
            process.as_str()
        );
        return Err(Ended::unwritten(why));
    }
    let drafts = matches!(command.asks, Asks::Draft(_));
    if drafts && entities.is_empty() {
        return Err(Ended::unwritten(
            "this binary holds no entity: write `use features as _;` in it, for each crate that \
             declares some",
        ));
    }
    let config = DatabaseConfig::load();
    let config = config.map_err(|met| Ended::unwritten(error_message(&met)))?;
    let (said, code) = match &command.asks {
        Asks::Squash => (squashed(config, list, &command.into).await?, 0),
        Asks::Draft(answers) => {
            let database = ScratchDatabase::alone(config, list).await;
            let database = database.map_err(nothing)?;
            let outcome = drafted(&database, &entities, &command.name, answers).await?;
            let mut code = 1;
            if let Outcome::Drafted { files, .. } = &outcome {
                let written = write(files, &command);
                written.map_err(|met| Ended::unwritten(error_message(&met)))?;
                code = 0;
            }
            (format!("{outcome}\n"), code)
        }
    };
    let printed = process::print(&said);
    printed.map_err(|met| Ended::unwritten(error_message(&met)))?;
    Ok(code)
}

/// `ended`, which wrote nothing, whatever it says.
pub(super) fn nothing(ended: Ended) -> Ended {
    ended.with("outcome", "nothing was written")
}

/// Write each of `files`, its place first in its name.
fn write(files: &[DraftFile], command: &Command) -> io::Result<()> {
    let mut placed = files.iter().enumerate();
    placed.try_for_each(|(place, file)| {
        let name = format!("{place:06}_{}.sql", file.name);
        fs::write(command.into.join(name), &file.sql)
    })
}

#[cfg(test)]
mod tests {
    use nest_rs_core::__private::stop_signal;

    use super::*;

    #[tokio::test]
    async fn a_binary_that_links_no_entity_says_how_to_link_one() {
        let words = ["add_slug", "--into", "/nowhere"].map(str::to_owned);
        let ended = asked(
            &[],
            &words,
            Environment::Test,
            Vec::new(),
            stop_signal("draft"),
        )
        .await;
        let ended = ended.expect_err("it has nothing to draft").to_string();
        assert_eq!(
            ended,
            "nothing was written\n      why        this binary holds no entity: write `use \
             features as _;` in it, for each crate that declares some"
        );
    }
}
