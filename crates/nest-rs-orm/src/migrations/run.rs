//! [`migrate`] — the one command an app's `migrate` binary runs over its migrations.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use nest_rs_config::{__private::boot_environment, Config as _, Environment};
use nest_rs_core::__private::{StopSignal, joined_stop_signal};
use nest_rs_core::error_message;
use nest_rs_core::operation_log::duration_ms;
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{DatabaseConfig, DirectDialer, EngineError, ErrorClass};
use sqlx::postgres::{PgRow, Postgres};
use sqlx::{Execute, FromRow};

use super::command::{Change, Command};
use super::environment::{FoundEnvironment, higher, highest};
use super::migration::Migration;
use super::plan::{self, Held, Step, Up};
use super::record::{
    CREATE, HELD, OTHER_RECORD, OWNER, READ, Record, SEAORM_OWNER, SEAORM_READ, another_role,
    begun, claimed, seaorm_names,
};
use super::session::{Halt, Session, Stop};
use crate::ended::Ended;
use crate::process;

/// What a signal ends, as a run's last line says it.
pub(crate) const STOPPED: &str = "migration run stopped";

/// How long a run waits for what others hold.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    /// For another run to let go of the lock.
    pub lock: Duration,
    /// Between two lines saying who holds it.
    pub say: Duration,
    /// For a table in use, each time it is tried.
    pub table: Duration,
    /// For the server to stop what it runs, once a signal came.
    pub stop: Duration,
    /// For the server to answer a second connection, while a statement gets no answer: one
    /// asks every tenth of it whether the session is still held.
    pub answer: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self {
            // Under the fifteen minutes a deployment gives its Job, or the reason is never
            // said.
            lock: Duration::from_secs(10 * 60),
            say: Duration::from_secs(10),
            table: Duration::from_secs(5),
            stop: Duration::from_secs(5),
            // As the lock's: some minutes without a name server or a network end no healthy
            // migration.
            answer: Duration::from_secs(10 * 60),
        }
    }
}

/// Run the command this process was started with over `list`, on the database
/// `<PREFIX>_DATABASE__*` names: the whole of an app's `migrate` binary.
///
/// ```no_run
/// use nest_rs_orm::__private::{Migration, migrate, migrations};
///
/// const LIST: &[Migration] = migrations![
///     "20260101_000000_create_post",
///     "20260102_000000_index_post_title",
/// ];
///
/// #[nest_rs_core::main]
/// async fn main() -> std::process::ExitCode {
///     migrate(LIST).await
/// }
/// ```
///
/// | Command | What it does |
/// |---|---|
/// | `up [--to <name>]` | Applies what is pending, `<name>` the last. |
/// | `down [N]` | Undoes the last `N` applied, newest first: one by default. |
/// | `status` | Prints where each migration stands. |
/// | `fresh` | Drops every table, then applies every migration. |
/// | `refresh` | Undoes every migration, then applies them again. |
/// | `reset` | Undoes every migration. |
///
/// `up`, `fresh` and `refresh` create a database that is not there, in development and test.
/// `--dry-run` prints the SQL `up` or `down` would run, and runs none of it.
///
/// A migration that stands for others is recorded, and not run, where the database holds them all,
/// by its own record or by the `seaql_migrations` SeaORM left. One that holds some, or that SeaORM
/// took further, is refused. Each is then recorded as replaced, so that a release before, rolled back
/// to, runs none of them; one over SeaORM reads its own record alone, and does.
///
/// `--in <environment>` names what there is to lose: the highest environment, staging or
/// production, that the process runs in or the database holds migrations of. `fresh`,
/// `refresh` and `reset` ask for it wherever there is one, and `down` where a higher
/// environment than the process's applied what it undoes. Rows no migration made are
/// production's.
///
/// | Code | When |
/// |---|---|
/// | 0 | Everything asked was done, nothing to do included. |
/// | 1 | It was refused or failed, or another run held the lock for ten minutes. |
/// | 130, 143 | `SIGINT` or `SIGTERM` stopped it, and its last line says what was undone. |
///
/// A signal that comes while the last migration commits stops nothing, and the code is 0. A
/// second signal exits at once.
pub async fn migrate(list: &'static [Migration]) -> ExitCode {
    ExitCode::from(run_migrate(list, &process::words(), Waits::default()).await)
}

/// [`migrate`] on these `words` and `waits`.
pub async fn run_migrate(list: &'static [Migration], words: &[String], waits: Waits) -> u8 {
    let work = |signal| asked(list, words, waits, signal);
    process::run("migrate", Ended::refused, work).await
}

/// What `words` ask, on the database the environment names.
async fn asked(
    list: &'static [Migration],
    words: &[String],
    waits: Waits,
    signal: StopSignal,
) -> Result<u8, Ended> {
    let command = Command::read(words).map_err(Ended::refused)?;
    let refused = |met| Ended::refused(error_message(&met));
    let config = DatabaseConfig::load().map_err(refused)?;
    let dialer = DirectDialer::new(&config, "nestrs migrate").map_err(refused)?;
    // A dry run and `status` print their answer, and nothing else.
    let process = match command {
        Command::Change(_) => boot_environment(),
        _ => Environment::from_env(),
    };
    let ran = Run::whole(list, command, dialer, process, waits, signal).await;
    ran.map(|()| 0)
}

/// Apply `list` on the database `dialer` opens, a scratch one.
pub(crate) async fn apply_all(
    list: &'static [Migration],
    dialer: DirectDialer,
) -> Result<(), Ended> {
    let up = Command::Change(Change::Up { to: None });
    let signal = joined_stop_signal();
    Run::whole(
        list,
        up,
        dialer,
        Environment::Test,
        Waits::default(),
        signal,
    )
    .await
}

/// What `work` answers, unless a signal comes before it: nothing was run then.
async fn unless<T>(signal: &StopSignal, work: impl Future<Output = T>) -> Result<T, Ended> {
    tokio::select! {
        biased;
        signal = signal.wait() => {
            Err(Ended::stopped(STOPPED, signal).with("outcome", "nothing was run"))
        }
        done = work => Ok(done),
    }
}

pub(crate) struct Run {
    pub(crate) session: Session,
    pub(crate) list: &'static [Migration],
    pub(crate) process: Environment,
    /// What a migration applied by this run is recorded in.
    pub(crate) recorded: Environment,
    pub(crate) waits: Waits,
    began: Instant,
    done: usize,
    undone: usize,
    /// `fresh` dropped every table.
    emptied: bool,
    /// How many are still to do, once the plan is known.
    left: Option<usize>,
}

impl Run {
    async fn whole(
        list: &'static [Migration],
        command: Command,
        dialer: DirectDialer,
        process: Environment,
        waits: Waits,
        signal: StopSignal,
    ) -> Result<(), Ended> {
        // Before anything is asked of the server: what would run has a hole in it.
        if let Some(one) = list.iter().find(|one| one.unfinished)
            && !matches!(command, Command::Status)
        {
            let why = format!("migration `{}` still has a line to write", one.name);
            return Err(Ended::refused(why));
        }
        let began = Instant::now();
        let mut opened = unless(&signal, dialer.open()).await?;
        let missing = opened.as_ref().is_err_and(|met| {
            met.downcast_ref::<EngineError>()
                .is_some_and(|met| met.class() == ErrorClass::UnknownDatabase)
        });
        if missing && command.creates() && !process.is_deployed() {
            opened = match unless(&signal, dialer.create_database()).await? {
                Ok(created) => {
                    if created {
                        let database = dialer.database();
                        tracing::info!(target: ORM, database, "database created");
                    }
                    unless(&signal, dialer.open()).await?
                }
                Err(met) => Err(met),
            };
        }
        let (connection, session) =
            opened.map_err(|met| Ended::refused(error_message(met.as_ref())))?;
        let stop = Stop {
            signal,
            asked: None,
            dialer,
            session,
            grace: waits.stop,
            answer: waits.answer,
        };
        let mut run = Self {
            session: Session::new(connection, stop),
            list,
            process,
            recorded: process,
            waits,
            began,
            done: 0,
            undone: 0,
            emptied: false,
            left: None,
        };
        // On the heap: what every command keeps leaves a thread's stack to the TLS of a second session.
        let ran = Box::pin(run.command(command)).await;
        run.session.close().await;
        ran
    }

    async fn command(&mut self, command: Command) -> Result<(), Ended> {
        match command {
            Command::Status => self.status().await,
            Command::DryUp { to } => self.dry_up(to.as_deref()).await,
            Command::DryDown { steps } => self.dry_down(steps.get()).await,
            Command::Change(change) => self.change(change).await,
        }
    }

    async fn change(&mut self, change: Change) -> Result<(), Ended> {
        self.lock().await?;
        let records = self.records().await?;
        let found = match highest(records.iter()) {
            Some(record) => FoundEnvironment::Applied(record.environment()),
            None if self.holds(HELD).await? => FoundEnvironment::Undeclared,
            None => FoundEnvironment::Nothing,
        };
        self.recorded = found.recorded_as(self.process);
        let records = plan::undoable(records);
        match change {
            Change::Up { to } => self.up(to.as_deref()).await?,
            Change::Down { steps, named } => {
                self.may_undo(&records, steps.get(), named.as_deref())?;
                let plan = plan::down(self.list, &records, steps.get());
                self.down(plan.map_err(Ended::refused)?).await?;
            }
            Change::Reset { named } => {
                self.may_destroy(found, "reset", "undoes every migration", named.as_deref())?;
                self.down(self.every(&records)?).await?;
            }
            Change::Refresh { named } => {
                let does = "undoes every migration, then applies them again";
                self.may_destroy(found, "refresh", does, named.as_deref())?;
                self.down(self.every(&records)?).await?;
                if let FoundEnvironment::Applied(one) = found {
                    self.recorded = higher(self.process, one);
                }
                self.up(None).await?;
            }
            Change::Fresh { named } => {
                let found = if self.holds(OTHER_RECORD).await? {
                    FoundEnvironment::Undeclared
                } else {
                    found
                };
                self.may_destroy(found, "fresh", "drops every table", named.as_deref())?;
                self.go_on()?;
                self.wipe().await?;
                self.emptied = true;
                self.recorded = self.process;
                self.up(None).await?;
            }
        }
        tracing::info!(
            target: ORM,
            applied = self.done,
            undone = self.undone,
            duration_ms = duration_ms(self.began),
            "migration run done",
        );
        Ok(())
    }

    /// What undoes every migration, for a command that `fresh` can stand in for.
    fn every(&self, records: &[Record]) -> Result<Vec<Step>, Ended> {
        plan::down(self.list, records, records.len()).map_err(|why| {
            Ended::refused(format!(
                "{why}; `migrate fresh` drops every table and starts again"
            ))
        })
    }

    async fn up(&mut self, to: Option<&str>) -> Result<(), Ended> {
        let records = self.recorded().await?;
        let made = records.is_some();
        let records = records.unwrap_or_default();
        let plan = self.plan_up(&records, to).await?;
        self.left = Some(plan.to_apply.len());
        // Nothing is written before it: what is refused or stopped by then ran nothing.
        self.go_on()?;
        if !made {
            self.ask::<()>(sqlx::raw_sql(CREATE)).await?;
        }
        if self.process.is_deployed() {
            let claimed: Vec<(String,)> = self.ask(claimed(self.process)).await?;
            if !claimed.is_empty() {
                tracing::info!(
                    target: ORM,
                    claimed = claimed.len(),
                    environment = self.process.as_str(),
                    "applied in development or test: recorded as this environment's",
                );
            }
        }
        if !plan.unknown.is_empty() {
            let names = plan.unknown.join(", ");
            tracing::warn!(target: ORM, names, "migrations of another release are applied");
        }
        if !plan.late.is_empty() {
            let names = plan.late.join(", ");
            tracing::info!(target: ORM, names, "older than one already applied");
        }
        for step in plan.to_apply {
            self.go_on()?;
            if plan.alone.contains(&step.0.name) {
                self.record_alone(step.0).await?;
            } else {
                self.apply(step).await?;
            }
        }
        Ok(())
    }

    /// What `up` will do of a database whose own record holds `records`.
    pub(crate) async fn plan_up(
        &mut self,
        records: &[Record],
        to: Option<&str>,
    ) -> Result<Up, Ended> {
        let held = Held {
            ours: records,
            seaorm: &self.seaorm(records).await?,
        };
        plan::up(self.list, &held, to).map_err(Ended::refused)
    }

    /// `migration`, all of which the database holds.
    async fn record_alone(&mut self, migration: &'static Migration) -> Result<(), Ended> {
        self.ask::<()>(begun(migration, self.recorded, true))
            .await?;
        self.one_more_done();
        tracing::info!(
            target: ORM,
            migration = migration.name,
            replaced = migration.replaces.len(),
            "migration recorded: the database holds all it stands for",
        );
        Ok(())
    }

    async fn down(&mut self, plan: Vec<Step>) -> Result<(), Ended> {
        self.left = Some(plan.len());
        for step in plan {
            self.go_on()?;
            self.undo(step).await?;
        }
        self.undone = std::mem::take(&mut self.done);
        Ok(())
    }

    /// The record, empty where there is none yet.
    pub(crate) async fn records(&mut self) -> Result<Vec<Record>, Ended> {
        self.recorded().await.map(Option::unwrap_or_default)
    }

    /// The same, `None` where there is none.
    async fn recorded(&mut self) -> Result<Option<Vec<Record>>, Ended> {
        self.kept(OWNER, READ).await
    }

    /// What SeaORM's own record lists, read only where a migration that `records` does not hold
    /// stands for others.
    pub(crate) async fn seaorm(&mut self, records: &[Record]) -> Result<Vec<String>, Ended> {
        let is_asked = |one: &Migration| {
            !one.replaces.is_empty() && !records.iter().any(|record| record.name == one.name)
        };
        if !self.list.iter().any(is_asked) {
            return Ok(Vec::new());
        }
        let rows = self.kept(SEAORM_OWNER, SEAORM_READ).await?;
        seaorm_names(rows.unwrap_or_default()).map_err(Ended::refused)
    }

    /// What `read` answers of `table`, `None` where there is none. `owned` asks whose it is.
    async fn kept<T>(
        &mut self,
        (table, owned): (&'static str, &'static str),
        read: &'static str,
    ) -> Result<Option<Vec<T>>, Ended>
    where
        T: for<'r> FromRow<'r, PgRow>,
    {
        let owner: Vec<(String, bool)> = self.ask(sqlx::raw_sql(owned)).await?;
        match owner.into_iter().next() {
            None => Ok(None),
            Some((_, true)) => self.ask(sqlx::raw_sql(read)).await.map(Some),
            Some((owner, false)) => Err(another_role(Ended::refused, table, &owner)),
        }
    }

    async fn holds(&mut self, asked: &'static str) -> Result<bool, Ended> {
        let answered: Vec<(bool,)> = self.ask(sqlx::raw_sql(asked)).await?;
        Ok(answered.contains(&(true,)))
    }

    /// What a statement of the framework's own answers, outside every migration.
    pub(crate) async fn ask<T>(
        &mut self,
        statement: impl Execute<'static, Postgres> + 'static,
    ) -> Result<Vec<T>, Ended>
    where
        T: for<'r> FromRow<'r, PgRow>,
    {
        let answered = self.session.ask(statement).await;
        answered.map_err(|halt| self.halted(&halt))
    }

    fn go_on(&self) -> Result<(), Ended> {
        self.session.go_on().map_err(|halt| self.halted(&halt))
    }

    /// The end of a run halted outside every migration.
    pub(crate) fn halted(&self, halt: &Halt) -> Ended {
        self.counted(match halt {
            Halt::Failed(met) => Ended::failed("migration run failed").because_of(met),
            Halt::Stopped(signal) | Halt::Cut(signal) => {
                let outcome = if self.done > 0 {
                    "between two migrations"
                } else if self.emptied {
                    "every table is dropped, and no migration applied"
                } else if self.undone > 0 {
                    "every migration is undone, and none applied"
                } else {
                    "nothing was run"
                };
                Ended::stopped(STOPPED, *signal).with("outcome", outcome)
            }
        })
    }

    pub(crate) fn one_more_done(&mut self) {
        self.done += 1;
        self.left = self.left.map(|left| left.saturating_sub(1));
    }

    /// `ended`, with how much was done, once the plan is known.
    pub(crate) fn counted(&self, ended: Ended) -> Ended {
        match self.left {
            Some(left) => ended.with("done", self.done).with("left", left),
            None => ended,
        }
    }
}
