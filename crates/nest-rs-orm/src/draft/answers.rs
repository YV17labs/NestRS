//! [`Answers`] — what the developer answered, each found among what stands, and what is done of it.

use nest_rs_database::__private::{
    Differing, EntityInfo, IndexShape, Leftover, TableShape, leftovers,
};

use super::answer::Answer;
use super::drafting::Drafting;
use super::names::Name;
use super::object::Object;
use super::outcome::Kept;
use super::piece::Piece;
use super::question::{Asking, Question};
use super::rehearsal::Played;
use super::standing::StandingKey;
use super::{columns, foreign_keys, indexes, labels, tables};
use crate::ended::Ended;

#[derive(Default)]
pub(super) struct Answers {
    given: Vec<Answer>,
    /// What each is of, once it is found.
    of: Vec<Option<Object>>,
    /// Those done already.
    done: Vec<bool>,
    /// What each thing renamed was, and is.
    renamed: Vec<(Object, Object)>,
    /// What a rename made, and the word for what it made it of.
    became: Vec<(Object, String)>,
}

impl Answers {
    pub(super) fn new(given: &[Answer]) -> Self {
        Self {
            given: given.to_vec(),
            of: vec![None; given.len()],
            done: vec![false; given.len()],
            ..Self::default()
        }
    }

    pub(super) fn keeps(&self, one: &Object) -> bool {
        self.are(one, |answer| matches!(answer, Answer::Keep(_)))
    }

    pub(super) fn drops(&self, one: &Object) -> bool {
        self.are(one, |answer| matches!(answer, Answer::Drop(_)))
    }

    /// Whether `one` is still to be dropped: another may bear its name once it is.
    pub(super) fn leaves(&self, one: &Object) -> bool {
        let mut left = self.of.iter().zip(&self.given).zip(&self.done);
        left.any(|((of, answer), done)| {
            !done && of.as_ref() == Some(one) && matches!(answer, Answer::Drop(_))
        })
    }

    fn are(&self, one: &Object, what: impl Fn(&Answer) -> bool) -> bool {
        let mut answers = self.of.iter().zip(&self.given);
        answers.any(|(of, answer)| of.as_ref() == Some(one) && what(answer))
    }

    /// That `was` is `is` from now on.
    fn moved(&mut self, was: &Object, is: &Object) {
        let found = self.of.iter_mut().flatten();
        let before = self.renamed.iter_mut().map(|(_, now)| now);
        for one in found.chain(before).filter(|one| *one == was) {
            one.clone_from(is);
        }
        self.renamed.push((was.clone(), is.clone()));
    }
}

impl Drafting {
    /// Do each rename the developer answered, then hold each other answer to what stands.
    pub(super) async fn answer(&mut self) -> Result<(), Ended> {
        // A table takes what is on it along: what else is answered is found once it has its name.
        for nth in self.renames() {
            if let Ok(of @ (Object::Table(_) | Object::Type(_))) = self.found(nth) {
                self.answered(nth, of.clone())?;
                self.rename(nth, of).await?;
            }
        }
        for nth in 0..self.answers.given.len() {
            if !self.answers.done[nth] {
                match (self.found(nth), &self.answers.given[nth]) {
                    (Ok(of), _) => self.answered(nth, of)?,
                    (Err(why), Answer::Rename(..)) => return Err(self.refused(nth, why)),
                    // An index or a key may be called so once its column has its name.
                    (Err(_), _) => {}
                }
            }
        }
        for nth in self.renames() {
            if let (false, Some(of)) = (self.answers.done[nth], self.answers.of[nth].clone()) {
                self.rename(nth, of).await?;
            }
        }
        for nth in 0..self.answers.given.len() {
            if !self.answers.done[nth] && self.answers.of[nth].is_none() {
                let of = self.found(nth).map_err(|why| self.refused(nth, why))?;
                self.answered(nth, of)?;
            }
            if let (false, Some(of)) = (self.answers.done[nth], &self.answers.of[nth]) {
                self.is_free(nth, of)?;
            }
        }
        self.read().await
    }

    /// The questions no answer is given to.
    pub(super) fn asks(&self) -> Vec<Question> {
        let asking = Asking {
            reading: &self.reading,
            differences: &self.differences(),
            types: &self.types(),
        };
        let questions = asking.questions().into_iter();
        let left = questions.filter(|(of, _)| !self.answers.keeps(of) && !self.answers.drops(of));
        left.map(|(_, question)| question).collect()
    }

    /// Drop each thing the developer named that `goes`, what goes with another before it.
    pub(super) async fn drop_answered(
        &mut self,
        goes: impl Fn(&Object) -> bool,
    ) -> Result<(), Ended> {
        loop {
            let left = (0..self.answers.given.len()).filter(|nth| !self.answers.done[*nth]);
            let left = left.filter(|nth| matches!(self.answers.given[*nth], Answer::Drop(_)));
            let left = left.filter_map(|nth| Some((self.answers.of[nth].clone()?, nth)));
            let left = left.filter(|(of, _)| goes(of));
            let next = left.min_by(|(one, _), (other, _)| one.cmp(other));
            let Some((of, nth)) = next else {
                return Ok(());
            };
            self.drop(nth, &of).await?;
        }
    }

    /// What stays and no entity says, but what the draft could not have written.
    pub(super) fn kept(&self) -> Vec<Kept> {
        let mut kept = Vec::new();
        let mut keep = |what, of: Object, note| {
            if !self.answers.drops(&of) {
                let name = of.said(&self.reading);
                kept.push(Kept { what, name, note });
            }
        };
        for table in &self.reading.standing.tables {
            let of = self.reading.entities_of(&table.name);
            let name = || table.name.clone();
            let Some(shape) = self.reading.shape(&table.name).filter(|_| !of.is_empty()) else {
                keep("table", Object::Table(name()), None);
                continue;
            };
            let left = leftovers(of, shape);
            for one in &left {
                match one {
                    Leftover::Column(column) => {
                        let note =
                            (column == "deleted_at").then_some("the rows it marked are read again");
                        keep("column", Object::Column(name(), column.clone()), note);
                    }
                    Leftover::Index(index) => {
                        let Some(held) = table.index(index).filter(|held| held.plain) else {
                            continue;
                        };
                        let goes =
                            |column: &String| left.contains(&Leftover::Column(column.clone()));
                        if !held.primary && !held.columns.iter().any(goes) {
                            let note = held.unique.then_some("it still refuses two equal rows");
                            keep("index", Object::Index(name(), index.clone()), note);
                        }
                    }
                    Leftover::ForeignKey(key) => {
                        let goes =
                            |column: &String| left.contains(&Leftover::Column(column.clone()));
                        let held = table.foreign_key(key);
                        if held.is_some_and(|held| !held.columns.iter().any(goes)) {
                            let note = "it still refuses a row that points at nothing";
                            keep("key", Object::ForeignKey(name(), key.clone()), Some(note));
                        }
                    }
                }
            }
        }
        let types = self.types();
        for held in &self.reading.standing.types {
            let name = || held.name.clone();
            let Some(said) = types.get(&held.name) else {
                if held.stored_in.is_empty() {
                    keep("type", Object::Type(name()), None);
                }
                continue;
            };
            let unread = held.labels.iter();
            for label in unread.filter(|label| !said.labels.contains(&label.as_str())) {
                let note = Some("a row that holds it is not read");
                keep("label", Object::Label(name(), label.clone()), note);
            }
        }
        kept
    }

    fn renames(&self) -> Vec<usize> {
        let given = self.answers.given.iter().enumerate();
        let renames = given.filter(|(_, answer)| matches!(answer, Answer::Rename(..)));
        renames.map(|(nth, _)| nth).collect()
    }

    /// What the answer `nth` is of, or why it is of nothing.
    fn found(&self, nth: usize) -> Result<Object, String> {
        let (Answer::Rename(word, _) | Answer::Keep(word) | Answer::Drop(word)) =
            &self.answers.given[nth];
        Object::named(&self.reading, &self.answers.renamed, word)
    }

    fn answered(&mut self, nth: usize, of: Object) -> Result<(), Ended> {
        if self.answers.of.contains(&Some(of.clone())) {
            let of = of.said(&self.reading);
            return Err(Ended::unwritten(format!("{of} is answered twice")));
        }
        self.answers.of[nth] = Some(of);
        Ok(())
    }

    fn refused(&self, nth: usize, why: impl std::fmt::Display) -> Ended {
        Ended::unwritten(format!("{}: {why}", self.answers.given[nth]))
    }

    async fn rename(&mut self, nth: usize, of: Object) -> Result<(), Ended> {
        let Answer::Rename(old, new) = self.answers.given[nth].clone() else {
            return Ok(());
        };
        let beside = |name: &Name| match new.split_once('.') {
            Some((schema, name)) => Name::new(schema, name),
            None => name.beside(&new),
        };
        let to = match &of {
            Object::Table(name) => Object::Table(beside(name)),
            Object::Type(name) => Object::Type(beside(name)),
            Object::Column(table, _) => Object::Column(table.clone(), new.clone()),
            Object::Label(name, _) => Object::Label(name.clone(), new.clone()),
            Object::Index(..) | Object::ForeignKey(..) => {
                return Err(self.refused(nth, "it is named after its columns"));
            }
        };
        if let Some((_, from)) = self.answers.became.iter().find(|(made, _)| *made == to) {
            return Err(self.refused(nth, format!("{from} becomes it already")));
        }
        let may = self.may_become(&of, &to);
        may.map_err(|why| self.refused(nth, why))?;
        if self.stands(&to) {
            self.free(nth, &to).await?;
        }
        let mut pieces = Vec::new();
        if let Object::Table(name) | Object::Type(name) = &to
            && !self.reading.standing.schemas.contains(&name.schema)
        {
            pieces.push(tables::schema(&self.reading, &name.schema));
        }
        let (piece, followed) = self.renaming(&of, &to);
        pieces.push(piece);
        for piece in pieces {
            if let Played::Refused(words) = self.play(piece, &mut None).await? {
                return Err(self.refused(nth, format!("Postgres refuses it: {words}")));
            }
        }
        self.say(&format!("{old}: renamed to {new}"));
        self.answers.became.push((to.clone(), old));
        for (was, is) in followed.iter().chain([&(of, to)]) {
            self.answers.moved(was, is);
        }
        self.answers.done[nth] = true;
        self.read().await
    }

    fn renaming(&self, of: &Object, to: &Object) -> (Piece, Vec<(Object, Object)>) {
        let reading = &self.reading;
        match (of, to) {
            (Object::Table(old), Object::Table(new)) => tables::rename(reading, old, new),
            (Object::Column(table, old), Object::Column(_, new)) => {
                columns::rename(reading, table, old, new)
            }
            (Object::Type(old), Object::Type(new)) => {
                (labels::rename_type(reading, old, new), Vec::new())
            }
            (Object::Label(name, old), Object::Label(_, new)) => {
                (labels::rename(reading, name, old, new), Vec::new())
            }
            _ => unreachable!("a rename is of one kind of thing"),
        }
    }

    /// Whether the entities say `to` and no more `of`, or why it cannot become it.
    fn may_become(&self, of: &Object, to: &Object) -> Result<(), String> {
        let (old, new) = (of.said(&self.reading), to.said(&self.reading));
        if let (Object::Column(table, held), Object::Column(_, wanted)) = (of, to) {
            let entities = self.reading.entities_of(table);
            let read = |name: &str| {
                let mut columns = entities.iter().flat_map(|entity| entity.columns);
                columns.any(|column| column.name.to_string() == name)
            };
            return match read(wanted) && !read(held) {
                true => Ok(()),
                false => Err(format!(
                    "the entity of {} must have a column {wanted}, and none named {held}",
                    Object::Table(table.clone()).said(&self.reading)
                )),
            };
        }
        if let Some(entity) = self.says(of) {
            return Err(format!("{entity} still says {old}"));
        }
        match (self.says(to), to) {
            (Some(_), _) => Ok(()),
            (None, Object::Table(_)) => Err(format!("no entity is stored in {new}")),
            (None, Object::Type(_)) => Err(format!("no field reads {new}")),
            _ => Err(format!("no variant is {new}")),
        }
    }

    /// The entity that says `of`, or the first of them.
    fn says(&self, of: &Object) -> Option<&'static str> {
        let types = self.types();
        let entity = match of {
            Object::Table(name) => self.reading.entities_of(name).first().copied(),
            Object::Column(table, name) => {
                let mut entities = self.reading.entities_of(table).iter().copied();
                entities.find(|entity| {
                    let mut columns = entity.columns.iter();
                    columns.any(|column| column.name.to_string() == *name)
                })
            }
            Object::Type(name) => types.get(name).map(|said| said.by.0),
            Object::Label(name, label) => {
                let said = types.get(name)?;
                let read = said.labels.contains(&label.as_str());
                read.then_some(said.by.0)
            }
            Object::Index(table, name) => {
                let held = self.reading.standing.table(table)?.index(name)?;
                let of = self.reading.entities_of(table);
                // Another that does its work is built before it leaves.
                let said = needed(of).iter().any(|index| {
                    let same = index.columns.iter().flatten().eq(&held.columns);
                    let whole = index.live.is_none() != held.live;
                    same && whole && index.unique == held.unique && held.plain
                });
                of.first().copied().filter(|_| said)
            }
            Object::ForeignKey(table, name) => {
                let of = self.reading.entities_of(table);
                let key = Leftover::ForeignKey(name.clone());
                let said = !leftovers(of, self.reading.shape(table)?).contains(&key);
                of.first().copied().filter(|_| said)
            }
        };
        entity.map(|entity| entity.name)
    }

    fn stands(&self, one: &Object) -> bool {
        let standing = &self.reading.standing;
        match one {
            Object::Table(name) => standing.taken.contains(name),
            Object::Type(name) => standing.of_type(name).is_some(),
            Object::Label(name, label) => {
                let held = standing.of_type(name);
                held.is_some_and(|held| held.labels.contains(label))
            }
            Object::Column(table, name) => {
                let table = standing.table(table);
                table.is_some_and(|table| table.column(name).is_some())
            }
            Object::Index(table, name) => {
                let table = standing.table(table);
                table.is_some_and(|table| table.index(name).is_some())
            }
            Object::ForeignKey(table, name) => {
                let table = standing.table(table);
                table.is_some_and(|table| table.foreign_key(name).is_some())
            }
        }
    }

    /// Drop `held`, whose name the rename `nth` takes, where the developer said it leaves.
    async fn free(&mut self, nth: usize, held: &Object) -> Result<(), Ended> {
        let Some(dropped) = self.leaving(held) else {
            let held = held.said(&self.reading);
            let why = format!(
                "{held} is there already. If a draft of today added it, remove that file and its \
                 line in the list first; if it is to leave, with what it holds, add --drop {held}"
            );
            return Err(self.refused(nth, why));
        };
        self.drop(dropped, held).await
    }

    /// Hold the answer `nth`, on `of`, to what the entities say.
    fn is_free(&self, nth: usize, of: &Object) -> Result<(), Ended> {
        if let (Object::Index(table, name), Answer::Drop(_)) = (of, &self.answers.given[nth]) {
            let standing = self.reading.standing.table(table);
            let index = standing.and_then(|table| table.index(name));
            if index.is_some_and(|index| index.primary) {
                let entities = self.reading.entities_of(table);
                let of = match entities {
                    [] => Object::Table(table.clone()).said(&self.reading),
                    entities => tables::keyed(entities).name.to_owned(),
                };
                return Err(self.refused(nth, format!("it is the key of {of}")));
            }
        }
        let Some(entity) = self.says(of) else {
            return Ok(());
        };
        if let Answer::Keep(_) = self.answers.given[nth]
            && self.is_loosened(of)
        {
            return Ok(());
        }
        Err(self.refused(nth, format!("{entity} still says it")))
    }

    /// Whether `of` is a column never null, whose field may be.
    fn is_loosened(&self, of: &Object) -> bool {
        self.differences().iter().any(|met| {
            let column = met.column.map(|place| columns::name(met.entity, place));
            let column =
                column.map(|column| Object::Column(self.reading.table_of(met.entity), column));
            matches!(met.what, Differing::Nullable(false)) && column.as_ref() == Some(of)
        })
    }

    /// What keeps `of`: each thing whose leaving frees it, and what is said where none leaves.
    fn held(&self, of: &Object) -> Option<(Vec<Object>, String)> {
        let standing = &self.reading.standing;
        let said = |of: &Object| of.said(&self.reading);
        if let Object::Type(name) = of {
            let stored = standing.of_type(name)?.stored_in.first()?;
            let column = Object::Column(stored.table.clone(), stored.column.clone());
            let first = said(&column);
            let why = format!("{first} is stored in it. Drop that first: --drop {first}");
            return Some((vec![column, Object::Table(stored.table.clone())], why));
        }
        let (Object::Table(to) | Object::Column(to, _) | Object::Index(to, _)) = of else {
            return None;
        };
        standing.tables.iter().find_map(|from| {
            let own = from.name == *to;
            let holds = |key: &&StandingKey| match of {
                _ if key.to != *to => false,
                Object::Column(_, name) => {
                    key.targets.contains(name) && !(own && key.columns.contains(name))
                }
                Object::Index(_, name) => key.index == *name,
                _ => !own,
            };
            let key = from.foreign_keys.iter().find(holds)?;
            let columns = key.columns.iter();
            let mut first = vec![Object::ForeignKey(from.name.clone(), key.name.clone())];
            first.extend(columns.map(|column| Object::Column(from.name.clone(), column.clone())));
            let (key, column) = (said(&first[0]), first.get(1).map(said).unwrap_or_default());
            first.push(Object::Table(from.name.clone()));
            let why = format!("{column} points at it. Drop that first: --drop {key}");
            Some((first, why))
        })
    }

    /// The answer that `of` is to leave, where it still stands.
    fn leaving(&self, of: &Object) -> Option<usize> {
        let mut given = self.answers.given.iter().enumerate();
        given.position(|(nth, answer)| {
            let named = || {
                self.answers.of[nth]
                    .clone()
                    .or_else(|| self.found(nth).ok())
            };
            matches!(answer, Answer::Drop(_))
                && !self.answers.done[nth]
                && named().as_ref() == Some(of)
        })
    }

    /// Drop `of`, once what holds it left where the developer said it does.
    async fn drop(&mut self, nth: usize, of: &Object) -> Result<(), Ended> {
        self.answers.done[nth] = true;
        while let Some((first, why)) = self.held(of) {
            let mut first = first.iter();
            let next = first.find_map(|one| Some((self.leaving(one)?, one)));
            let Some((first, one)) = next else {
                return Err(self.refused(nth, why));
            };
            Box::pin(self.drop(first, one)).await?;
        }
        let (reading, standing) = (&self.reading, &self.reading.standing);
        let drawn = match of {
            Object::Table(name) => standing
                .table(name)
                .map(|_| (tables::drop(reading, name), "dropped, with its rows")),
            Object::Column(table, name) => {
                let held = standing.table(table).and_then(|table| table.column(name));
                held.map(|_| {
                    let piece = columns::drop(reading, table, name);
                    (piece, "dropped, with its values")
                })
            }
            Object::Index(table, name) => {
                let held = standing.table(table).and_then(|table| table.index(name));
                held.map(|held| (indexes::drop(reading, table, held), "dropped"))
            }
            Object::ForeignKey(table, name) => {
                let held = standing.table(table);
                let held = held.and_then(|table| table.foreign_key(name));
                held.map(|held| (foreign_keys::drop(reading, table, held), "dropped"))
            }
            Object::Label(name, label) => {
                let held = standing.of_type(name);
                let held = held.filter(|held| held.labels.contains(label));
                held.map(|_| (labels::drop(reading, name, label), "dropped"))
            }
            Object::Type(name) => {
                let held = standing.of_type(name);
                held.map(|held| (labels::drop_type(reading, held), "dropped"))
            }
        };
        // It left with its column or its table, or an index took its place.
        let Some((piece, words)) = drawn else {
            return Ok(());
        };
        let said = of.said(reading);
        let mut words = Some(words.to_owned());
        self.play(piece, &mut words).await?;
        self.say(&format!("{said}: {}", words.unwrap_or_default()));
        self.read().await
    }
}

/// The indexes `entities`, all of a table, say, but one that another of them does the work of.
fn needed(entities: &[&'static EntityInfo]) -> Vec<IndexShape> {
    let Some(first) = entities.first() else {
        return Vec::new();
    };
    let said = entities.iter().map(|entity| TableShape::from(*entity));
    let mut said: Vec<_> = said.flat_map(|shape| shape.indexes).collect();
    for (nth, index) in said.iter_mut().enumerate() {
        index.name = Some(format!("{nth:06}"));
    }
    let whole = TableShape {
        indexes: said.clone(),
        ..TableShape::from(*first)
    };
    let left = leftovers(entities, &whole);
    said.retain(|index| {
        let name = index.name.clone().unwrap_or_default();
        !left.contains(&Leftover::Index(name))
    });
    said
}
