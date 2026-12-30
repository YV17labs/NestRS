//! [`TestDatabase`] — a database of a test's own, holding what a list of migrations makes;
//! [`TestAppBuilderExt`], the boot of a test app on one; and [`unqualified`], by which a test reads
//! a statement.

use anyhow::{Context as _, Result};
use nest_rs_config::Config as _;
use nest_rs_database::__private::DatabaseConfig;
use nest_rs_testing::{__private::on_database, TestAppBuilder, load_project_env};

use crate::migrations::Migration;
use crate::scratch_database::ScratchDatabase;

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
            Ok((app.override_value(database.0.config().clone()), database))
        })
    }
}

/// A database of a test's own, dropped with this: a [`ScratchDatabase`] of its list.
///
/// ```
/// # use nest_rs_orm::__private::{Migration, TestDatabase};
/// # async fn test(list: &'static [Migration]) -> anyhow::Result<()> {
/// let database = TestDatabase::create(list).await?;
/// let url = database.url();
/// # Ok(()) }
/// ```
pub struct TestDatabase(ScratchDatabase);

impl TestDatabase {
    /// One holding what `list` makes, on the server `<PREFIX>_DATABASE__URL` names.
    pub async fn create(list: &'static [Migration]) -> Result<Self> {
        load_project_env();
        Self::create_with(DatabaseConfig::load()?, list).await
    }

    /// One on the server `server` names, whatever database it says.
    pub async fn create_with(server: DatabaseConfig, list: &'static [Migration]) -> Result<Self> {
        let made = ScratchDatabase::create(server, list).await;
        made.map(Self).context("no database of the test's own")
    }

    /// Run on it the seeders `M` lists, as [`seed`](crate::__private::seed) does, and answer how many
    /// rows they wrote, or what failed. No environment is asked: it is the test's own. Run twice, it
    /// says of an app's seeders that the second time writes nothing.
    ///
    /// ```
    /// # use nest_rs_orm::__private::TestDatabase;
    /// # async fn test<SeedModule: nest_rs_core::Module>(database: TestDatabase) -> anyhow::Result<()> {
    /// database.seed::<SeedModule>().await?;
    /// assert_eq!(database.seed::<SeedModule>().await?, 0);
    /// # Ok(()) }
    /// ```
    #[cfg(feature = "seed")]
    pub async fn seed<M: nest_rs_core::Module>(&self) -> Result<u64> {
        Ok(crate::seed::seeded::<M>(self.0.config().clone(), None).await?)
    }

    /// Its URL, the server's password included.
    pub fn url(&self) -> &str {
        self.0.config().url.expose_secret()
    }
}

/// The one it is, which a draft may empty.
impl AsRef<ScratchDatabase> for TestDatabase {
    fn as_ref(&self) -> &ScratchDatabase {
        &self.0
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
