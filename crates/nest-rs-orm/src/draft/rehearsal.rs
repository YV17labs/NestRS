//! [`Rehearsal`] — the scratch database a draft is played on, statement by statement, and what it
//! holds after each.

use nest_rs_core::error_message;
use nest_rs_database::__private::{Catalog, DirectDialer, EntityInfo, TableShape, catalog};
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Executor as _, Row as _};

use super::names::{Name, Names};
use super::piece::{Piece, Place};
use super::standing::{STANDING, Standing};
use crate::ended::Ended;
use crate::migrations::lost;
use crate::scratch_database::ScratchDatabase;

/// What the server shows the session of a draft as.
const NAME: &str = "nestrs draft";

pub(super) struct Rehearsal {
    session: PgConnection,
    entities: Vec<&'static EntityInfo>,
}

/// What the database holds: as the boot compares it with the entities, and as a statement says it.
pub(super) struct Reading {
    pub(super) catalog: Catalog,
    pub(super) standing: Standing,
}

/// How a piece went.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Played {
    Whole,
    /// It stands, and Postgres refuses what undoes it, which is left to the developer.
    NotUndone,
    /// Postgres refused it, in these words, and it is left to the developer.
    Refused(String),
}

impl Reading {
    pub(super) fn names(&self) -> Names<'_> {
        Names(&self.standing)
    }

    /// What the boot sees of `table`, one of an entity's.
    pub(super) fn shape(&self, table: &Name) -> Option<&TableShape> {
        let whole = table.to_string();
        let mut shapes = self.catalog.tables.iter().flatten();
        shapes.find(|shape| shape.name == whole)
    }

    /// Whether a constraint of `table` is named `name`.
    pub(super) fn constrains(&self, table: &Name, name: &str) -> bool {
        let table = self.standing.table(table);
        table.is_some_and(|table| table.constraints.contains(name))
    }
}

impl Rehearsal {
    /// On `database`, which it changes, emptied of the rows its migrations put there: what fails on
    /// a row is met by the developer's own `migrate up`, and a draft reads the schema alone.
    pub(super) async fn on(
        database: &ScratchDatabase,
        entities: &[&'static EntityInfo],
    ) -> Result<Self, Ended> {
        let dialer = DirectDialer::new(database.config(), NAME);
        let dialer = dialer.map_err(|met| Ended::unwritten(error_message(&met)))?;
        let opened = dialer.open().await;
        let (session, _) = opened.map_err(|met| Ended::unwritten(error_message(met.as_ref())))?;
        let mut rehearsal = Self {
            session,
            entities: entities.to_vec(),
        };
        let quiet = "SET client_min_messages = error";
        rehearsal.run(quiet).await.map_err(|met| unread(&met))?;
        let reading = rehearsal.read().await?;
        let filled = reading.standing.tables.iter().filter(|table| table.filled);
        let filled: Vec<_> = filled
            .map(|table| reading.names().relation(&table.name))
            .collect();
        if !filled.is_empty() {
            let emptied = format!("TRUNCATE {} CASCADE", filled.join(", "));
            rehearsal.run(&emptied).await.map_err(|met| unread(&met))?;
        }
        Ok(rehearsal)
    }

    pub(super) async fn read(&mut self) -> Result<Reading, Ended> {
        let held = catalog(&mut self.session, &self.entities).await;
        let catalog = held.map_err(|met| Ended::unwritten(error_message(&met)))?;
        let rows = sqlx::raw_sql(STANDING).fetch_all(&mut self.session).await;
        let standing = rows.and_then(|rows| {
            let told: String = rows.last().ok_or(sqlx::Error::RowNotFound)?.try_get(0)?;
            serde_json::from_str(&told).map_err(|met| sqlx::Error::Decode(met.into()))
        });
        Ok(Reading {
            catalog,
            standing: standing.map_err(|met| unread(&met))?,
        })
    }

    /// Run `piece`, then what undoes it and it again. What Postgres refuses is made a line for the
    /// developer to write: `Err` is a server that no longer answers.
    pub(super) async fn play(&mut self, piece: &mut Piece) -> Result<Played, Ended> {
        let up = piece.plays();
        if let Err(met) = self.run(&up).await {
            let words = words(&met)?;
            piece.refused(&words);
            return Ok(Played::Refused(words));
        }
        let Some(down) = piece.undoes() else {
            return Ok(Played::Whole);
        };
        // One outside a transaction is a statement each way.
        let bounds = match piece.place {
            Place::Outside => None,
            _ => Some(("BEGIN", "ROLLBACK")),
        };
        if let Some((begin, _)) = bounds {
            self.run(begin).await.map_err(|met| unread(&met))?;
        }
        let ran = match self.run(&down).await {
            Ok(()) => self.run(&up).await,
            refused => refused,
        };
        if let Some((_, rollback)) = bounds {
            self.run(rollback).await.map_err(|met| unread(&met))?;
        }
        let Err(met) = ran else {
            return Ok(Played::Whole);
        };
        piece.undone_refused(&words(&met)?);
        Ok(Played::NotUndone)
    }

    async fn run(&mut self, sql: &str) -> Result<(), sqlx::Error> {
        if sql.is_empty() {
            return Ok(());
        }
        let ran = sqlx::raw_sql(AssertSqlSafe(sql.to_owned()));
        self.session.execute(ran).await.map(drop)
    }
}

/// That the draft ends, for what `met` says of the server or of what it holds.
fn unread(met: &sqlx::Error) -> Ended {
    Ended::unwritten("the scratch database did not answer").because_of(met)
}

/// Why Postgres refused a statement, in its own words: the names of the schema and no value, for
/// its tables are empty.
fn words(met: &sqlx::Error) -> Result<String, Ended> {
    if lost(met) {
        return Err(unread(met));
    }
    let refused = Ended::unwritten("refused").because_of(met);
    let said = ["error", "because"].map(|name| refused.field(name));
    let said: Vec<_> = said.into_iter().flatten().collect();
    Ok(match said[..] {
        [] => refused.field("code").unwrap_or_default().to_owned(),
        _ => said.join(": "),
    })
}
