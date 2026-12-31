//! [`seed`] — the one command an app's `seed` binary runs over the seeders its module lists.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use nest_rs_config::{Config as _, Environment};
use nest_rs_core::__private::{Received, StopSignal, find_in_chain, short_type_name, stop_signal};
use nest_rs_core::operation_log::{Unit, duration_ms};
use nest_rs_core::{App, Container, Module, contained_panic, error_message, panic, with_ambient};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    DatabaseConfig, DatabaseModule, DatabasePool, DatabaseUnitOfWork, DirectDialer, EngineError,
    UnitTurn, current_unit,
};
use nest_rs_database::{ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec, atomic, run_unit};
use tokio::time::{sleep, timeout};

use super::command::Command;
use super::identities::{FAR_BEHIND, IDENTITIES};
use super::row_seed::Seeding;
use super::seeder::{LinkedSeeder, asked, reached};
use crate::advisory_lock::try_advisory_lock;
use crate::ended::Ended;
use crate::error::RepoError;
use crate::migrations::{ASK_EVERY, FoundEnvironment, Halt, SEEDING, Session, Waits};
use crate::process;

/// What a signal ends, as a run's last line says it.
const STOPPED: &str = "seed stopped";

/// What each seeder runs in.
const SEEDER: Unit = nest_rs_core::unit!("orm.seeder", target: ORM, kind: Internal);

/// Whether what runs here is a seeder's.
pub(crate) fn seeds() -> bool {
    current_unit() == Some(SEEDER)
}

/// Run the seeders `M` lists, on the database `<PREFIX>_DATABASE__*` names: the whole of an app's
/// `seed` binary.
///
/// ```no_run
/// use nest_rs_core::module;
/// use nest_rs_orm::__private::{Repo, Seeder, seed, seeder};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Country {
///     id: i64,
///     #[column(unique)]
///     code: String,
/// }
///
/// #[seeder]
/// struct CountriesSeeder;
///
/// impl Seeder for CountriesSeeder {
///     async fn seed(&self) -> anyhow::Result<()> {
///         let france = NewCountry { code: "fr".into() };
///         Repo::<Country>::unscoped().insert(france).or_existing(Country::code).await?;
///         Ok(())
///     }
/// }
///
/// #[module(providers = [CountriesSeeder])]
/// struct SeedModule;
///
/// #[nest_rs_core::main]
/// async fn main() -> std::process::ExitCode {
///     seed::<SeedModule>().await
/// }
/// ```
///
/// | Command | What it does |
/// |---|---|
/// | (none) | Runs every seeder. |
/// | `<seeder>` | Runs them as far as this one, `posts` being `PostsSeeder`. |
///
/// They run one after the other: those of the modules a module imports, in the order it imports them,
/// then its own in the order of its `providers`, since rows point to rows. One linked and listed by no
/// module the app reaches does not run, and a line says so. Each is one transaction, kept before the
/// next one starts: a failure undoes its own rows, keeps those before it, and the ones after it do not
/// run.
///
/// One run at a time fills a database: another waits for it, says so, and then runs.
///
/// The app it boots is the database and `M`, whose hooks run and whose resources close whatever the
/// seeders answered. `M` imports what they inject, and never the database.
///
/// `--in <environment>` names what there is to lose: the highest environment, staging or production,
/// that the process runs in or the database holds migrations of. Rows no migration made are
/// production's, and so are those beside a record another role made. Development and test ask nothing.
/// It is asked before anything boots, and once more before the first seeder: the boot waits for a
/// migration that runs.
///
/// Each seeder says `seeded` and the rows it `wrote`: those it inserted, changed or erased, and keeps.
/// One an `.or_existing` met is none, so a second run that writes nothing says 0.
///
/// | Code | When |
/// |---|---|
/// | 0 | Every seeder asked for ran. |
/// | 1 | It was refused, a seeder failed, or another run held the lock for ten minutes. |
/// | 130, 143 | `SIGINT` or `SIGTERM` stopped it, and the seeder that ran is undone, once the statement it sent ends. |
///
/// A signal that comes while a seeder commits lets it, and stops the run before the next one: with none
/// left, the code is 0. A second signal exits at once.
pub async fn seed<M: Module>() -> ExitCode {
    ExitCode::from(run_seed::<M>(&process::words(), Waits::default()).await)
}

/// [`seed`] on these `words` and `waits`.
pub async fn run_seed<M: Module>(words: &[String], waits: Waits) -> u8 {
    let work = |signal| ran::<M>(words, waits, signal);
    process::run("seed", Ended::refused, work).await
}

/// What `words` ask, on the database the environment names.
async fn ran<M: Module>(words: &[String], waits: Waits, signal: StopSignal) -> Result<u8, Ended> {
    let command = Command::read(words).map_err(Ended::refused)?;
    let config = DatabaseConfig::load().map_err(|met| Ended::refused(error_message(&met)))?;
    let dialer = DirectDialer::new(&config, "nestrs seed");
    let dialer = dialer.map_err(|met| Ended::refused(error_message(&met)))?;
    let opened = tokio::select! {
        biased;
        signal = signal.wait() => return Err(unbegun(signal)),
        opened = dialer.open() => opened,
    };
    let opened = opened.map_err(|met| Ended::refused(error_message(met.as_ref())))?;
    // It holds the lock until the run is over, and does nothing else once that began.
    let mut session = Session::new(opened, dialer, signal, &waits);
    let ran = async {
        let locked = session.lock(&SEEDING, &waits).await;
        locked.map_err(|halt| halted(&halt))??;
        let within = config.statement_timeout;
        allowed(&mut session, within, &command).await?;
        // Its boot waited for a migration that ran, which says whose the database is as it ends.
        let still = async || allowed(&mut session, within, &command).await;
        seeded::<M>(config, command.until.as_deref(), still).await
    };
    let ran = ran.await;
    session.close().await;
    ran.map(|_wrote| 0)
}

/// Whether the database of `session` may be written by `command`, from the environment this process
/// is in. It says whose it is within `wait`.
async fn allowed(session: &mut Session, wait: Duration, command: &Command) -> Result<(), Ended> {
    let found = timeout(wait, FoundEnvironment::read(session)).await;
    let found = found.map_err(|_elapsed| {
        Ended::refused(format!(
            "the server did not say within {wait:?} which environment its database is of"
        ))
    })?;
    found.map_err(|halt| halted(&halt))?.allows(
        Environment::from_env(),
        session.dialer().database(),
        (
            &command.typed(LinkedSeeder::is_called),
            "seed writes demonstration rows",
        ),
        command.named.as_deref(),
    )
}

/// Run the seeders `M` lists on the database of `config`, `until` the one named, where it `may` be
/// written once their app has booted, and answer how many rows they wrote.
pub(crate) async fn seeded<M: Module>(
    config: DatabaseConfig,
    until: Option<&str>,
    may: impl AsyncFnOnce() -> Result<(), Ended>,
) -> Result<u64, Ended> {
    let began = Instant::now();
    let app = App::builder()
        .override_value(config)
        .module::<DatabaseModule>()
        .module::<M>();
    // The app hears a signal while it boots, and closes what it opened.
    let app = app.build().await.map_err(unbooted)?;
    let ran = async {
        let listed = reached(app.container()).map_err(unbooted)?;
        let seeders = asked(listed, until, &short_type_name::<M>()).map_err(Ended::refused)?;
        app.init().await.map_err(unbooted)?;
        may().await?;
        each(&seeders, app.container()).await
    };
    let ran = ran.await;
    app.close().await;
    let (seeders, wrote) = ran?;
    tracing::info!(
        target: ORM,
        seeders,
        wrote,
        duration_ms = duration_ms(began),
        "seed run done",
    );
    Ok(wrote)
}

/// Run `seeders` one after the other, and answer how many there were and the rows they wrote.
async fn each(
    seeders: &[&'static LinkedSeeder],
    container: &Container,
) -> Result<(usize, u64), Ended> {
    let signal = stop_signal("seed");
    let pool = container.get::<DatabasePool>();
    let pool = pool.ok_or_else(|| Ended::refused("no pool was opened to run seeders on"))?;
    let units: Arc<dyn UnitOfWork> = Arc::new(DatabaseUnitOfWork::new((*pool).clone()));
    let mut wrote = 0;
    for (done, seeder) in seeders.iter().enumerate() {
        let counted = |ended: Ended| ended.with("done", done).with("left", seeders.len() - done);
        if let Some(signal) = signal.received() {
            return Err(counted(Ended::stopped(STOPPED, signal)));
        }
        let began = Instant::now();
        let ran = one(seeder, container, &units, &signal).await;
        let rows = ran.map_err(|why| {
            counted(match why {
                Undone::Failed(met) => failed(seeder, &met),
                Undone::Stopped(signal) => {
                    Ended::stopped(STOPPED, signal).with("seeder", seeder.name())
                }
            })
        })?;
        tracing::info!(
            target: ORM,
            seeder = seeder.name(),
            wrote = rows,
            duration_ms = duration_ms(began),
            "seeded",
        );
        wrote += rows;
    }
    Ok((seeders.len(), wrote))
}

/// Why nothing a seeder wrote is kept.
enum Undone {
    Failed(anyhow::Error),
    Stopped(Received),
}

/// Run `seeder` in one unit of system work, and answer how many rows it wrote and keeps. A `signal`
/// stops what it does, and never its commit.
async fn one(
    seeder: &'static LinkedSeeder,
    container: &Container,
    units: &Arc<dyn UnitOfWork>,
    signal: &StopSignal,
) -> Result<u64, Undone> {
    let work = async {
        alone().await?;
        let seeding = Arc::new(Seeding::of(seeder.name()));
        with_ambient(seeding, seeder.run(container)).await?;
        let wrote = UnitTurn::to_read().await?.written();
        if wrote > 0 {
            counted_on(seeder).await?;
        }
        Ok(wrote)
    };
    let body = async {
        tokio::select! {
            biased;
            ran = work => ran.map_err(Undone::Failed),
            signal = signal.wait() => Err(Undone::Stopped(signal)),
        }
    };
    let spec = UnitSpec::new(SEEDER, ExecutorScope::Job, TransactionPolicy::PerUnit);
    let unkept = |why| Err(Undone::Failed(anyhow::Error::new(why)));
    let ran = run_unit(Some(units), spec, body, Result::is_ok, unkept);
    panic::contain(ran).await.unwrap_or_else(|payload| {
        contained_panic!(
            target: ORM,
            payload.as_ref(),
            "a seeder panicked; nothing it wrote is kept",
            seeder = seeder.name(),
        );
        Err(Undone::Failed(anyhow::Error::msg("it panicked")))
    })
}

/// Wait until no other seeder runs on the database. The run's own lock says so already, unless the
/// server ended the session that holds it.
async fn alone() -> anyhow::Result<()> {
    let taken = async {
        while !try_advisory_lock("nestrs:seed").await? {
            sleep(ASK_EVERY).await;
        }
        Ok(())
    };
    let taken = timeout(Waits::default().lock, taken).await;
    taken.context("another run's seeder did not end")?
}

/// Count each column of the tables `seeder` inserted into past the keys it gave.
async fn counted_on(seeder: &LinkedSeeder) -> anyhow::Result<()> {
    let counted = atomic(async {
        let mut turn = UnitTurn::to_write().await?;
        turn.lease().await?.run(&IDENTITIES).await?;
        turn.keep();
        anyhow::Ok(())
    });
    let Err(met) = counted.await else {
        return Ok(());
    };
    match met.downcast_ref::<EngineError>() {
        Some(far) if far.code() == Some(FAR_BEHIND) => {
            tracing::warn!(
                target: ORM,
                seeder = seeder.name(),
                table = far.table(),
                "a counter is far behind a key given by hand, and its role may not set it",
            );
            Ok(())
        }
        _ => Err(met.context("its tables' own counters did not go past the keys it gave")),
    }
}

/// That `seeder` failed with `met`.
fn failed(seeder: &LinkedSeeder, met: &anyhow::Error) -> Ended {
    // One that names no constraint is of two rows of the call itself.
    let taken = matches!(
        find_in_chain::<RepoError>(met.as_ref()),
        Some(RepoError::UniqueViolation(met)) if met.constraint().is_some()
    );
    let remedy = taken.then_some(
        "a run before wrote it, or it is there, deleted: insert it with `.or_existing(…)`, or start \
         again from an empty database by `migrate fresh`; or a key given by hand met one the \
         database counted: give every key of that table by hand, or in a seeder of their own",
    );
    Ended::failed("seeder failed")
        .with("seeder", seeder.name())
        .with("error", error_message(met.as_ref()))
        .with_some("remedy", remedy)
}

/// That the app did not boot, or that a signal stopped it there.
fn unbooted(met: anyhow::Error) -> Ended {
    match stop_signal("seed").received() {
        Some(signal) => unbegun(signal),
        None => Ended::refused(error_message(met.as_ref())),
    }
}

/// That the run's own session was halted before any seeder ran.
fn halted(halt: &Halt) -> Ended {
    match halt {
        Halt::Failed(met) => Ended::failed("nothing was run").because_of(met),
        Halt::Stopped(signal) | Halt::Cut(signal) => unbegun(*signal),
    }
}

/// That a signal came before any seeder ran.
fn unbegun(signal: Received) -> Ended {
    Ended::stopped(STOPPED, signal).with("outcome", "nothing was run")
}
