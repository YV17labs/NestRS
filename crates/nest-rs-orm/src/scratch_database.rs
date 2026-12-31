//! [`ScratchDatabase`] — a database of its asker's own, holding what a list of migrations makes, and
//! dropped with it.

use std::convert::Infallible;
use std::thread::JoinHandle;
use std::time::Duration;

use aws_lc_rs::digest::{SHA256, digest};
use nest_rs_core::__private::hex;
use nest_rs_core::error_message;
use nest_rs_database::__private::{DatabaseConfig, DirectDialer, EngineError, ErrorClass};
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Executor as _};
use tokio::{sync::oneshot, time::timeout};
use tracing::subscriber::NoSubscriber;

use crate::ended::Ended;
use crate::migrations::{CREATE, Migration, Waits, apply_all};

/// What the server shows the sessions of a scratch database as.
const NAME: &str = "nestrs scratch";

/// The day, a number no other clone has, and whether the role may create a database.
const OPENING: &str = "\
SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD'),
       left(replace(gen_random_uuid()::text, '-', ''), 16), rolcreatedb OR rolsuper
FROM pg_roles WHERE rolname = current_user";

/// The clones and another day's templates that no other session holds, whichever database of the
/// server it took its lock on. A name let go of is never taken again, so none is locked here.
const LEFT: &str = "\
SELECT datname::text FROM pg_database
WHERE datname ~ '^nestrs_scratch_[0-9a-f]{16}_[0-9]{8}(_[0-9a-f]{16})?$'
  AND datname !~ ('_[0-9a-f]{16}_' || to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD') || '$')
  AND NOT EXISTS (
      SELECT FROM pg_locks WHERE locktype = 'advisory' AND pid <> pg_backend_pid()
         AND (classid::bigint << 32 | objid::bigint) = hashtextextended(datname::text, 0))";

/// The message of what ends with none.
const NONE: &str = "no scratch database";

/// A database of its asker's own, dropped with this.
///
/// It is cloned from its list's template, which the first of the day to ask for that list makes,
/// whatever its process.
///
/// ```
/// # use nest_rs_database::__private::DatabaseConfig;
/// # use nest_rs_orm::__private::{Ended, Migration, ScratchDatabase};
/// # async fn made(server: DatabaseConfig, list: &'static [Migration]) -> Result<(), Ended> {
/// let database = ScratchDatabase::create(server, list).await?;
/// let url = &database.config().url;
/// # Ok(()) }
/// ```
pub struct ScratchDatabase {
    config: DatabaseConfig,
    /// Dropped to say that its asker is done.
    in_use: Option<oneshot::Sender<Infallible>>,
    keeper: Option<JoinHandle<()>>,
}

/// What makes a scratch database where no template of its list stands.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Made {
    /// The template it makes first, which stays for the next of the day.
    ByATemplate,
    /// The list itself.
    Alone,
}

impl ScratchDatabase {
    /// One holding what `list` makes, on the server `server` names.
    pub async fn create(server: DatabaseConfig, list: &'static [Migration]) -> Result<Self, Ended> {
        Self::open(server, list, Made::ByATemplate).await
    }

    /// The same, which leaves no template of `list` on the server: its asker is the only one.
    pub async fn alone(server: DatabaseConfig, list: &'static [Migration]) -> Result<Self, Ended> {
        Self::open(server, list, Made::Alone).await
    }

    async fn open(
        server: DatabaseConfig,
        list: &'static [Migration],
        made: Made,
    ) -> Result<Self, Ended> {
        // One session holds the database from its first to its last, on a runtime of its own:
        // a test stops its clock, or drops this past its runtime.
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime
            .enable_all()
            .build()
            .map_err(|met| none(error_message(&met)))?;
        let (lent, config) = oneshot::channel();
        let (in_use, done) = oneshot::channel();
        let keeper = std::thread::spawn(move || {
            // No one hears the runner. Under `Dispatch::none()`, which tracing never registers,
            // a line first reached here could stay silent in the whole process.
            let _silent = tracing::subscriber::set_default(NoSubscriber::new());
            runtime.block_on(keep(server, list, made, lent, done));
        });
        let config = config.await.map_err(|met| none(error_message(&met)))??;
        Ok(Self {
            config,
            in_use: Some(in_use),
            keeper: Some(keeper),
        })
    }

    /// What opens it.
    pub fn config(&self) -> &DatabaseConfig {
        &self.config
    }
}

impl Drop for ScratchDatabase {
    fn drop(&mut self) {
        drop(self.in_use.take());
        drop(self.keeper.take().map(JoinHandle::join));
    }
}

/// That there is none, and `why`.
fn none(why: impl ToString) -> Ended {
    Ended::failed(NONE).with("why", why)
}

/// That there is none, which the server said as `met`.
fn refused(met: sqlx::Error) -> Ended {
    Ended::failed(NONE).because_of(&met)
}

/// Lend a database holding what `list` makes, until its asker is `done` with it.
async fn keep(
    server: DatabaseConfig,
    list: &'static [Migration],
    made: Made,
    lent: oneshot::Sender<Result<DatabaseConfig, Ended>>,
    done: oneshot::Receiver<Infallible>,
) {
    let wait = Waits::default().lock;
    let cloned = timeout(wait, clone_template(&server, list, made)).await;
    let cloned = cloned.unwrap_or_else(|_| {
        Err(none(format!(
            "still not made after {wait:?}, here or in another process"
        )))
    });
    // Where the channel refuses, the asker is gone: `done` says so too.
    match cloned {
        Err(met) => drop(lent.send(Err(met))),
        Ok((mut session, clone)) => {
            drop(lent.send(Ok(on(&server, &clone))));
            drop(done.await);
            // The server gives a session five seconds to end, and ends a drop by a checkpoint, of half
            // a minute under load: its own first, and what stands is the next one's.
            let own = drop_database(&mut session, &clone);
            drop(timeout(Duration::from_secs(120), own).await);
            drop(timeout(Duration::from_secs(30), sweep(&mut session)).await);
        }
    }
}

/// The name of a database holding what `list` makes, and the session that holds it.
///
/// A template bears its name once it is whole, so a clone is asked for without looking. The
/// session is on the database `server` names, or on `postgres` where there is none of that name.
async fn clone_template(
    server: &DatabaseConfig,
    list: &'static [Migration],
    made: Made,
) -> Result<(PgConnection, String), Ended> {
    let named = dialer(server.clone())?;
    let mut opened = named.open().await;
    if opened.as_ref().is_err_and(|met| {
        met.downcast_ref::<EngineError>()
            .is_some_and(|met| met.class() == ErrorClass::UnknownDatabase)
    }) {
        opened = dialer(on(server, "postgres"))?.open().await;
    }
    let (mut session, _) = opened.map_err(|met| none(error_message(met.as_ref())))?;
    // Another role may have left there what a text of ours would call (CVE-2018-1058).
    run(&mut session, "SET search_path = pg_catalog".to_owned()).await?;
    let opening = sqlx::query_as(OPENING).fetch_one(&mut session).await;
    let (day, number, may): (String, String, bool) = opening.map_err(refused)?;
    if !may {
        let url = server.url.variable();
        return Err(none(format!("the role {url} signs in as needs `CREATEDB`")));
    }
    let template = template_name(&day, &named.user(), list);
    let clone = format!("{template}_{number}");
    lock(&mut session, &clone).await?;
    if copy(&mut session, &template, &clone).await? {
        return Ok((session, clone));
    }
    if made == Made::Alone {
        build(&mut session, server, list, &clone).await?;
    } else {
        lock(&mut session, &template).await?;
        // Another process may have made it meanwhile.
        while !copy(&mut session, &template, &clone).await? {
            build(&mut session, server, list, &clone).await?;
            if !name_template(&mut session, &clone, &template).await? {
                break;
            }
        }
        let unlock = format!("SELECT pg_advisory_unlock(hashtextextended('{template}', 0))");
        run(&mut session, unlock).await?;
    }
    Ok((session, clone))
}

/// Make the whole `clone` the `template`, and say whether it is. One made meanwhile keeps the
/// name, which is the server's own: a maker on another database waits for no lock of this one.
async fn name_template(
    session: &mut PgConnection,
    clone: &str,
    template: &str,
) -> Result<bool, Ended> {
    let named = format!(
        "ALTER DATABASE {clone} ALLOW_CONNECTIONS false; \
         ALTER DATABASE {clone} RENAME TO {template}"
    );
    // One transaction, so a clone that takes no name still takes connections.
    match run(session, named).await {
        Err(met) if has_code(&met, &["42P04", "23505"]) => Ok(false),
        ran => ran.map(|()| true),
    }
}

/// Make the database `name` of what `list` makes, or none.
async fn build(
    session: &mut PgConnection,
    server: &DatabaseConfig,
    list: &'static [Migration],
    name: &str,
) -> Result<(), Ended> {
    run(session, format!("CREATE DATABASE {name}")).await?;
    let dialer = dialer(on(server, name))?;
    if !list.is_empty()
        && let Err(refused) = apply_all(list, dialer).await
    {
        drop(drop_database(session, name).await);
        return Err(refused);
    }
    Ok(())
}

/// The template of `list` that serves on `day`, named for all that makes it: the record's own
/// table, its owner, since another role may not clone it, and what each migration applies.
fn template_name(day: &str, owner: &str, list: &[Migration]) -> String {
    let mut made_of = vec![CREATE, owner];
    for migration in list {
        let outside = if migration.outside { "outside" } else { "" };
        made_of.extend([migration.name, outside, migration.up.sql]);
    }
    let of = digest(&SHA256, made_of.join("\0").as_bytes());
    format!(
        "nestrs_scratch_{}_{day}",
        hex(&of.as_ref()[..8], &mut [0; 16])
    )
}

/// Copy `template` to `clone`, and say whether there is such a template. One another role made is
/// refused: a trigger of theirs would run as this one.
async fn copy(session: &mut PgConnection, template: &str, clone: &str) -> Result<bool, Ended> {
    let copy = format!("CREATE DATABASE {clone} TEMPLATE {template}");
    match run(session, copy).await {
        Err(met) if has_code(&met, &["3D000"]) => return Ok(false),
        ran => ran?,
    }
    let owner = format!(
        "SELECT pg_get_userbyid(datdba)::text FROM pg_database \
         WHERE datname = '{template}' AND pg_get_userbyid(datdba) <> current_user"
    );
    let owner = sqlx::query_scalar(AssertSqlSafe(owner));
    let owner: Option<String> = owner.fetch_optional(&mut *session).await.map_err(refused)?;
    if let Some(owner) = owner {
        drop(drop_database(session, clone).await);
        return Err(none(format!(
            "the database `{template}` belongs to the role `{owner}`, not to this one: drop it"
        )));
    }
    Ok(true)
}

/// Whether the server refused with one of `codes`.
fn has_code(met: &Ended, codes: &[&str]) -> bool {
    let code = met.field("code").unwrap_or_default();
    codes.iter().any(|one| code.starts_with(one))
}

/// Drop each of ours that no other session holds, whatever one answers.
async fn sweep(session: &mut PgConnection) -> Result<(), Ended> {
    let left: Vec<String> = sqlx::query_scalar(LEFT)
        .fetch_all(&mut *session)
        .await
        .map_err(refused)?;
    for name in left {
        drop(drop_database(session, &name).await);
    }
    Ok(())
}

/// Drop the database `name`, where there is one, and end every session on it.
async fn drop_database(session: &mut PgConnection, name: &str) -> Result<(), Ended> {
    let gone = format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)");
    run(session, gone).await
}

/// Hold `name` until the session ends, or lets go of it. An asker that waits here stops no
/// making: `CREATE INDEX CONCURRENTLY` waits for the sessions of its own database alone.
async fn lock(session: &mut PgConnection, name: &str) -> Result<(), Ended> {
    let lock = format!("SELECT pg_advisory_lock(hashtextextended('{name}', 0))");
    run(session, lock).await
}

/// `server`, on its database `name`.
fn on(server: &DatabaseConfig, name: &str) -> DatabaseConfig {
    DatabaseConfig {
        url: server.url.on(name),
        ..server.clone()
    }
}

/// What opens a session of ours as `config` says.
fn dialer(config: DatabaseConfig) -> Result<DirectDialer, Ended> {
    DirectDialer::new(&config, NAME).map_err(|met| none(error_message(&met)))
}

/// Run `statement`, whose every word is ours.
async fn run(session: &mut PgConnection, statement: String) -> Result<(), Ended> {
    let statement = sqlx::raw_sql(AssertSqlSafe(statement));
    session.execute(statement).await.map(drop).map_err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations::{Down, Part};

    const POST: Migration = Migration {
        name: "1_post",
        unfinished: false,
        outside: false,
        replaces: &[],
        up: Part {
            sql: "CREATE TABLE post ()",
            line: 1,
            statements: &[],
        },
        down: Down::Never { why: "it holds" },
    };

    #[test]
    fn a_template_is_named_for_all_that_makes_it() {
        let name = template_name("20260101", "app", &[POST]);
        let with = |change: fn(&mut Migration)| {
            let mut post = POST;
            change(&mut post);
            template_name("20260101", "app", &[post])
        };
        assert_eq!(with(|post| post.down = Down::Never { why: "said" }), name);
        let others = [
            with(|post| post.name = "2_post"),
            with(|post| post.outside = true),
            with(|post| post.up.sql = "CREATE TABLE posts ()"),
            template_name("20260101", "app", &[POST, POST]),
            template_name("20260101", "other", &[POST]),
            template_name("20260102", "app", &[POST]),
        ];
        assert!(!others.contains(&name), "{name} among {others:?}");
    }
}
