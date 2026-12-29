//! [`Drafting`] — from what differs to the files that settle it.

use std::collections::{BTreeMap, BTreeSet};

use nest_rs_core::__private::LineSafe;
use nest_rs_database::__private::{
    Difference, Differing, EntityInfo, IndexShape, SqlType, differences,
};
use tokio::time::timeout;

use super::columns;
use super::file::files;
use super::foreign_keys::close;
use super::indexes;
use super::labels::{self, Said};
use super::names::Name;
use super::outcome::Outcome;
use super::piece::Piece;
use super::rehearsal::{Played, Reading, Rehearsal};
use super::tables;
use crate::ended::Ended;
use crate::migrations::Waits;
use crate::scratch_database::ScratchDatabase;

/// The files that make what `entities` say and `database` does not hold, `database` being the
/// scratch one they are played on, and `name` the first one's. It writes and prints nothing.
///
/// ```
/// # use nest_rs_database::__private::linked_entities;
/// # use nest_rs_orm::__private::{Ended, ScratchDatabase, drafted};
/// # async fn drawn(on: &ScratchDatabase) -> Result<(), Ended> {
/// let outcome = drafted(on, &linked_entities(), "add_slug").await?;
/// # Ok(()) }
/// ```
pub async fn drafted(
    database: &ScratchDatabase,
    entities: &[&'static EntityInfo],
    name: &str,
) -> Result<Outcome, Ended> {
    let wait = Waits::default().lock;
    let whole = async {
        let mut drafting = Drafting::on(database, entities).await?;
        drafting.settle().await?;
        Ok(Outcome::Drafted {
            files: files(&drafting.pieces, name),
            said: drafting.said,
        })
    };
    let drawn = timeout(wait, whole).await;
    drawn.unwrap_or_else(|_| {
        Err(Ended::unwritten(format!(
            "the scratch database was still not done after {wait:?}"
        )))
    })
}

/// A difference, by its entity's own place in the binary and its sentence: two entities may bear
/// one name.
type Key = (usize, String);

struct Drafting {
    rehearsal: Rehearsal,
    reading: Reading,
    entities: Vec<&'static EntityInfo>,
    pieces: Vec<Piece>,
    said: Vec<String>,
    /// Each difference met: whether what settles it ran, or it was left.
    settled: BTreeMap<Key, bool>,
    /// The tables this draft made, which are empty.
    made: BTreeSet<Name>,
}

/// What settles one difference: its pieces, in the order they are applied in.
struct Step {
    settles: Difference,
    pieces: Vec<Piece>,
    /// What its line says was done.
    words: String,
}

impl Drafting {
    async fn on(
        database: &ScratchDatabase,
        entities: &[&'static EntityInfo],
    ) -> Result<Self, Ended> {
        let mut rehearsal = Rehearsal::on(database, entities).await?;
        Ok(Self {
            reading: rehearsal.read().await?,
            rehearsal,
            entities: entities.to_vec(),
            pieces: Vec::new(),
            said: Vec::new(),
            settled: BTreeMap::new(),
            made: BTreeSet::new(),
        })
    }

    /// Settle each difference, one after the other: what stands is read again after each.
    async fn settle(&mut self) -> Result<(), Ended> {
        while let Some(step) = self.next()? {
            self.take(step).await?;
        }
        Ok(())
    }

    async fn take(&mut self, step: Step) -> Result<(), Ended> {
        let mut words = step.words;
        let mut ran = true;
        for mut piece in step.pieces {
            let played = self.rehearsal.play(&mut piece).await?;
            self.pieces.push(piece);
            match played {
                Played::Whole => {}
                Played::NotUndone => words.push_str("; to write: what undoes it"),
                Played::Refused => {
                    "to write: Postgres refuses it as drafted".clone_into(&mut words);
                    ran = false;
                    break;
                }
            }
        }
        self.reading = self.rehearsal.read().await?;
        self.say(&format!("{}; {words}", step.settles));
        self.settled.insert(key(&step.settles), ran);
        if ran && matches!(step.settles.what, Differing::NoTable(_)) {
            self.complete(self.table_of(step.settles.entity)).await?;
        }
        Ok(())
    }

    /// Add to the last piece, which made `table`, each index its entities say.
    async fn complete(&mut self, table: Name) -> Result<(), Ended> {
        self.made.insert(table.clone());
        loop {
            let mut wanted: Vec<_> = self
                .differences()
                .into_iter()
                .filter(|met| self.table_of(met.entity) == table)
                .filter_map(|met| match &met.what {
                    Differing::NoIndex(index) | Differing::LiveIndex(index) => {
                        Some((index.clone(), met))
                    }
                    _ => None,
                })
                .collect();
            wanted.sort_by_key(|(index, _)| order(index));
            let Some((index, met)) = wanted.first() else {
                return Ok(());
            };
            if self.settled.insert(key(met), true).is_some() {
                return Err(self.in_turn(met));
            }
            let (made, named) = indexes::creation(&self.reading, &table, index, false);
            let gone = format!("DROP INDEX {};", self.reading.names().relation(&named));
            let mut piece = Piece::shared(named.name, vec![made], vec![gone]);
            let played = self.rehearsal.play(&mut piece).await?;
            if played == Played::Refused {
                self.pieces.push(piece);
                return Ok(());
            }
            if let Some(last) = self.pieces.last_mut() {
                if let Some(rehearsed) = &mut last.rehearsed {
                    rehearsed.extend(piece.up.iter().cloned());
                }
                last.up.append(&mut piece.up);
            }
            self.reading = self.rehearsal.read().await?;
        }
    }

    fn say(&mut self, line: &str) {
        self.said.push(LineSafe(line).to_string());
    }

    fn table_of(&self, entity: &EntityInfo) -> Name {
        self.reading.standing.table_of(&entity.table.to_string())
    }

    /// Each entity whose rows stand in `table`.
    fn entities_of(&self, table: &Name) -> Vec<&'static EntityInfo> {
        let mut of = self.entities.clone();
        of.retain(|entity| self.table_of(entity) == *table);
        of
    }

    /// What the boot finds, of what stands now.
    fn differences(&self) -> Vec<Difference> {
        let held = &self.reading.catalog;
        differences(&self.entities, &held.schemas, &held.tables)
    }

    /// The next difference to settle, and how; `None` once each is.
    fn next(&self) -> Result<Option<Step>, Ended> {
        let mut left = Vec::new();
        for met in self
            .differences()
            .into_iter()
            .filter(|met| !self.is_read(met))
        {
            match self.settled.get(&key(&met)) {
                None => left.push(met),
                Some(false) => {}
                Some(true) => return Err(self.in_turn(&met)),
            }
        }
        left.sort_by_key(|met| self.stage(met));
        let Some(met) = left.into_iter().next() else {
            return Ok(None);
        };
        let types = self.types();
        let step = match &met.what {
            Differing::NoTable(_) => {
                let table = self.next_table();
                let entities = self.entities_of(&table);
                let mut pieces = self.made_for(&table, &entities, &types);
                pieces.push(tables::create(&self.reading, &table, &entities));
                Step {
                    settles: self.missing(entities[0]).unwrap_or(met),
                    pieces,
                    words: "created".into(),
                }
            }
            Differing::NoForeignKey(key) if self.made.contains(&self.table_of(met.entity)) => {
                let column = &key.columns[0].0;
                let mut relations = met.entity.relations.iter();
                let by = relations.find(|by| columns::name(met.entity, by.key) == *column);
                let Some(by) = by else {
                    return Err(refused(&met));
                };
                let table = self.table_of(met.entity);
                Step {
                    pieces: vec![close(&self.reading, &table, met.entity, by)],
                    settles: met,
                    words: "added".into(),
                }
            }
            _ => return Err(refused(&met)),
        };
        Ok(Some(step))
    }

    /// Whether `met` is a column its entity does without, and another of the table reads so.
    fn is_read(&self, met: &Difference) -> bool {
        let column = met.column.map(|place| columns::name(met.entity, place));
        let (name, never_null) = match (&met.what, column) {
            (Differing::UnknownRequired(name), _) => (name.clone(), false),
            (Differing::Nullable(false), Some(column)) => (column, true),
            _ => return false,
        };
        let of = self.entities_of(&self.table_of(met.entity));
        let mut others = of.iter().filter(|one| !std::ptr::eq(**one, met.entity));
        others.any(|one| {
            let mut columns = one.columns.iter();
            columns.any(|one| one.name.to_string() == name && !(never_null && one.nullable))
        })
    }

    /// When `met` is settled among the others.
    fn stage(&self, met: &Difference) -> u8 {
        match &met.what {
            Differing::NoTable(_) => 1,
            _ => 2,
        }
    }

    fn missing(&self, entity: &'static EntityInfo) -> Option<Difference> {
        let mut met = self.differences().into_iter();
        met.find(|met| {
            std::ptr::eq(met.entity, entity) && matches!(met.what, Differing::NoTable(_))
        })
    }

    /// The missing table that points to the fewest missing ones, and the one the most point to among
    /// those: a key that points to none yet is added once it stands.
    fn next_table(&self) -> Name {
        let held = self.entities.iter().zip(&self.reading.catalog.tables);
        let missing = held.filter(|(_, held)| held.is_none());
        let missing: BTreeSet<_> = missing.map(|(entity, _)| self.table_of(entity)).collect();
        let waits = |from: &Name, to: &Name| {
            let of = self.entities_of(from);
            let mut relations = of.iter().flat_map(|entity| entity.relations);
            from != to && relations.any(|by| self.table_of((by.target)()) == *to)
        };
        let next = missing.iter().min_by_key(|table| {
            let waiting = missing.iter().filter(|other| waits(table, other)).count();
            let waited = missing.iter().filter(|other| waits(other, table)).count();
            (waiting, std::cmp::Reverse(waited))
        });
        next.cloned()
            .unwrap_or_else(|| self.table_of(self.entities[0]))
    }

    fn types(&self) -> BTreeMap<Name, Said> {
        labels::said(&self.reading, &self.entities)
    }

    /// The schema of `table` and each type its `entities` read, where none is yet.
    fn made_for(
        &self,
        table: &Name,
        entities: &[&'static EntityInfo],
        types: &BTreeMap<Name, Said>,
    ) -> Vec<Piece> {
        let standing = &self.reading.standing;
        let read = |name: &Name| {
            let mut columns = entities.iter().flat_map(|entity| entity.columns);
            columns.any(|column| match column.sql {
                SqlType::Enum(of, _) | SqlType::Array(&SqlType::Enum(of, _)) => {
                    standing.type_of(of) == *name
                }
                _ => false,
            })
        };
        let types = types.iter().filter(|(name, _)| read(name));
        let types: Vec<_> = types
            .filter(|(name, _)| standing.of_type(name).is_none())
            .collect();
        let schemas: BTreeSet<_> = [table]
            .into_iter()
            .chain(types.iter().map(|(name, _)| *name))
            .map(|name| &name.schema)
            .filter(|schema| !standing.schemas.contains(*schema))
            .collect();
        let schemas = schemas.into_iter();
        let mut made: Vec<_> = schemas
            .map(|schema| tables::schema(&self.reading, schema))
            .collect();
        let types = types.into_iter();
        made.extend(types.map(|(name, said)| labels::create(&self.reading, name, &said.labels)));
        made
    }

    /// Two entities of a table that say two things of it, one after the other, for ever.
    fn in_turn(&self, met: &Difference) -> Ended {
        let table = met.entity.table.to_string();
        Ended::unwritten(format!("two entities of {table:?} say two things: {met}"))
    }
}

fn key(met: &Difference) -> Key {
    (std::ptr::from_ref(met.entity).addr(), met.to_string())
}

/// Which index is made first: one that another may do the work of comes after it.
fn order(index: &IndexShape) -> (bool, std::cmp::Reverse<usize>) {
    (!index.unique, std::cmp::Reverse(index.columns.len()))
}

fn refused(met: &Difference) -> Ended {
    Ended::unwritten(met)
}
