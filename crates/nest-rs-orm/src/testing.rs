//! [`TestDatabase`] — a database of a test's own, holding what a list of migrations makes;
//! [`TestAppBuilderExt`], the boot of a test app on one; and [`unqualified`], by which a test reads
//! a statement.

use std::convert::Infallible;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use aws_lc_rs::digest::{SHA256, digest};
use nest_rs_config::Config as _;
use nest_rs_core::__private::hex;
use nest_rs_database::__private::{DatabaseConfig, DirectDialer};
use nest_rs_testing::{__private::on_database, TestAppBuilder, load_project_env, url_on};
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Executor as _};
use tokio::{sync::oneshot, time::timeout};
use tracing::subscriber::NoSubscriber;

use crate::migrations::{CREATE, Migration, Waits, apply_all};

/// What the server shows a test's sessions as.
const NAME: &str = "nestrs test";

/// The day, a number no other clone has, and whether the role may create a database.
const OPENING: &str = "\
SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD'),
       left(replace(gen_random_uuid()::text, '-', ''), 16), rolcreatedb OR rolsuper
FROM pg_roles WHERE rolname = current_user";

/// The clones, the half-made templates and another day's that no other session holds, held from
/// here on. The server may lock today's before it reads the day: no one waits for that name.
const LEFT: &str = "\
SELECT datname::text FROM pg_database
WHERE datname ~ '^nestrs_test_[0-9]{8}_[0-9a-f]{16}(_making|_[0-9a-f]{16})?$'
  AND datname !~ ('^nestrs_test_' || to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD') || '_[0-9a-f]{16}$')
  AND pg_try_advisory_lock(hashtextextended(datname::text, 0))";

/// The boot of a test app on a database of its own.
pub trait TestAppBuilderExt {
    /// Boot on a database of the test's own, holding what `list` makes, on the server
    /// `<PREFIX>_DATABASE__URL` names. It is dropped once the app is. `DatabaseModule` opens it
    /// whatever the app pins or the test seeds, whose pool settings are not read.
    ///
    /// ```
    /// # use nest_rs_orm::__private::{Migration, TestAppBuilderExt as _};
    /// # use nest_rs_testing::HeadlessApp;
    /// # async fn test<App: nest_rs_core::Module>(list: &'static [Migration]) -> anyhow::Result<()> {
    /// let app = HeadlessApp::builder().module::<App>().database(list);
    /// let app = app.build_headless().await?;
    /// # Ok(()) }
    /// ```
    #[must_use]
    fn database(self, list: &'static [Migration]) -> Self;
}

impl TestAppBuilderExt for TestAppBuilder {
    fn database(self, list: &'static [Migration]) -> Self {
        on_database(self, move |app| async move {
            let database = TestDatabase::create(list).await?;
            Ok((app.override_value(database.config.clone()), database))
        })
    }
}

/// A database of a test's own, dropped with this.
///
/// It is cloned from its list's template, which the first test of the day to ask for that
/// list makes, whatever its process.
///
/// ```
/// # use nest_rs_orm::__private::{Migration, TestDatabase};
/// # async fn test(list: &'static [Migration]) -> anyhow::Result<()> {
/// let database = TestDatabase::create(list).await?;
/// let url = database.url();
/// # Ok(()) }
/// ```
pub struct TestDatabase {
    config: DatabaseConfig,
    /// Dropped to say that the test is done.
    in_use: Option<oneshot::Sender<Infallible>>,
    keeper: Option<JoinHandle<()>>,
}

impl TestDatabase {
    /// One holding what `list` makes, on the server `<PREFIX>_DATABASE__URL` names.
    pub async fn create(list: &'static [Migration]) -> Result<Self> {
        load_project_env();
        Self::create_with(DatabaseConfig::load()?, list).await
    }

    /// One on the server `server` names, whatever database it says.
    pub async fn create_with(server: DatabaseConfig, list: &'static [Migration]) -> Result<Self> {
        // One session holds the database from its first to its last, on a runtime of its own:
        // a test stops its clock, or drops this past its runtime.
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().build()?;
        let (lent, config) = oneshot::channel();
        let (in_use, done) = oneshot::channel();
        let keeper = std::thread::spawn(move || {
            // No test hears the runner. Under `Dispatch::none()`, which tracing never registers,
            // a line first reached here could stay silent in the whole process.
            let _silent = tracing::subscriber::set_default(NoSubscriber::new());
            runtime.block_on(keep(server, list, lent, done));
        });
        let config = config.await.context("no thread keeps the database")??;
        Ok(Self {
            config,
            in_use: Some(in_use),
            keeper: Some(keeper),
        })
    }

    /// Its URL, the server's password included.
    pub fn url(&self) -> &str {
        self.config.url.expose_secret()
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        drop(self.in_use.take());
        drop(self.keeper.take().map(JoinHandle::join));
    }
}

/// `text`, a statement's, without the schema each operator, function and type of the server's is
/// named by.
pub fn unqualified(text: &str) -> String {
    let mut pieces = text.split("OPERATOR(pg_catalog.");
    let mut bare = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        bare.push_str(&piece.replacen(')', "", 1));
    }
    bare.replace("pg_catalog.", "")
}

/// Lend a database holding what `list` makes, until the test is `done` with it.
async fn keep(
    server: DatabaseConfig,
    list: &'static [Migration],
    lent: oneshot::Sender<Result<DatabaseConfig>>,
    done: oneshot::Receiver<Infallible>,
) {
    let wait = Waits::default().lock;
    let cloned = timeout(wait, clone_template(&server, list))
        .await
        .with_context(|| format!("still not made after {wait:?}, here or in another test"))
        .flatten()
        .context("no database of the test's own");
    // Where the channel refuses, the test is gone: `done` says so too.
    match cloned {
        Err(met) => drop(lent.send(Err(met))),
        Ok((mut session, database)) => {
            drop(lent.send(Ok(database)));
            drop(done.await);
            // The server gives a session five seconds to end. What stands is the next one's.
            drop(timeout(Duration::from_secs(30), sweep(&mut session)).await);
        }
    }
}

/// A database holding what `list` makes, and the session that holds its name.
///
/// A template bears its name once it is whole, so a clone is asked for without looking. Every
/// test's session is on the server's `postgres`, where locks meet, and end with their holder.
async fn clone_template(
    server: &DatabaseConfig,
    list: &'static [Migration],
) -> Result<(PgConnection, DatabaseConfig)> {
    // First: `on` panics on a URL this refuses.
    let owner = DirectDialer::new(server, NAME)?.user();
    let postgres = DirectDialer::new(&on(server, "postgres"), NAME)?;
    let (mut session, _) = postgres.open().await?;
    // Another role may have left there what a text of ours would call (CVE-2018-1058).
    run(&mut session, "SET search_path = pg_catalog".to_owned()).await?;
    let opening = sqlx::query_as(OPENING).fetch_one(&mut session).await?;
    let (day, number, may): (String, String, bool) = opening;
    let url = server.url.variable();
    ensure!(may, "the role {url} signs in as needs `CREATEDB`");
    let template = template_name(&day, &owner, list);
    let clone = format!("{template}_{number}");
    lock(&mut session, &clone).await?;
    if !copy(&mut session, &template, &clone).await? {
        let making = format!("{template}_making");
        lock(&mut session, &making).await?;
        // Another test may have made it meanwhile.
        while !copy(&mut session, &template, &clone).await? {
            make(&mut session, server, list, &making, &template).await?;
        }
        let unlock = format!("SELECT pg_advisory_unlock(hashtextextended('{making}', 0))");
        run(&mut session, unlock).await?;
    }
    Ok((session, on(server, &clone)))
}

/// Make `template`, under the name `making` until it is whole.
async fn make(
    session: &mut PgConnection,
    server: &DatabaseConfig,
    list: &'static [Migration],
    making: &str,
    template: &str,
) -> Result<()> {
    // One whose maker was killed.
    drop_database(session, making).await?;
    run(session, format!("CREATE DATABASE {making}")).await?;
    let dialer = DirectDialer::new(&on(server, making), NAME)?;
    if !list.is_empty()
        && let Err(refused) = apply_all(list, dialer).await
    {
        drop(drop_database(session, making).await);
        return Err(refused.into());
    }
    let whole = format!(
        "ALTER DATABASE {making} ALLOW_CONNECTIONS false; \
         ALTER DATABASE {making} RENAME TO {template}"
    );
    Ok(run(session, whole).await?)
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
    format!("nestrs_test_{day}_{}", hex(&of.as_ref()[..8], &mut [0; 16]))
}

/// Copy `template` to `clone`, and say whether there is such a template. One another role made is
/// refused: a trigger of theirs would run as this one.
async fn copy(session: &mut PgConnection, template: &str, clone: &str) -> Result<bool> {
    let copy = format!("CREATE DATABASE {clone} TEMPLATE {template}");
    match run(session, copy).await {
        Err(sqlx::Error::Database(met)) if met.code().as_deref() == Some("3D000") => {
            return Ok(false);
        }
        ran => ran?,
    }
    let owner = format!(
        "SELECT pg_get_userbyid(datdba)::text FROM pg_database \
         WHERE datname = '{template}' AND pg_get_userbyid(datdba) <> current_user"
    );
    let owner = sqlx::query_scalar(AssertSqlSafe(owner));
    let owner: Option<String> = owner.fetch_optional(&mut *session).await?;
    if let Some(owner) = owner {
        drop(drop_database(session, clone).await);
        bail!("the database `{template}` belongs to the role `{owner}`, not to this one: drop it");
    }
    Ok(true)
}

/// Drop each of ours that no other session holds, this test's among them, whatever one answers.
async fn sweep(session: &mut PgConnection) -> sqlx::Result<()> {
    let left: Vec<String> = sqlx::query_scalar(LEFT).fetch_all(&mut *session).await?;
    for name in left {
        drop(drop_database(session, &name).await);
    }
    Ok(())
}

/// Drop the database `name`, where there is one, and end every session on it.
async fn drop_database(session: &mut PgConnection, name: &str) -> sqlx::Result<()> {
    let gone = format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)");
    run(session, gone).await
}

/// Hold `name` until the session ends, or lets go of it. A test that waits here stops no
/// making: `CREATE INDEX CONCURRENTLY` waits for the sessions of its own database alone.
async fn lock(session: &mut PgConnection, name: &str) -> sqlx::Result<()> {
    let lock = format!("SELECT pg_advisory_lock(hashtextextended('{name}', 0))");
    run(session, lock).await
}

/// Run `statement`, whose every word is ours.
async fn run(session: &mut PgConnection, statement: String) -> sqlx::Result<()> {
    let statement = sqlx::raw_sql(AssertSqlSafe(statement));
    session.execute(statement).await.map(drop)
}

/// `server`, on its database `name`.
fn on(server: &DatabaseConfig, name: &str) -> DatabaseConfig {
    DatabaseConfig {
        url: url_on(server.url.expose_secret(), name).into(),
        ..server.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations::{Down, Part};

    const POST: Migration = Migration {
        name: "1_post",
        outside: false,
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
