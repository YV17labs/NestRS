//! [`prove_entities`] — the boot's proof that a database holds what an app's entities say.

use std::time::Duration;

use nest_rs_core::{Attempt, Backoff, Unproved, process_seed, prove};

use crate::difference::{Difference, Differing, differences, looked_in, resized};
use crate::engine::Catalog;
use crate::engine_error::EngineError;
use crate::entity::EntityInfo;
use crate::pool::DatabasePool;
use crate::target::ORM;

/// Prove within `wait` that the database of `pool` holds what `entities` say, or refuse in one
/// text, each difference on a line. One the app runs with is said at `warn`, and so are all the sizes
/// of an entity, on one line.
///
/// While a migration runs, what refuses may be a state half done: the tables are read again,
/// as where another session holds one of them, or where the connection reading them was lost.
/// For no entity, nothing is asked.
pub(crate) async fn prove_entities(
    pool: &DatabasePool,
    entities: &[&'static EntityInfo],
    wait: Duration,
) -> anyhow::Result<()> {
    if entities.is_empty() {
        return Ok(());
    }
    let proved = prove(
        wait,
        Backoff::RECONNECT,
        process_seed(),
        |_| {},
        |_left| async move {
            let read = async { pool.lease().await?.catalog(entities).await };
            let catalog = read.await.map_err(|met| {
                let clears = met.class().may_clear();
                let met = unread(pool, met);
                if !clears {
                    return Attempt::Refused(met);
                }
                let error = nest_rs_core::error_message(met.as_ref());
                tracing::warn!(target: ORM, %error, "reading the tables again");
                Attempt::Failed(met)
            })?;
            let met = differences(entities, &catalog.schemas, &catalog.tables);
            match refusal(pool.name(), &catalog, &met) {
                None => Ok(met),
                Some(refusal) if catalog.migrating => {
                    let pool = pool.name();
                    tracing::info!(target: ORM, pool, "waiting for the running migration");
                    Err(Attempt::Failed(refusal))
                }
                Some(refusal) => Err(Attempt::Refused(refusal)),
            }
        },
    );
    let met = proved.await.map_err(|unproved| match unproved {
        Unproved::Refused(refusal) => refusal,
        Unproved::Spent { last, .. } => {
            last.unwrap_or_else(|| unread(pool, EngineError::unanswered()))
        }
    })?;
    let (sizes, others): (Vec<_>, Vec<_>) = met
        .into_iter()
        .partition(|met| matches!(met.what, Differing::Size(_)));
    let sizes = sizes.chunk_by(|one, next| one.entity.id == next.entity.id);
    let told = others.iter().map(ToString::to_string);
    for difference in told.chain(sizes.map(resized)) {
        tracing::warn!(target: ORM, difference, "an entity and its table differ");
    }
    tracing::info!(target: ORM, entities = entities.len(), "entities compared with their tables");
    Ok(())
}

/// What an operator reads where the tables were not read.
fn unread(pool: &DatabasePool, met: EngineError) -> anyhow::Error {
    let database = pool.name();
    let unread = format!("The tables of the database at {database} were not read");
    anyhow::Error::new(met).context(unread)
}

/// What an operator reads where one of `met` refuses the boot.
fn refusal(database: &str, catalog: &Catalog, met: &[Difference]) -> Option<anyhow::Error> {
    let refused = met.iter().filter(|met| met.refuses());
    let refused: Vec<_> = refused.map(ToString::to_string).collect();
    if refused.is_empty() {
        return None;
    }
    Some(if catalog.migrating {
        anyhow::anyhow!(
            "A migration still runs on the database at {database}, which is not yet what this \
             app's entities say: start the app once it ends"
        )
    } else if catalog.tables.iter().all(Option::is_none) {
        let schemas = looked_in(&catalog.schemas);
        anyhow::anyhow!(
            "The database at {database} holds none of this app's tables in {schemas}; run \
             `migrate up`"
        )
    } else {
        anyhow::anyhow!(
            "The database at {database} is not what this app's entities say; run `migrate up`, \
             or draft what follows with `nestrs g migration <name>`:\n  {}",
            refused.join("\n  ")
        )
    })
}
