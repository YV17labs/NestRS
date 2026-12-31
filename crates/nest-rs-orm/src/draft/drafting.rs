//! [`Drafting`] — from what differs to the files that settle it.

use std::any::TypeId;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use nest_rs_core::__private::LineSafe;
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    Changeset, ColumnInfo, Difference, Differing, EntityInfo, IndexShape, Leftover, SqlType,
    TableShape, differences, leftovers,
};
use tokio::time::timeout;

use super::answer::Answer;
use super::answers::Answers;
use super::columns;
use super::file::files;
use super::foreign_keys::{self, may_point};
use super::indexes;
use super::joined::{self, Joined, joined};
use super::labels::{self, Said};
use super::names::Name;
use super::object::Object;
use super::outcome::Outcome;
use super::piece::Piece;
use super::rehearsal::{Played, Reading, Rehearsal};
use super::standing::StandingIndex;
use super::tables;
use crate::ended::Ended;
use crate::migrations::Waits;
use crate::scratch_database::ScratchDatabase;

/// The files that make what `entities` say and `database` does not hold, `database` being the
/// scratch one they are played on, and `name` the first one's; or the questions `answers` leaves, and
/// what the app is `keeping` for good. It writes and prints nothing.
///
/// ```
/// # use nest_rs_database::__private::linked_entities;
/// # use nest_rs_orm::__private::{Ended, ScratchDatabase, drafted};
/// # async fn drawn(on: &ScratchDatabase) -> Result<(), Ended> {
/// let outcome = drafted(on, &linked_entities(), "add_slug", &[], &[]).await?;
/// # Ok(()) }
/// ```
pub async fn drafted(
    database: &ScratchDatabase,
    entities: &[&'static EntityInfo],
    name: &str,
    answers: &[Answer],
    keeping: &[String],
) -> Result<Outcome, Ended> {
    let wait = Waits::default().lock;
    let whole = async {
        let mut drafting = Drafting::on(database, entities, Answers::new(answers, keeping)).await?;
        drafting.answer().await?;
        fit(&drafting.reading)?;
        alike(&drafting.staged())?;
        let questions = drafting.asks();
        if !questions.is_empty() {
            return Ok(Outcome::Asked {
                name: name.to_owned(),
                answers: answers.to_vec(),
                questions,
            });
        }
        // A column keeps the type of what its key points at for as long as the key stands.
        let is_key = |of: &Object| matches!(of, Object::ForeignKey(..));
        drafting.drop_answered(is_key).await?;
        drafting.settle().await?;
        drafting.reorder_answered().await?;
        drafting.settle_defaults().await?;
        drafting.drop_answered(|_| true).await?;
        Ok(Outcome::Drafted {
            files: files(&drafting.pieces, name),
            kept: drafting.kept(),
            unchecked: drafting.unchecked(),
            elsewhere: drafting.elsewhere(),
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

/// A difference, by its entity and its sentence: two entities may bear one name.
type Key = (TypeId, String);

pub(super) struct Drafting {
    pub(super) rehearsal: Rehearsal,
    pub(super) reading: Reading,
    pub(super) answers: Answers,
    pieces: Vec<Piece>,
    said: Vec<String>,
    /// Each difference met: whether what settles it ran, or it was left.
    settled: BTreeMap<Key, bool>,
    /// The tables this draft made, which are empty.
    pub(super) made: BTreeSet<Name>,
    /// The tables it changed.
    pub(super) touched: BTreeSet<Name>,
    /// The columns this draft added, null on each row that stood until the developer fills them.
    pub(super) unfilled: BTreeSet<(Name, String)>,
}

/// What settles one difference: its pieces, in the order they are applied in, none where it is left.
struct Step {
    settles: Difference,
    /// The others its pieces settle.
    also: Vec<Difference>,
    pieces: Vec<Piece>,
    /// What its line says was done, where it has one.
    words: Option<String>,
}

impl Drafting {
    async fn on(
        database: &ScratchDatabase,
        entities: &[&'static EntityInfo],
        answers: Answers,
    ) -> Result<Self, Ended> {
        let (rehearsal, reading) = Rehearsal::on(database, entities).await?;
        Ok(Self {
            rehearsal,
            reading,
            answers,
            pieces: Vec::new(),
            said: Vec::new(),
            settled: BTreeMap::new(),
            made: BTreeSet::new(),
            touched: BTreeSet::new(),
            unfilled: BTreeSet::new(),
        })
    }

    /// Settle each difference, one after the other. What a statement holds is read again after it, and
    /// the whole once none is left, for one outside a transaction does not say what it held.
    async fn settle(&mut self) -> Result<(), Ended> {
        let mut last = Instant::now();
        loop {
            while let Some(step) = self.next()? {
                self.take(step).await?;
                self.told(&mut last);
            }
            self.read().await?;
            if self.next()?.is_none() {
                return Ok(());
            }
        }
    }

    /// Read what stands, but the indexes that are to leave: what does their work is built before.
    pub(super) async fn read(&mut self) -> Result<(), Ended> {
        self.reading = self.rehearsal.read().await?;
        self.leave();
        Ok(())
    }

    /// Read `table` again, which a statement was for, and each one it held besides.
    pub(super) async fn read_again(&mut self, table: Name) -> Result<(), Ended> {
        self.rehearsal.read_again(&mut self.reading, table).await?;
        self.leave();
        Ok(())
    }

    /// Take the indexes that are to leave off what the boot sees.
    fn leave(&mut self) {
        let answers = &self.answers;
        for table in &self.reading.standing.tables {
            let of = || table.name.clone();
            let leaves = |index: &StandingIndex| {
                let mut columns = index.columns.iter();
                answers.leaves(&Object::Index(of(), index.name.clone()))
                    || columns.any(|column| answers.leaves(&Object::Column(of(), column.clone())))
            };
            let left = table.indexes.iter().filter(|index| leaves(index));
            let left: Vec<_> = left.map(|index| Some(index.name.clone())).collect();
            if left.is_empty() {
                continue;
            }
            let whole = table.name.to_string();
            let shapes = self.reading.catalog.tables.iter_mut().flatten();
            for shape in shapes.filter(|shape| shape.name == whole) {
                shape.indexes.retain(|index| !left.contains(&index.name));
            }
        }
    }

    async fn take(&mut self, step: Step) -> Result<(), Ended> {
        let Step {
            settles,
            also,
            pieces,
            words,
        } = step;
        let says = words.is_some();
        let mut words = words.unwrap_or_default();
        let mut ran = !pieces.is_empty();
        for piece in pieces {
            let played = self.play(piece).await?;
            played.told(&mut words);
            ran = !matches!(played, Played::Refused(_));
            if !ran {
                break;
            }
        }
        let table = self.reading.table_of(settles.entity);
        self.read_again(table.clone()).await?;
        for met in also.iter().chain([&settles]) {
            self.touched.insert(self.reading.table_of(met.entity));
        }
        match &settles.what {
            Differing::NoTable(_) if ran => {
                self.made.insert(table);
            }
            Differing::NoIndex(index) | Differing::LiveIndex(index) if ran => {
                self.replace(&table, index, &mut words).await?;
            }
            _ => {}
        }
        if ran && let Some(place) = settles.column {
            let added = match settles.what {
                Differing::NoColumn => true,
                Differing::Unfilled => settles.entity.columns[place].generated,
                _ => false,
            };
            // Null where the field says never: the rows that stand hold none.
            if added {
                let column = columns::name(settles.entity, place);
                self.unfilled
                    .insert((self.reading.table_of(settles.entity), column));
            }
        }
        let key = key(&settles);
        if says {
            self.say(&format!("{settles}; {words}"));
        }
        let settled = also.iter().map(self::key).chain([key]);
        self.settled.extend(settled.map(|key| (key, ran)));
        Ok(())
    }

    /// That this draft changes `of`: its table, or each one that stores the type.
    pub(super) fn touch(&mut self, of: &Object) {
        match of {
            Object::Table(table)
            | Object::Column(table, _)
            | Object::Index(table, _)
            | Object::ForeignKey(table, _) => {
                self.touched.insert(table.clone());
            }
            Object::Type(name) | Object::Label(name, _) => {
                let held = self.reading.standing.of_type(name).into_iter();
                let stored = held.flat_map(|held| &held.stored_in);
                self.touched
                    .extend(stored.map(|stored| stored.table.clone()));
            }
        }
    }

    /// Whether it changes nothing.
    pub(super) fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// Play `piece`, and keep it.
    pub(super) async fn play(&mut self, mut piece: Piece) -> Result<Played, Ended> {
        let played = self.rehearsal.play(&mut piece).await?;
        self.pieces.push(piece);
        Ok(played)
    }

    /// Drop each index of `table` that `index`, which was just built, does the work of: one on the
    /// same columns that no entity says any more and no answer keeps.
    async fn replace(
        &mut self,
        table: &Name,
        index: &IndexShape,
        words: &mut String,
    ) -> Result<(), Ended> {
        while let Some(old) = self.replaced(table, index) {
            let piece = indexes::drop(&self.reading, table, old);
            words.push_str(&format!(", in place of {}", old.name));
            let played = self.play(piece).await?;
            played.told(words);
            self.read_again(table.clone()).await?;
            if let Played::Refused(_) = played {
                break;
            }
        }
        Ok(())
    }

    fn replaced(&self, table: &Name, index: &IndexShape) -> Option<&StandingIndex> {
        let standing = self.reading.standing.table(table)?;
        let left = leftovers(self.reading.entities_of(table), self.reading.shape(table)?);
        let mut columns: Vec<_> = index.columns.iter().flatten().collect();
        columns.sort_unstable();
        standing.indexes.iter().find(|held| {
            let mut same: Vec<_> = held.columns.iter().collect();
            same.sort_unstable();
            same == columns
                && held.plain
                && left.contains(&Leftover::Index(held.name.clone()))
                && !self
                    .answers
                    .keeps(&Object::Index(table.clone(), held.name.clone()))
        })
    }

    pub(super) fn say(&mut self, line: &str) {
        self.said.push(LineSafe(line).to_string());
    }

    /// What the boot finds, of what stands now.
    pub(super) fn differences(&self) -> Vec<Difference> {
        let held = &self.reading.catalog;
        differences(&self.reading.entities, &held.schemas, &held.tables)
    }

    /// Each of them, and when it is settled.
    fn staged(&self) -> Vec<(Stage, Difference)> {
        let turns = self.turns();
        let met = self.differences().into_iter();
        met.map(|met| (self.stage(&met, &turns), met)).collect()
    }

    /// Say how far it is, where the last line is old.
    fn told(&self, last: &mut Instant) {
        const EVERY: Duration = Duration::from_secs(2);
        if last.elapsed() < EVERY {
            return;
        }
        let staged = self.staged().into_iter();
        let left = staged
            .filter(|(stage, met)| *stage != Stage::Kept && !self.settled.contains_key(&key(met)));
        let settled = self.settled.len();
        tracing::info!(target: ORM, settled, left = left.count(), "drafting");
        *last = Instant::now();
    }

    /// The next difference to settle, and how; `None` once each is.
    fn next(&self) -> Result<Option<Step>, Ended> {
        let types = self.types();
        if let Some(step) = self.next_label(&types) {
            return Ok(Some(step));
        }
        let staged = self.staged();
        alike(&staged)?;
        let mut left = Vec::new();
        for (stage, met) in staged {
            match (stage, self.settled.get(&key(&met))) {
                (Stage::Kept, _) | (_, Some(false)) => {}
                (stage, None) => left.push((stage, met)),
                (_, Some(true)) => return Err(self.in_turn(&met)),
            }
        }
        // The first of those it finds equal.
        let next = left
            .into_iter()
            .min_by(|(one, _), (other, _)| one.cmp(other));
        next.map(|(_, met)| self.step(met, &types)).transpose()
    }

    /// Each label the first type that stands lacks: no statement uses one before it is committed.
    fn next_label(&self, types: &BTreeMap<Name, Said>) -> Option<Step> {
        types.iter().find_map(|(name, said)| {
            let held = &self.reading.standing.of_type(name)?.labels;
            let (entity, place) = said.by;
            let lacking = said.labels.iter().filter_map(|label| {
                let met = Difference {
                    entity,
                    column: Some(place),
                    what: Differing::NoLabel((*label).to_owned()),
                };
                let is_held = held.iter().any(|held| held == label);
                (!is_held && !self.settled.contains_key(&key(&met))).then_some((*label, met))
            });
            let (labels, mut lacking): (Vec<_>, Vec<_>) = lacking.unzip();
            let others = labels.iter().skip(1);
            let others = others.map(|label| format!(", and {label:?} with it"));
            let words = ["added".to_owned()].into_iter().chain(others).collect();
            let also = lacking.split_off(1.min(lacking.len()));
            Some(Step {
                settles: lacking.pop()?,
                also,
                pieces: vec![labels::add(&self.reading, name, &labels, &said.labels)],
                words: Some(words),
            })
        })
    }

    /// What settles `met`.
    fn step(&self, met: Difference, types: &BTreeMap<Name, Said>) -> Result<Step, Ended> {
        let (reading, entity) = (&self.reading, met.entity);
        let table = self.reading.table_of(entity);
        let place = met.column.unwrap_or_default();
        let one = |piece: Piece, words: &str| (vec![piece], words.to_owned());
        let (pieces, words) = match &met.what {
            Differing::NoTable(_) => {
                let entities = reading.entities_of(&table);
                let read = entities.iter().flat_map(|entity| entity.columns);
                let mut pieces = self.made_for(Some(&table), read.map(|column| column.sql), types);
                pieces.push(tables::create(reading, &table, entities));
                (pieces, "created".into())
            }
            Differing::NoColumn => {
                let mut pieces = self.made_for(None, [entity.columns[place].sql], types);
                let (piece, words) = columns::add(reading, &table, entity, place);
                pieces.push(piece);
                (pieces, words)
            }
            Differing::Rounds(_) if is_unsized(&met) => (Vec::new(), "nothing drafted".into()),
            Differing::Rounds(_) | Differing::Size(_) if self.is_of_a_domain(&table, &met) => {
                let words = "nothing drafted: the size is that of its domain";
                (Vec::new(), words.into())
            }
            Differing::Type(_) | Differing::Rounds(_) | Differing::Size(_) => {
                return Ok(self.retyped(met, types));
            }
            Differing::Nullable(true) => {
                let column = columns::name(entity, place);
                let unfilled = self.is_unfilled(&table, &column);
                let mut required = columns::require(reading, &table, &column, unfilled);
                if unfilled {
                    // Required first: a row written while the others are filled would keep a null.
                    let fill = columns::fill(reading, &table, entity, place);
                    required.insert(required.len() - 1, fill);
                    let pieces = required;
                    return Ok(Step {
                        settles: met,
                        also: Vec::new(),
                        pieces,
                        words: None,
                    });
                }
                (required, "made never null".into())
            }
            Differing::Nullable(false) => {
                let column = columns::name(entity, place);
                let words = format!(
                    "may be null from now on. A release whose field is no Option refuses to \
                     start on it: --keep {}.{column} leaves it so",
                    reading.names().said(&table)
                );
                one(columns::loosen(reading, &table, &column, true), &words)
            }
            Differing::UnknownRequired(name) => one(
                columns::loosen(reading, &table, name, false),
                "may be null from now on",
            ),
            Differing::Unfilled => match columns::unfilled(entity, place) {
                None => one(
                    columns::count(reading, &table, entity, place),
                    "made an identity",
                ),
                Some(what) => one(
                    columns::give(reading, &table, entity, place),
                    &format!("to write: {what}"),
                ),
            },
            Differing::NoForeignKey(_) => {
                let by = entity.relations.iter().find(|by| by.key == place);
                let pieces = match by {
                    Some(by) if self.made.contains(&table) => {
                        vec![foreign_keys::close(reading, &table, entity, by)]
                    }
                    Some(by) => foreign_keys::add(reading, &table, entity, by).into(),
                    None => return Err(refused(&met)),
                };
                (pieces, "added".into())
            }
            Differing::OnDelete(held, _) => {
                let column = columns::name(entity, place);
                let said = TableShape::from(entity).foreign_keys;
                let mut said = said.iter().filter(|key| key.columns[0].0 == column);
                let changed =
                    said.find_map(|said| foreign_keys::change(reading, &table, said, held));
                let changed = changed.ok_or_else(|| refused(&met))?;
                (changed.into(), "changed".into())
            }
            Differing::NoIndex(index) if self.is_key_of(entity, index) => {
                let (piece, words) = tables::key(reading, &table, entity);
                one(piece, &words)
            }
            Differing::NoIndex(index) => one(indexes::build(reading, &table, index), "built"),
            Differing::LiveIndex(index) => {
                one(indexes::build(reading, &table, index), "built whole")
            }
            Differing::Defaulted => {
                match columns::drop_default(reading, &table, &columns::name(entity, place)) {
                    Some(piece) => one(piece, "its default is dropped"),
                    None => {
                        let words = "nothing drafted: the default is that of its domain";
                        (Vec::new(), words.into())
                    }
                }
            }
            Differing::View => (Vec::new(), "nothing drafted".into()),
            Differing::Generated => (
                Vec::new(),
                "nothing drafted: write `#[column(generated)]` on the field, or take its \
                 expression off in a migration of your own"
                    .into(),
            ),
            Differing::Stored(_) => (
                Vec::new(),
                "nothing drafted: say on the field whether its table keeps it, \
                 `#[column(generated)]` or `#[column(generated = virtual)]`, or make the column anew \
                 in a migration of your own"
                    .into(),
            ),
            Differing::Unreadable
            | Differing::Unwritable(_)
            | Differing::NoLabel(_)
            | Differing::UnknownLabel(_)
            | Differing::UnknownDeletedAt(..)
            | Differing::UnknownForeignKey(_)
            | Differing::UnknownTenant(_)
            | Differing::UnlikeOnDelete(..)
            | Differing::NotAKey(..)
            | Differing::NoRelationBack(_)
            | Differing::SeveralRows(..)
            | Differing::SeveralLinks(..)
            | Differing::Endless(..) => return Err(refused(&met)),
        };
        Ok(Step {
            settles: met,
            also: Vec::new(),
            pieces,
            words: Some(words),
        })
    }

    /// What gives the column of `met` its field's type, and each one a foreign key joins to it; or its
    /// size, which no key asks of the others.
    fn retyped(&self, met: Difference, types: &BTreeMap<Name, Said>) -> Step {
        let reading = &self.reading;
        let of = |met: &Difference| {
            let place = met.column.unwrap_or_default();
            (
                reading.table_of(met.entity),
                columns::name(met.entity, place),
            )
        };
        let joined = match met.what {
            Differing::Type(_) => joined(reading, of(&met)),
            _ => Joined::default(),
        };
        let mut also = self.differences();
        also.retain(|other| {
            let typed = matches!(other.what, Differing::Type(_));
            typed && key(other) != key(&met) && joined.columns.contains(&of(other))
        });
        let mut seen = BTreeSet::new();
        let changes = [&met].into_iter().chain(&also);
        // Two entities may read one column.
        let changes = changes.filter(|met| seen.insert(of(met)));
        let changes = changes.filter_map(|met| Some((met.entity, met.column?)));
        let changes: Vec<_> = changes.collect();
        let sql = changes
            .iter()
            .map(|(entity, place)| entity.columns[*place].sql);
        let mut pieces = self.made_for(None, sql, types);
        let (changed, words) = joined::change(reading, &joined.keys, &changes);
        pieces.extend(changed);
        Step {
            settles: met,
            also,
            pieces,
            words: Some(words),
        }
    }

    /// Whether `met` is what its entity does without, and another of the table asks for.
    fn is_read(&self, met: &Difference) -> bool {
        let column = met.column.map(|place| columns::name(met.entity, place));
        let (name, asks): (_, fn(&ColumnInfo) -> bool) = match (&met.what, column) {
            (Differing::UnknownRequired(name), _) => (name.clone(), |_| true),
            (Differing::Nullable(false), Some(column)) => (column, |other| !other.nullable),
            (Differing::Defaulted, Some(column)) => (column, |other| !other.given),
            _ => return false,
        };
        let of = self.reading.entities_of(&self.reading.table_of(met.entity));
        let mut others = of.iter().filter(|one| one.id != met.entity.id);
        others.any(|one| {
            let mut columns = one.columns.iter();
            columns.any(|other| other.name.to_string() == name && asks(other))
        })
    }

    /// Whether `met`, a column nothing fills but a trigger may, stays so: one computed is asked, for
    /// its values.
    pub(super) fn is_left_to_a_trigger(&self, met: &Difference) -> bool {
        let table = self.reading.table_of(met.entity);
        let (Differing::Unfilled, Some(place)) = (&met.what, met.column) else {
            return false;
        };
        let column = Object::Column(table.clone(), columns::name(met.entity, place));
        self.reading.trigger(&table).is_some()
            && (!columns::is_computed(met.entity, place) || self.answers.keeps(&column))
    }

    /// When `met` is settled among the others.
    fn stage(&self, met: &Difference, turns: &BTreeMap<Name, (usize, usize)>) -> Stage {
        let entity = met.entity;
        let column = |name| Object::Column(self.reading.table_of(entity), name);
        match &met.what {
            Differing::UnlikeOnDelete(..)
            | Differing::UnknownTenant(_)
            | Differing::UnknownDeletedAt(_, true)
            | Differing::NotAKey(..)
            | Differing::NoRelationBack(_)
            | Differing::SeveralRows(..)
            | Differing::SeveralLinks(..)
            | Differing::Endless(..) => Stage::Never,
            // A scratch database is its role's own, and a label is added type by type.
            Differing::Unreadable
            | Differing::Unwritable(_)
            | Differing::NoLabel(_)
            | Differing::UnknownLabel(_)
            | Differing::UnknownForeignKey(_)
            | Differing::UnknownDeletedAt(_, false) => Stage::Kept,
            Differing::Size(_) if is_unsized(met) => Stage::Kept,
            _ if self.is_read(met) => Stage::Kept,
            Differing::Nullable(false) => {
                let place = met.column.unwrap_or_default();
                match self.answers.keeps(&column(columns::name(entity, place))) {
                    true => Stage::Kept,
                    false => Stage::Null,
                }
            }
            Differing::UnknownRequired(name) if self.answers.drops(&column(name.clone())) => {
                Stage::Kept
            }
            Differing::UnknownRequired(_) => Stage::Null,
            Differing::NoTable(_) => {
                let table = self.reading.table_of(entity);
                let (points_to, pointed_by) = turns.get(&table).copied().unwrap_or_default();
                Stage::Table(points_to, Reverse(pointed_by), table)
            }
            Differing::NoColumn if entity.columns[met.column.unwrap_or_default()].generated => {
                Stage::Computed
            }
            Differing::NoColumn => Stage::Column,
            Differing::Type(_) | Differing::Rounds(_) | Differing::Size(_) | Differing::View => {
                Stage::Type
            }
            Differing::Nullable(true) => {
                let column = columns::name(entity, met.column.unwrap_or_default());
                match self.is_unfilled(&self.reading.table_of(entity), &column) {
                    true => Stage::Fill,
                    false => Stage::Null,
                }
            }
            Differing::Unfilled if self.is_left_to_a_trigger(met) => Stage::Kept,
            Differing::Defaulted => Stage::Default,
            Differing::Unfilled | Differing::Generated | Differing::Stored(_) => Stage::Filled,
            Differing::OnDelete(..) => Stage::ForeignKey,
            Differing::NoForeignKey(_) => {
                let mut by = entity.relations.iter();
                let by = by.find(|by| Some(by.key) == met.column);
                match by.is_some_and(|by| may_point(&self.reading, by)) {
                    true => Stage::ForeignKey,
                    false => Stage::Waiting,
                }
            }
            Differing::NoIndex(index) if self.is_key_of(entity, index) => Stage::Key,
            Differing::NoIndex(index) | Differing::LiveIndex(index) => Stage::Index(index.turn()),
        }
    }

    /// Whether `index` is the key of `entity`, and that of its table with it.
    fn is_key_of(&self, entity: &'static EntityInfo, index: &IndexShape) -> bool {
        let key: Vec<_> = columns::named(entity, entity.key);
        let of = self.reading.entities_of(&self.reading.table_of(entity));
        index.is_key(&key) && tables::keyed(of).id == entity.id
    }

    /// Whether the column of `met` is of a domain, whose checks and default would leave with it.
    fn is_of_a_domain(&self, table: &Name, met: &Difference) -> bool {
        let column = columns::name(met.entity, met.column.unwrap_or_default());
        let held = self.reading.standing.column(table, &column);
        held.is_some_and(|held| held.domain)
    }

    fn is_unfilled(&self, table: &Name, column: &str) -> bool {
        let mut unfilled = self.unfilled.iter();
        unfilled.any(|(of, name)| of == table && name == column)
    }

    /// Of each missing table, how many others it points to and how many point to it: first is made
    /// the one that points to the fewest, then the one the most point to. A key that points to none
    /// yet is added once it stands.
    fn turns(&self) -> BTreeMap<Name, (usize, usize)> {
        let reading = &self.reading;
        let held = reading.entities.iter().zip(&reading.catalog.tables);
        let missing = held.filter(|(_, held)| held.is_none());
        let missing: Vec<_> = missing.map(|(of, _)| (*of, reading.table_of(of))).collect();
        let mut turns: BTreeMap<_, _> = missing
            .iter()
            .map(|(_, table)| (table.clone(), (0, 0)))
            .collect();
        let points = missing.iter().flat_map(|(of, from)| {
            let to = of
                .relations
                .iter()
                .map(|by| reading.table_of((by.target)()));
            to.map(move |to| (from, to))
        });
        let points: BTreeSet<_> = points.filter(|(from, to)| *from != to).collect();
        for (from, to) in points {
            if let Some((_, pointed_by)) = turns.get_mut(&to) {
                *pointed_by += 1;
                turns.entry(from.clone()).or_default().0 += 1;
            }
        }
        turns
    }

    pub(super) fn types(&self) -> BTreeMap<Name, Said> {
        labels::said(&self.reading, &self.reading.entities)
    }

    /// The schema of `table` and each type of labels among those `read`, where none is yet.
    fn made_for(
        &self,
        table: Option<&Name>,
        read: impl IntoIterator<Item = SqlType>,
        types: &BTreeMap<Name, Said>,
    ) -> Vec<Piece> {
        let standing = &self.reading.standing;
        let read = read.into_iter().filter_map(SqlType::labelled);
        let read = read.map(|(of, _)| standing.type_of(of));
        let read: BTreeSet<_> = read.filter(|of| standing.of_type(of).is_none()).collect();
        let named = table.into_iter().chain(&read);
        let schemas: BTreeSet<_> = named.map(|name| &name.schema).collect();
        let schemas = schemas
            .difference(&standing.schemas.iter().collect::<BTreeSet<_>>())
            .copied()
            .map(|schema| tables::schema(&self.reading, schema))
            .collect::<Vec<_>>();
        let types = read
            .iter()
            .filter_map(|name| Some((name, types.get(name)?)));
        let types = types.map(|(name, said)| labels::create(&self.reading, name, &said.labels));
        schemas.into_iter().chain(types).collect()
    }

    /// Two entities of a table that say two things of it, one after the other, for ever.
    fn in_turn(&self, met: &Difference) -> Ended {
        let table = met.entity.table.to_string();
        Ended::unwritten(format!("two entities of {table:?} say two things: {met}"))
    }
}

/// When a difference is settled: what it needs comes before it.
#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Stage {
    /// No migration does: an entity is to be corrected.
    Never,
    /// It stays as it is.
    Kept,
    Table(usize, Reverse<usize>, Name),
    Column,
    /// Once what it is computed from stands.
    Computed,
    /// A default that leaves, which the next type of its column may not take.
    Default,
    Type,
    Null,
    Filled,
    ForeignKey,
    /// The rows that stand are given their value, which is then held to them.
    Fill,
    Key,
    Index((bool, Reverse<usize>)),
    /// A foreign key whose target no whole unique index finds yet.
    Waiting,
}

const CORRECT: &str = "no migration changes what an entity says: correct the entity";

/// Refuse what the boot refuses of the entities themselves, whatever the database holds.
fn alike(met: &[(Stage, Difference)]) -> Result<(), Ended> {
    let unlike = met.iter().filter(|(stage, _)| *stage == Stage::Never);
    let unlike: Vec<_> = unlike.map(|(_, met)| met.to_string()).collect();
    if unlike.is_empty() {
        return Ok(());
    }
    Err(Ended::unwritten(CORRECT).with("error", unlike.join("; ")))
}

/// Refuse a default its column does not hold, whichever entity of the table says its size: no insert
/// would pass it.
fn fit(reading: &Reading) -> Result<(), Ended> {
    for entity in &reading.entities {
        let mut row = Changeset::default();
        (entity.constants)(&mut row);
        let of = reading.entities_of(&reading.table_of(entity));
        let fits = of.iter().try_for_each(|one| row.fits(one));
        fits.map_err(|met| {
            let error = format!("the default of {}: {met}", entity.name);
            Ended::unwritten(CORRECT).with("error", error)
        })?;
    }
    Ok(())
}

fn key(met: &Difference) -> Key {
    (met.entity.id, met.to_string())
}

/// Whether the field of `met` says no size: a word taken off, or one never written, which the
/// developer tells apart.
fn is_unsized(met: &Difference) -> bool {
    let said = met.column.and_then(|place| met.entity.columns[place].size);
    said.is_none()
}

fn refused(met: &Difference) -> Ended {
    Ended::unwritten(met)
}
