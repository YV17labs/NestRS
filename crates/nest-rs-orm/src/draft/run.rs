//! [`draft`] — the one command an app's `draft` binary runs over its migrations and its entities.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;

use nest_rs_config::{Config as _, Environment};
use nest_rs_core::__private::{StopSignal, stop_signal};
use nest_rs_core::error_message;
use nest_rs_database::__private::{DatabaseConfig, EntityInfo, linked_entities};

use super::answer::Answer;
use super::ask;
use super::command::Command;
use super::drafting::drafted;
use super::file::DraftFile;
use super::outcome::Outcome;
use super::question::typed;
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
/// `--check`, alone, prints what a draft with no answer would, asks nothing and writes nothing.
///
/// Where its stdin and its stdout are both a terminal, it asks each question there, one after the
/// other, and a number typed after it answers it; anywhere else it prints them all, each with its
/// answers. Both write the same files.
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
/// | 0 | Each file is written, none where nothing differs; for `--check`, none would be. |
/// | 1 | It was refused or failed, or a question has no answer: no file is written. For `--check`, one would be, or a question stands. |
/// | 130, 143 | `SIGINT` or `SIGTERM` stopped it: no file is written. |
pub fn draft(list: &'static [Migration]) -> Draft {
    let keeping = Vec::new();
    Draft { list, keeping }
}

/// What [`draft`] is to do, done once it is awaited.
#[derive(Clone, Debug)]
#[must_use = "it drafts once it is awaited"]
pub struct Draft {
    list: &'static [Migration],
    keeping: Vec<String>,
}

impl Draft {
    /// Keep each of `what` for good, though no entity says it: a table, a column, an index, a foreign
    /// key, a type or a label, by the word `--keep` takes. No draft asks of one, says it is left in
    /// place, or takes it for the former name of another.
    ///
    /// ```no_run
    /// # use nest_rs_orm::__private::{Migration, draft};
    /// # const MIGRATIONS: &[Migration] = &[];
    /// # #[nest_rs_core::main]
    /// # async fn main() -> std::process::ExitCode {
    /// draft(MIGRATIONS).keeping(["legacy_invoice", "post.old_title"]).await
    /// # }
    /// ```
    ///
    /// One that stands no more, or that an entity says again, is refused by its word: take it off.
    pub fn keeping(mut self, what: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.keeping.extend(what.into_iter().map(Into::into));
        self
    }
}

impl IntoFuture for Draft {
    type Output = ExitCode;
    type IntoFuture = Pin<Box<dyn Future<Output = ExitCode>>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async { ExitCode::from(run_draft(self, &process::words()).await) })
    }
}

/// `draft` on these `words`.
pub async fn run_draft(draft: Draft, words: &[String]) -> u8 {
    let process = Environment::from_env();
    // A signal that comes while they are dropped has nothing left to stop, but a second one.
    let signal = stop_signal("draft");
    let mut rounds = Vec::new();
    let code = process::run("draft", Ended::unwritten, |signal| {
        asked(
            &draft,
            words,
            process,
            linked_entities(),
            &mut rounds,
            signal,
        )
    })
    .await;
    drop(rounds);
    drop(signal);
    code
}

/// The database of each round of a draft. Dropping one waits for a checkpoint of the server.
type Rounds = Vec<ScratchDatabase>;

/// What a command comes to, once it printed what it had to say.
#[derive(Default)]
struct Done {
    code: u8,
    /// Each file it is yet to write, and its text.
    files: Vec<(PathBuf, String)>,
}

/// What `words` ask of `entities`, unless a signal comes before a file is written.
async fn asked(
    draft: &Draft,
    words: &[String],
    process: Environment,
    entities: Vec<&'static EntityInfo>,
    rounds: &mut Rounds,
    signal: StopSignal,
) -> Result<u8, Ended> {
    let stopped = |signal| nothing(Ended::stopped("draft stopped", signal));
    let done = tokio::select! {
        biased;
        signal = signal.wait() => Err(stopped(signal)),
        done = whole(draft, words, process, entities, rounds) => done,
    };
    if done.is_ok() {
        // It takes a moment, and a signal may come meanwhile.
        rounds.clear();
    }
    if let Some(signal) = signal.received() {
        return Err(stopped(signal));
    }
    let Done { code, files } = done?;
    let mut files = files.iter();
    let written = files.try_for_each(|(path, text)| fs::write(path, text));
    written.map_err(unwritten)?;
    Ok(code)
}

async fn whole(
    draft: &Draft,
    words: &[String],
    process: Environment,
    entities: Vec<&'static EntityInfo>,
    rounds: &mut Rounds,
) -> Result<Done, Ended> {
    let command = Command::read(words).map_err(Ended::unwritten)?;
    if process.is_deployed() {
        let why = format!(
            "a draft makes and drops a database on this server, and this process is in {}",
            process.as_str()
        );
        return Err(Ended::unwritten(why));
    }
    let reads_entities = !matches!(command, Command::Squash { .. });
    if reads_entities && entities.is_empty() {
        return Err(Ended::unwritten(
            "this binary holds no entity: write `use features as _;` in it, for each crate that \
             declares some",
        ));
    }
    let config = DatabaseConfig::load();
    let config = config.map_err(|met| Ended::unwritten(error_message(&met)))?;
    let print = |said: &str| process::print(said).map_err(unwritten);
    match command {
        Command::Squash { into } => {
            let (files, said) = squashed(config, draft.list).await?;
            print(&said)?;
            let files = files.map(|(name, text)| (into.join(name), text)).into();
            Ok(Done { code: 0, files })
        }
        Command::Check => {
            let name = "<name>";
            let outcome = drawn(&config, draft, &entities, name, &[], rounds).await?;
            print(&format!("{outcome}\n"))?;
            if !matches!(outcome, Outcome::Drafted { files, .. } if files.is_empty()) {
                let missing = Ended::failed("a migration is missing");
                return Err(missing.with("to_write", format!("nestrs g migration {name}")));
            }
            Ok(Done::default())
        }
        Command::Draft {
            name,
            into,
            answers,
        } => {
            let mut whole = answers.clone();
            let outcome = settled(&config, draft, &entities, &name, &mut whole, rounds).await?;
            let mut said = format!("{outcome}\n");
            if whole.len() > answers.len() {
                said += "The same with no question: ";
                said += &format!("nestrs g migration {name} {}\n", typed(&whole));
            }
            print(&said)?;
            Ok(match outcome {
                Outcome::Asked { .. } => Done {
                    code: 1,
                    files: Vec::new(),
                },
                Outcome::Drafted { files, .. } => Done {
                    code: 0,
                    files: placed(files, &into),
                },
            })
        }
    }
}

/// What a draft of `entities` comes to once the developer answered each question on their terminal,
/// what they typed added to `answers`; elsewhere, with its questions.
///
/// One is asked a round: an answer may take the next away, or change its ways.
async fn settled(
    config: &DatabaseConfig,
    draft: &Draft,
    entities: &[&'static EntityInfo],
    name: &str,
    answers: &mut Vec<Answer>,
    rounds: &mut Rounds,
) -> Result<Outcome, Ended> {
    let is_asked = ask::one_is_there();
    loop {
        let outcome = drawn(config, draft, entities, name, answers, rounds).await?;
        let first = match &outcome {
            Outcome::Asked { questions, .. } if is_asked => questions.first(),
            _ => None,
        };
        let Some(first) = first else {
            return Ok(outcome);
        };
        let typed = ask::answered(first).await.map_err(unwritten)?;
        let typed =
            typed.ok_or_else(|| Ended::unwritten("the question was left with no answer"))?;
        answers.extend(typed);
    }
}

/// One round: what a draft of `entities` comes to with these `answers`, on a new database.
async fn drawn(
    config: &DatabaseConfig,
    draft: &Draft,
    entities: &[&'static EntityInfo],
    name: &str,
    answers: &[Answer],
    rounds: &mut Rounds,
) -> Result<Outcome, Ended> {
    let database = ScratchDatabase::alone(config.clone(), draft.list).await;
    let database = rounds.push_mut(database.map_err(nothing)?);
    drafted(database, entities, name, answers, &draft.keeping).await
}

fn unwritten(met: io::Error) -> Ended {
    Ended::unwritten(error_message(&met))
}

/// `ended`, which wrote nothing, whatever it says.
pub(super) fn nothing(ended: Ended) -> Ended {
    ended.with("outcome", "nothing was written")
}

/// Each of `files` in the folder `into`, its place first in its name.
fn placed(files: Vec<DraftFile>, into: &Path) -> Vec<(PathBuf, String)> {
    let placed = files.into_iter().enumerate();
    let placed = placed.map(|(place, file)| {
        let name = format!("{place:06}_{}.sql", file.name);
        (into.join(name), file.sql)
    });
    placed.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_binary_that_links_no_entity_says_how_to_link_one() {
        let words = ["add_slug", "--into", "/nowhere"].map(str::to_owned);
        let ended = asked(
            &draft(&[]),
            &words,
            Environment::Test,
            Vec::new(),
            &mut Vec::new(),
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
