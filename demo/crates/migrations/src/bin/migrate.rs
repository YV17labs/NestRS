use anyhow::{Context, Result, bail};
use migrations::Migrator;
use nest_rs::config::Environment;
use nest_rs::core::logging::{LogSettings, install_console};
use nest_rs::seaorm::RepoError;
use sea_orm_migration::MigratorTrait;

#[nest_rs::main]
async fn main() -> Result<()> {
    install_console(&LogSettings::from_env()?);

    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let environment = Environment::from_env();
    if let [verb @ ("fresh" | "refresh" | "reset"), named @ ..] = &words[..]
        && *named != ["--in", environment.as_str()]
        && (environment.is_deployed() || !named.is_empty())
    {
        bail!(
            "{verb} empties the database, and this process is in {0}: to go on, migrate {verb} --in {0}",
            environment.as_str()
        );
    }

    let conn = nest_rs::seaorm::connect_from_env().await?;
    let migrated = match words.first().copied() {
        Some("up") => Migrator::up(&conn, None).await,
        Some("down") => {
            let steps: u32 = match words.get(1) {
                Some(arg) => arg.parse().context("steps must be a positive integer")?,
                None => 1,
            };
            let applied = Migrator::get_applied_migrations(&conn)
                .await
                .map_err(RepoError::from)?
                .len();
            if steps as usize > applied {
                bail!("nothing was undone: down {steps} asked, {applied} applied");
            }
            Migrator::down(&conn, Some(steps)).await
        }
        Some("fresh") => Migrator::fresh(&conn).await,
        Some("refresh") => Migrator::refresh(&conn).await,
        Some("reset") => Migrator::reset(&conn).await,
        Some("status") => Migrator::status(&conn).await,
        other => bail!(
            "usage: migrate <up|down [N]|status>, or <fresh|refresh|reset> [--in <environment>] (got {other:?})"
        ),
    };
    migrated.map_err(RepoError::from)?;
    Ok(())
}
