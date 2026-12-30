//! [`Rehearsal`] — the scratch database a draft is played on, statement by statement, and what it
//! holds after each.

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use nest_rs_core::error_message;
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    Catalog, ColumnShape, DirectDialer, EntityInfo, TableShape, catalog, text_in_sql,
};
use serde::de::DeserializeOwned;
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Executor as _, Row as _};

use super::names::{Name, Names};
use super::piece::{Piece, Place, Undone};
use super::standing::{STANDING, Standing};
use crate::ended::Ended;
use crate::migrations::lost;
use crate::scratch_database::ScratchDatabase;

/// What the server shows the session of a draft as.
const NAME: &str = "nestrs draft";

pub(super) struct Rehearsal {
    session: PgConnection,
    entities: Vec<&'static EntityInfo>,
    /// The tables a statement held a lock on since one was read.
    held: BTreeSet<Name>,
}

/// What the database holds: as the boot compares it with the entities, and as a statement says it.
pub(super) struct Reading {
    pub(super) catalog: Catalog,
    pub(super) standing: Standing,
    pub(super) entities: Vec<&'static EntityInfo>,
    /// Those of each table that stands or is to.
    of: BTreeMap<Name, Vec<&'static EntityInfo>>,
}

/// How a piece went.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Played {
    Whole,
    /// It stands, and no way down passes it.
    ForGood,
    /// It stands, and Postgres refuses what undoes it, which is left to the developer.
    NotUndone,
    /// Postgres refused it, in these words, and it is left to the developer.
    Refused(String),
}

impl Played {
    /// Say in `words`, which say what was done, what is left of it to write.
    pub(super) fn told(&self, words: &mut String) {
        match self {
            Self::Whole => {}
            Self::ForGood => words.push_str("; no `down` passes it"),
            Self::NotUndone => words.push_str("; to write: what undoes it"),
            Self::Refused(_) => "to write: Postgres refuses it as drafted".clone_into(words),
        }
    }
}

impl Reading {
    /// Where the rows of `entity` stand, or are to.
    pub(super) fn table_of(&self, entity: &EntityInfo) -> Name {
        self.standing.table_of(&entity.table.to_string())
    }

    /// Each entity whose rows stand in `table`, or are to.
    pub(super) fn entities_of(&self, table: &Name) -> &[&'static EntityInfo] {
        self.of.get(table).map_or(&[], Vec::as_slice)
    }

    pub(super) fn names(&self) -> Names<'_> {
        Names(&self.standing)
    }

    /// What the boot sees of `table`, one of an entity's.
    pub(super) fn shape(&self, table: &Name) -> Option<&TableShape> {
        let whole = table.to_string();
        let mut shapes = self.catalog.tables.iter().flatten();
        shapes.find(|shape| shape.name == whole)
    }

    /// What it sees of `column` there.
    pub(super) fn column_shape(&self, table: &Name, column: &str) -> Option<&ColumnShape> {
        let mut columns = self.shape(table)?.columns.iter();
        columns.find(|held| held.name == column)
    }

    /// Say of each column whether the table fills it. The boot takes one a trigger may fill for
    /// filled, and a draft asks.
    fn fill(&mut self) {
        let triggered = self.standing.tables.iter();
        for table in triggered.filter(|table| !table.triggers.is_empty()) {
            let whole = table.name.to_string();
            let shapes = self.catalog.tables.iter_mut().flatten();
            for shape in shapes.filter(|shape| shape.name == whole) {
                for (column, held) in shape.columns.iter_mut().zip(&table.columns) {
                    column.filled = held.filled;
                }
            }
        }
    }

    /// The trigger that may fill a column of `table`, where there is one.
    pub(super) fn trigger(&self, table: &Name) -> Option<&str> {
        let triggers = &self.standing.table(table)?.triggers;
        triggers.first().map(String::as_str)
    }

    /// Whether a constraint of `table` is named `name`.
    pub(super) fn constrains(&self, table: &Name, name: &str) -> bool {
        let table = self.standing.table(table);
        table.is_some_and(|table| table.constraints.contains(name))
    }
}

/// The text of a default, as [`STANDING`] reads one: each function and operator the server's own.
const PRINTED: &str = "\
SELECT pg_catalog.pg_get_expr(d.adbin, d.adrelid) FROM pg_catalog.pg_attrdef d
JOIN pg_catalog.pg_attribute a
    ON a.attrelid OPERATOR(pg_catalog.=) d.adrelid AND a.attnum OPERATOR(pg_catalog.=) d.adnum
WHERE d.adrelid OPERATOR(pg_catalog.=) {of}::pg_catalog.regclass
    AND a.attname OPERATOR(pg_catalog.=) {column}";

/// Each table the transaction this ends holds a lock on. None is changed without: neither one that
/// inherits, nor one a trigger of the database's reaches.
const HELD: &str = r#"
SET LOCAL search_path = pg_catalog;
SELECT json_agg(json_build_object('schema', n.nspname, 'name', c.relname))::text
FROM pg_locks l
JOIN pg_class c ON c.oid = l.relation
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE l.pid = pg_backend_pid() AND l.locktype = 'relation'"#;

impl Rehearsal {
    /// On `database`, which it changes, emptied of the rows its migrations put there: what fails on
    /// a row is met by the developer's own `migrate up`, and a draft reads the schema alone. What it
    /// holds first comes with it.
    pub(super) async fn on(
        database: &ScratchDatabase,
        entities: &[&'static EntityInfo],
    ) -> Result<(Self, Reading), Ended> {
        let dialer = DirectDialer::new(database.config(), NAME);
        let dialer = dialer.map_err(|met| Ended::unwritten(error_message(&met)))?;
        let opened = dialer.open().await;
        let (session, _) = opened.map_err(|met| Ended::unwritten(error_message(met.as_ref())))?;
        let mut rehearsal = Self {
            session,
            entities: entities.to_vec(),
            held: BTreeSet::new(),
        };
        // The catalog is read after each statement: the server would compile what it runs in no time.
        let quiet = "SET client_min_messages = error; SET jit = off";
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
        Ok((rehearsal, reading))
    }

    /// What stands, whole.
    pub(super) async fn read(&mut self) -> Result<Reading, Ended> {
        let mut reading = Reading {
            catalog: Catalog {
                migrating: false,
                schemas: String::new(),
                tables: vec![None; self.entities.len()],
            },
            standing: Standing::default(),
            entities: self.entities.clone(),
            of: BTreeMap::new(),
        };
        self.read_into(&mut reading, None).await?;
        Ok(reading)
    }

    /// Read `table` again, and each other a statement held since. `reading` keeps the rest, where a
    /// label its type was given, which holds no table, is still missing.
    pub(super) async fn read_again(
        &mut self,
        reading: &mut Reading,
        table: Name,
    ) -> Result<(), Ended> {
        let mut held = mem::take(&mut self.held);
        held.insert(table);
        self.read_into(reading, Some(held)).await
    }

    /// Read each table of `asked`, or all of them, in place of what `reading` says of it.
    async fn read_into(
        &mut self,
        reading: &mut Reading,
        asked: Option<BTreeSet<Name>>,
    ) -> Result<(), Ended> {
        let among = asked.as_ref().map_or("true".into(), |asked| {
            let names = asked.iter().map(|name| {
                let [schema, name] = [&name.schema, &name.name].map(|word| text_in_sql(word));
                format!("({schema}, {name})")
            });
            let names: Vec<_> = names.collect();
            format!("(c.nspname, c.relname) IN ({})", names.join(", "))
        });
        let standing = self.answer(STANDING.replace("{asked}", &among)).await;
        let mut standing: Standing = standing.map_err(|met| unread(&met))?;
        let tables = standing.tables.len();
        if let Some(asked) = &asked {
            let kept = mem::take(&mut reading.standing.tables).into_iter();
            let kept = kept.filter(|table| !asked.contains(&table.name));
            standing.tables.extend(kept);
            standing
                .tables
                .sort_by(|one, other| one.name.cmp(&other.name));
        }
        reading.standing = standing;
        let entities = self.entities.iter().enumerate().filter(|(_, entity)| {
            let table = reading.table_of(entity);
            asked.as_ref().is_none_or(|asked| asked.contains(&table))
        });
        let (places, entities): (Vec<_>, Vec<_>) = entities.unzip();
        let held = catalog(&mut self.session, &entities).await;
        let held = held.map_err(|met| Ended::unwritten(error_message(&met)))?;
        reading.catalog.schemas = held.schemas;
        for (place, table) in places.into_iter().zip(held.tables) {
            reading.catalog.tables[place] = table;
        }
        reading.of = BTreeMap::new();
        for entity in &self.entities {
            let table = reading.table_of(entity);
            reading.of.entry(table).or_default().push(entity);
        }
        reading.fill();
        let entities = entities.len();
        tracing::debug!(target: ORM, tables, entities, "catalog read");
        Ok(())
    }

    /// Run `piece`, then what undoes it and it again. What Postgres refuses is made a line for the
    /// developer to write: `Err` is a server that no longer answers.
    pub(super) async fn play(&mut self, piece: &mut Piece) -> Result<Played, Ended> {
        let up = piece.plays();
        // One outside a transaction is a statement each way, on an index of the table it is for.
        let whole = piece.place != Place::Outside;
        let ran = match whole {
            true => self.run_held(&up).await,
            false => self.run(&up).await,
        };
        if let Err(met) = ran {
            let words = words(&met)?;
            piece.refused(&words);
            return Ok(Played::Refused(words));
        }
        let Some(down) = piece.undoes() else {
            return Ok(match piece.undone {
                Undone::Never(_) => Played::ForGood,
                Undone::By(_) => Played::Whole,
            });
        };
        if whole {
            self.run("BEGIN").await.map_err(|met| unread(&met))?;
        }
        let ran = match self.run(&down).await {
            Ok(()) => self.run(&up).await,
            refused => refused,
        };
        if whole {
            self.run("ROLLBACK").await.map_err(|met| unread(&met))?;
        }
        let Err(met) = ran else {
            return Ok(Played::Whole);
        };
        piece.undone_refused(&words(&met)?);
        Ok(Played::NotUndone)
    }

    /// The default of `column` of the table `of` as the server prints it once `set` ran, or `None`
    /// where it refuses that. Nothing is left changed.
    pub(super) async fn printed(
        &mut self,
        of: &str,
        column: &str,
        set: &str,
    ) -> Result<Option<String>, Ended> {
        self.run("BEGIN").await.map_err(|met| unread(&met))?;
        let printed = match self.run(set).await {
            Err(met) => words(&met).map(|_| None),
            Ok(()) => {
                let asked = PRINTED
                    .replace("{of}", &text_in_sql(of))
                    .replace("{column}", &text_in_sql(column));
                let row = sqlx::raw_sql(AssertSqlSafe(asked));
                let row = row.fetch_one(&mut self.session).await;
                let row = row.and_then(|row| row.try_get(0));
                row.map_err(|met| unread(&met))
            }
        };
        self.run("ROLLBACK").await.map_err(|met| unread(&met))?;
        printed
    }

    /// Run `up`, and keep which tables it holds.
    async fn run_held(&mut self, up: &str) -> Result<(), sqlx::Error> {
        let held: Vec<Name> = self.answer(format!("{up}\n{HELD}")).await?;
        self.held.extend(held);
        Ok(())
    }

    /// What the last statement of `sql` answers, a JSON text.
    async fn answer<T: DeserializeOwned>(&mut self, sql: String) -> Result<T, sqlx::Error> {
        let rows = sqlx::raw_sql(AssertSqlSafe(sql));
        let rows = rows.fetch_all(&mut self.session).await?;
        let told: &str = rows.last().ok_or(sqlx::Error::RowNotFound)?.try_get(0)?;
        serde_json::from_str(told).map_err(|met| sqlx::Error::Decode(met.into()))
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
