//! One migration applied or undone, with its record.

use std::time::{Duration, Instant};

use nest_rs_core::__private::millis;
use nest_rs_core::operation_log::duration_ms;
use nest_rs_database::__private::target::ORM;

use super::failure::{absent, passed_over, server};
use super::migration::{Migration, Part};
use super::plan::Step;
use super::record::{Statement, begun, done, forget, undoing};
use super::run::{Run, STOPPED};
use super::session::Halt;
use super::wipe::WIPE;
use crate::ended::Ended;

/// How many times a migration is tried on a table in use, and how long apart: everyone
/// behind it waits as long as it does.
const TRIES: usize = 5;
const APART: Duration = Duration::from_millis(500);

/// The session as it opened: what a file leaves behind is its own alone. What `DISCARD ALL`
/// runs, but for the advisory locks it drops, the run's own among them.
const RESET: &str = "\
CLOSE ALL; RESET SESSION AUTHORIZATION; RESET ROLE; RESET ALL; DEALLOCATE ALL; UNLISTEN *; \
DISCARD PLANS; DISCARD TEMP; DISCARD SEQUENCES";

#[derive(Clone, Copy)]
enum Work {
    Up(&'static Migration),
    Down(&'static Migration, &'static Part),
    /// `fresh` empties the database.
    Wipe,
}

/// How far a try went.
#[derive(Default)]
struct Reached {
    /// Which statement of the file was running, where one was.
    at: Option<usize>,
    committing: bool,
}

impl Work {
    fn migration(self) -> Option<&'static Migration> {
        match self {
            Self::Up(migration) | Self::Down(migration, _) => Some(migration),
            Self::Wipe => None,
        }
    }

    fn part(self) -> &'static Part {
        match self {
            Self::Up(migration) => &migration.up,
            Self::Down(_, part) => part,
            Self::Wipe => &WIPE,
        }
    }
}

impl Run {
    pub(crate) async fn apply(&mut self, (migration, interrupted): Step) -> Result<(), Ended> {
        let began = Instant::now();
        let undone_by = migration.undone_by();
        if interrupted && let Some(part) = undone_by {
            tracing::info!(
                target: ORM,
                migration = migration.name,
                "interrupted before: undone, then applied again",
            );
            self.outside(Work::Down(migration, part), true, None)
                .await?;
        }
        let applied = if migration.outside {
            self.ask::<()>(begun(migration, self.recorded, false))
                .await?;
            self.outside(Work::Up(migration), false, Some(done(migration)))
                .await
        } else {
            self.in_transaction(Work::Up(migration)).await
        };
        applied.map_err(|ended| match undone_by {
            None if interrupted => ended.with(
                "remedy",
                format!(
                    "it may have been applied without being recorded: check, then UPDATE \
                     nestrs_migrations SET applied_at = pg_catalog.now() WHERE name = '{}'",
                    migration.name
                ),
            ),
            _ => ended,
        })?;
        self.one_more_done();
        tracing::info!(
            target: ORM,
            migration = migration.name,
            duration_ms = duration_ms(began),
            "migration applied",
        );
        Ok(())
    }

    pub(crate) async fn undo(&mut self, (migration, interrupted): Step) -> Result<(), Ended> {
        let began = Instant::now();
        match migration.undone_by() {
            None => self.ask::<()>(forget(migration)).await.map(drop)?,
            Some(part) if migration.outside => {
                self.ask::<()>(undoing(migration)).await?;
                let forgotten = Some(forget(migration));
                self.outside(Work::Down(migration, part), interrupted, forgotten)
                    .await?;
            }
            Some(part) => self.in_transaction(Work::Down(migration, part)).await?,
        }
        self.one_more_done();
        tracing::info!(
            target: ORM,
            migration = migration.name,
            duration_ms = duration_ms(began),
            "migration undone",
        );
        Ok(())
    }

    /// Drop everything, but for the extensions.
    pub(crate) async fn wipe(&mut self) -> Result<(), Ended> {
        let began = Instant::now();
        self.in_transaction(Work::Wipe).await?;
        tracing::info!(target: ORM, duration_ms = duration_ms(began), "every table dropped");
        Ok(())
    }

    /// The work, then `after`, its record's own. Cut or failed on the way, the record says it
    /// was begun.
    async fn outside(
        &mut self,
        work: Work,
        interrupted: bool,
        after: Option<Statement>,
    ) -> Result<(), Ended> {
        let mut at = None;
        let ran = self.attempt_outside(work, interrupted, after, &mut at);
        let Err(halt) = ran.await else {
            return Ok(());
        };
        let outcome = match work {
            Work::Down(..) => {
                "undone in part: the next `migrate up` or `migrate down` goes on from there"
            }
            Work::Up(migration) if self.taken_back(migration, &halt).await => {
                "undone: the next `migrate up` starts it again"
            }
            Work::Up(migration) if migration.undone_by().is_some() => {
                "not rolled back: the next `migrate up` undoes it and starts it again"
            }
            _ => "not rolled back: the next `migrate up` runs it again as it is",
        };
        Err(self.halted_in(work, at, &halt, outcome))
    }

    /// Whether what `halt` left of `migration` is undone at once, and its record with it: an index
    /// whose build failed refuses the app's rows as a whole one does. A signal leaves it to the next
    /// `up`, for the process is to end.
    async fn taken_back(&mut self, migration: &'static Migration, halt: &Halt) -> bool {
        let (Halt::Failed(_), Some(part), false) =
            (halt, migration.undone_by(), self.session.is_cut())
        else {
            return false;
        };
        let work = Work::Down(migration, part);
        let (forgotten, mut at) = (Some(forget(migration)), None);
        let undone = self.attempt_outside(work, true, forgotten, &mut at);
        undone.await.is_ok()
    }

    async fn attempt_outside(
        &mut self,
        work: Work,
        interrupted: bool,
        after: Option<Statement>,
        at: &mut Option<usize>,
    ) -> Result<(), Halt> {
        match (self.work(work.part(), at).await, work) {
            (Err(Halt::Failed(met)), Work::Down(migration, part))
                if interrupted && absent(&met) =>
            {
                passed_over(migration, part, at.take(), &met);
            }
            (ran, _) => ran?,
        }
        self.session.ask::<()>(sqlx::raw_sql(RESET)).await?;
        if let Some(after) = after {
            self.session.ask::<()>(after).await?;
        }
        Ok(())
    }

    /// The work and its record, both or neither.
    async fn in_transaction(&mut self, work: Work) -> Result<(), Ended> {
        let migration = work.migration().map(|migration| migration.name);
        let mut tried = 1;
        loop {
            let mut reached = Reached::default();
            let Err(halt) = self.attempt(work, &mut reached).await else {
                return Ok(());
            };
            self.session.rollback().await;
            let cut = self.session.is_cut();
            let in_use = matches!(&halt, Halt::Failed(met)
                if server(met).is_some_and(|met| met.code() == "55P03"));
            if in_use && !cut && tried < TRIES {
                tracing::warn!(target: ORM, migration, tried, "a table is in use: trying again");
                let Err(halt) = self.session.pause(APART).await else {
                    tried += 1;
                    continue;
                };
                return Err(self.halted_in(work, reached.at, &halt, "rolled back"));
            }
            let outcome = if cut && reached.committing {
                "its commit was not answered: `migrate status` says whether it holds"
            } else {
                "rolled back"
            };
            return Err(self.halted_in(work, reached.at, &halt, outcome));
        }
    }

    /// Run `part`, `at` its statement running until it is done.
    async fn work(&mut self, part: &'static Part, at: &mut Option<usize>) -> Result<(), Halt> {
        let ran = self.session.work(part.sql, at.insert(0)).await;
        if ran.is_ok() {
            *at = None;
        }
        ran
    }

    /// The end of a run halted in a migration, `at` one of its statements or between them.
    fn halted_in(&self, work: Work, at: Option<usize>, halt: &Halt, outcome: &str) -> Ended {
        let ended = match (halt, work.migration()) {
            (Halt::Failed(met), Some(migration)) => {
                Ended::failed_at(migration, work.part(), at, met)
            }
            (Halt::Failed(met), None) => Ended::failed_to_wipe(met),
            (Halt::Stopped(signal), Some(Migration { name, .. })) => {
                let part = work.part();
                let line = at
                    .and_then(|nth| part.statements.get(nth))
                    .map(|(start, _)| part.line_of(*start));
                Ended::stopped(STOPPED, *signal)
                    .with("migration", name)
                    .with_some("at", line.map(|line| format!("sql/{name}.sql:{line}")))
            }
            // What a connection cut had answered is not known.
            (Halt::Stopped(signal) | Halt::Cut(signal), migration) => {
                Ended::stopped(STOPPED, *signal).with_some("migration", migration.map(|it| it.name))
            }
        };
        let unheard = match halt {
            Halt::Cut(_) => "; the server was not heard, and stops within a second",
            _ => "",
        };
        self.counted(ended.with("outcome", format!("{outcome}{unheard}")))
    }

    async fn attempt(&mut self, work: Work, reached: &mut Reached) -> Result<(), Halt> {
        self.session.ask::<()>(sqlx::raw_sql("BEGIN")).await?;
        let limit = millis(self.waits.table).to_string();
        let limited =
            sqlx::query("SELECT pg_catalog.set_config('lock_timeout', $1, true)").bind(limit);
        self.session.ask::<()>(limited.persistent(false)).await?;
        let recorded = match work {
            Work::Up(migration) => Some(begun(migration, self.recorded, true)),
            Work::Down(migration, _) => Some(forget(migration)),
            Work::Wipe => None,
        };
        if let Some(recorded) = recorded {
            self.session.ask::<()>(recorded).await?;
        }
        self.work(work.part(), &mut reached.at).await?;
        reached.committing = true;
        let session = &mut self.session;
        session.ask::<()>(sqlx::raw_sql("COMMIT")).await?;
        session.ask::<()>(sqlx::raw_sql(RESET)).await.map(drop)
    }
}
