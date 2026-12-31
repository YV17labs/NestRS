//! [`Answers`] — what the developer answered, each found among what stands, and what is done of it.

use nest_rs_database::__private::{Difference, Differing, Leftover, leftovers, needed};

use super::answer::Answer;
use super::drafting::Drafting;
use super::names::Name;
use super::notes::naming;
use super::object::Object;
use super::outcome::Kept;
use super::piece::Piece;
use super::question::{Asking, Question};
use super::rehearsal::Played;
use super::{columns, foreign_keys, indexes, labels, tables};
use crate::ended::Ended;

pub(super) struct Answers {
    given: Vec<Given>,
    /// What each thing renamed was, and is.
    renamed: Vec<(Object, Object)>,
}

struct Given {
    answer: Answer,
    /// Whether the app keeps it for good, and no one answered it here.
    is_standing: bool,
    /// What it is of, once it is found.
    of: Option<Object>,
    done: bool,
}

impl Given {
    fn is_to_leave(&self) -> bool {
        !self.done && matches!(self.answer, Answer::Drop(_))
    }
}

impl Answers {
    /// Those `given` to one draft, and what the app is `keeping` whatever is drafted.
    pub(super) fn new(given: &[Answer], keeping: &[String]) -> Self {
        let given = given.iter().map(|answer| (answer.clone(), false));
        let standing = keeping
            .iter()
            .map(|word| (Answer::Keep(word.clone()), true));
        let given = given.chain(standing).map(|(answer, is_standing)| Given {
            answer,
            is_standing,
            of: None,
            done: false,
        });
        Self {
            given: given.collect(),
            renamed: Vec::new(),
        }
    }

    pub(super) fn keeps(&self, one: &Object) -> bool {
        self.are(one, |given| matches!(given.answer, Answer::Keep(_)))
    }

    pub(super) fn drops(&self, one: &Object) -> bool {
        self.are(one, |given| matches!(given.answer, Answer::Drop(_)))
    }

    /// Whether the app keeps it for good.
    fn stands(&self, one: &Object) -> bool {
        self.are(one, |given| given.is_standing)
    }

    pub(super) fn is_new(&self, one: &Object) -> bool {
        self.are(one, |given| matches!(given.answer, Answer::New(_)))
    }

    /// Whether `one` is still to be dropped: another may bear its name once it is.
    pub(super) fn leaves(&self, one: &Object) -> bool {
        self.are(one, Given::is_to_leave)
    }

    fn are(&self, one: &Object, what: impl Fn(&Given) -> bool) -> bool {
        let mut given = self.given.iter();
        given.any(|given| given.of.as_ref() == Some(one) && what(given))
    }

    /// That `was` is `is` from now on.
    fn moved(&mut self, was: &Object, is: &Object) {
        let found = self.given.iter_mut().filter_map(|given| given.of.as_mut());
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
        if self.answers.given.is_empty() {
            return Ok(());
        }
        // A table takes what is on it along: what else is answered is found once it has its name.
        for nth in self.renames() {
            if let Ok(of @ (Object::Table(_) | Object::Type(_))) = self.found(nth) {
                self.answered(nth, of.clone())?;
                self.rename(nth, of).await?;
            }
        }
        for nth in self.left() {
            match (self.found(nth), &self.answers.given[nth].answer) {
                (Ok(of), _) => self.answered(nth, of)?,
                (Err(why), Answer::Rename(..)) => return Err(self.refused(nth, why)),
                // An index or a key may be called so once its column has its name.
                (Err(_), _) => {}
            }
        }
        for nth in self.renames() {
            if let Some(of) = self.answers.given[nth].of.clone() {
                self.rename(nth, of).await?;
            }
        }
        for nth in self.left() {
            if self.answers.given[nth].of.is_none() {
                let of = self.found(nth).map_err(|why| self.refused(nth, why))?;
                self.answered(nth, of)?;
            }
            if let Some(of) = &self.answers.given[nth].of {
                self.is_free(nth, of)?;
                // It leaves as it is made again, computed, under the name it has.
                self.answers.given[nth].done = self.is_recomputed(of)
                    && matches!(self.answers.given[nth].answer, Answer::Drop(_));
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
            answers: &self.answers,
        };
        let questions = asking.questions().into_iter();
        let answered = |of: &Object| {
            let answers = &self.answers;
            answers.keeps(of) || answers.drops(of) || answers.is_new(of)
        };
        let left = questions.filter(|(of, _)| !answered(of));
        left.map(|(_, question)| question).collect()
    }

    /// Drop each thing the developer named that `goes`, what goes with another before it.
    pub(super) async fn drop_answered(
        &mut self,
        goes: impl Fn(&Object) -> bool,
    ) -> Result<(), Ended> {
        loop {
            let given = self.answers.given.iter().enumerate();
            let left = given.filter(|(_, given)| given.is_to_leave());
            let left = left.filter_map(|(nth, given)| Some((given.of.as_ref()?, nth)));
            let Some((of, nth)) = left.filter(|(of, _)| goes(of)).min() else {
                return Ok(());
            };
            self.drop(nth, &of.clone()).await?;
        }
    }

    /// Give each type the developer said so of the order of its enum, but one a label is to leave: it
    /// takes both at once.
    pub(super) async fn reorder_answered(&mut self) -> Result<(), Ended> {
        for nth in self.left() {
            let given = &self.answers.given[nth];
            let (Answer::Reorder(_), Some(Object::Type(name))) = (&given.answer, &given.of) else {
                continue;
            };
            let mut others = self
                .answers
                .given
                .iter()
                .filter(|given| given.is_to_leave());
            let loses =
                others.any(|given| matches!(&given.of, Some(Object::Label(of, _)) if of == name));
            if !loses {
                self.remake(&name.clone()).await?;
            }
        }
        Ok(())
    }

    /// Make the type `name` again without each label that is to leave, and in the order of its enum
    /// where that was answered.
    async fn remake(&mut self, name: &Name) -> Result<(), Ended> {
        let (mut gone, mut ordered, mut renamed) = (Vec::new(), None, Vec::new());
        for nth in self.left() {
            let given = &self.answers.given[nth];
            match (&given.answer, &given.of) {
                (Answer::Drop(_), Some(of @ Object::Label(on, _))) if on == name => {
                    gone.push((nth, of.clone()));
                }
                (Answer::Rename(_, new), Some(Object::Label(on, old))) if on == name => {
                    renamed.push((new.clone(), old.clone()));
                }
                (Answer::Reorder(_), Some(of @ Object::Type(on))) if on == name => {
                    ordered = Some((nth, of.clone()));
                }
                _ => {}
            }
        }
        // One a variant still says is refused in its turn, unless another takes its name.
        gone.retain(|(_, of)| {
            let taken = renamed.iter().any(|(new, _)| new == of.name());
            taken || self.says(of).is_none()
        });
        let said = self.types().remove(name);
        let first = ordered.as_ref().and(said).map(|said| {
            let first = said.labels.iter().map(|label| {
                let old = renamed.iter().find(|(new, _)| new == label);
                old.map_or(*label, |(_, old)| old)
            });
            first.collect::<Vec<_>>()
        });
        let labels: Vec<_> = gone.iter().map(|(_, of)| of.name()).collect();
        let reading = &self.reading;
        let piece = labels::remake(reading, name, &labels, first.as_deref());
        let dropped = gone.iter().map(|(_, of)| {
            let words = format!("dropped{}", naming(reading, of.name(), true));
            (of.said(reading), words)
        });
        let ordered_of = ordered.iter();
        let ordered_of =
            ordered_of.map(|(_, of)| (of.said(reading), "reordered as its enum".to_owned()));
        let lines: Vec<_> = dropped.chain(ordered_of).collect();
        for (nth, _) in gone.iter().chain(&ordered) {
            self.answers.given[*nth].done = true;
        }
        self.touch(&Object::Type(name.clone()));
        let played = self.play(piece).await?;
        for (of, mut words) in lines {
            played.told(&mut words);
            self.say(&format!("{of}: {words}"));
        }
        self.read().await
    }

    /// What stays and no entity says, but what the draft could not have written and what the app keeps
    /// for good.
    pub(super) fn kept(&self) -> Vec<Kept> {
        let mut kept = Vec::new();
        let mut keep = |of: Object, note| {
            if !self.answers.drops(&of) && !self.answers.stands(&of) {
                let name = of.said(&self.reading);
                kept.push(Kept { of, name, note });
            }
        };
        for table in &self.reading.standing.tables {
            let of = self.reading.entities_of(&table.name);
            let name = || table.name.clone();
            let Some(shape) = self.reading.shape(&table.name).filter(|_| !of.is_empty()) else {
                keep(Object::Table(name()), None);
                continue;
            };
            let left = leftovers(of, shape);
            let goes = |column: &String| left.contains(&Leftover::Column(column.clone()));
            for one in &left {
                match one {
                    Leftover::Column(column) => {
                        let note = match column.as_str() {
                            "deleted_at" => Some("the rows it marked are read again".to_owned()),
                            _ => self.moved_to(&table.name, column),
                        };
                        keep(Object::Column(name(), column.clone()), note);
                    }
                    Leftover::Index(index) => {
                        let Some(held) = self
                            .reading
                            .standing
                            .index(&table.name, index)
                            .filter(|held| held.plain)
                        else {
                            continue;
                        };
                        if !held.primary && !held.columns.iter().any(goes) {
                            let note = held.unique.then_some("it still refuses two equal rows");
                            let note = note.map(str::to_owned);
                            keep(Object::Index(name(), index.clone()), note);
                        }
                    }
                    Leftover::ForeignKey(key) => {
                        let held = self.reading.standing.foreign_key(&table.name, key);
                        if held.is_some_and(|held| !held.columns.iter().any(goes)) {
                            let mut note =
                                "it still refuses a row that points at nothing".to_owned();
                            if self.is_unheld(&table.name, key) {
                                note.push_str(
                                    ", and a key written there is held to no one's rules: \
                                     declare it with a `BelongsTo`",
                                );
                            }
                            keep(Object::ForeignKey(name(), key.clone()), Some(note));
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
                    keep(Object::Type(name()), None);
                }
                continue;
            };
            let unread = held.labels.iter();
            for label in unread.filter(|label| !said.labels.contains(&label.as_str())) {
                let note = Some("a row that holds it is not read".into());
                keep(Object::Label(name(), label.clone()), note);
            }
        }
        kept
    }

    /// Whether the boot finds the foreign key `name` of `table` said by no relation.
    fn is_unheld(&self, table: &Name, name: &str) -> bool {
        self.differences().iter().any(|met| {
            matches!(&met.what, Differing::UnknownForeignKey(key) if key.name.as_deref() == Some(name))
                && self.reading.table_of(met.entity) == *table
        })
    }

    /// What is said of `column`, which stays on `table`, where this draft made one of its name on
    /// another.
    fn moved_to(&self, table: &Name, column: &str) -> Option<String> {
        let made = self.made.iter().filter(|made| {
            let entities = self.reading.entities_of(made).iter();
            let mut read = entities.flat_map(|entity| entity.columns);
            read.any(|read| read.name.to_string() == column)
        });
        let added = self.unfilled.iter();
        let added = added.filter(|(of, name)| name == column && of != table);
        let new = made.chain(added.map(|(of, _)| of)).next()?;
        let new = Object::Column(new.clone(), column.to_owned()).said(&self.reading);
        Some(format!("{new} is new and empty: copy the values first"))
    }

    /// The answers not done yet.
    fn left(&self) -> Vec<usize> {
        let given = self.answers.given.iter().enumerate();
        let left = given.filter(|(_, given)| !given.done);
        left.map(|(nth, _)| nth).collect()
    }

    fn renames(&self) -> Vec<usize> {
        let mut left = self.left();
        left.retain(|nth| matches!(self.answers.given[*nth].answer, Answer::Rename(..)));
        left
    }

    /// What the answer `nth` is of, or why it is of nothing.
    fn found(&self, nth: usize) -> Result<Object, String> {
        let (Answer::Rename(word, _)
        | Answer::New(word)
        | Answer::Keep(word)
        | Answer::Drop(word)
        | Answer::Reorder(word)) = &self.answers.given[nth].answer;
        if let Answer::New(_) = &self.answers.given[nth].answer {
            let missing = self.differences().into_iter();
            let missing = missing.filter(|met| matches!(met.what, Differing::NoTable(_)));
            let mut tables = missing.map(|met| self.reading.table_of(met.entity));
            let found = tables
                .find(|table| [self.reading.names().said(table), table.to_string()].contains(word));
            let none = || format!("no entity without a table is stored in {word}");
            return found.map(Object::Table).ok_or_else(none);
        }
        Object::named(&self.reading, &self.answers.renamed, word)
    }

    fn answered(&mut self, nth: usize, of: Object) -> Result<(), Ended> {
        if self.answers.are(&of, |_| true) {
            let of = of.said(&self.reading);
            return Err(self.refused(nth, format!("{of} is answered twice")));
        }
        self.answers.given[nth].of = Some(of);
        Ok(())
    }

    fn refused(&self, nth: usize, why: impl std::fmt::Display) -> Ended {
        let given = &self.answers.given[nth];
        Ended::unwritten(match &given.answer {
            Answer::Keep(word) if given.is_standing => format!("keeping `{word}`: {why}"),
            answer => format!("{answer}: {why}"),
        })
    }

    async fn rename(&mut self, nth: usize, of: Object) -> Result<(), Ended> {
        let Answer::Rename(old, new) = self.answers.given[nth].answer.clone() else {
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
        for given in &self.answers.given {
            if let Answer::Rename(from, _) = &given.answer
                && (given.done && given.of.as_ref() == Some(&to))
            {
                return Err(self.refused(nth, format!("{from} becomes it already")));
            }
        }
        let may = self.may_become(&of, &to);
        may.map_err(|why| self.refused(nth, why))?;
        if to.stands(&self.reading) {
            self.free(nth, &to).await?;
        }
        let mut pieces = Vec::new();
        if let Object::Table(name) | Object::Type(name) = &to
            && !self.reading.standing.schemas.contains(&name.schema)
        {
            pieces.push(tables::schema(&self.reading, &name.schema));
        }
        let functions = naming(&self.reading, of.name(), true);
        let (piece, followed) = self.renaming(&of, &to);
        pieces.push(piece);
        for piece in pieces {
            if let Played::Refused(words) = self.play(piece).await? {
                return Err(self.refused(nth, format!("Postgres refuses it: {words}")));
            }
        }
        self.say(&format!("{old}: renamed to {new}{functions}"));
        self.touch(&to);
        for (was, is) in followed.iter().chain([&(of, to)]) {
            self.answers.moved(was, is);
        }
        self.answers.given[nth].done = true;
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
                let held = self.reading.standing.index(table, name)?;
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

    /// Drop `held`, whose name the rename `nth` takes, where the developer said it leaves.
    async fn free(&mut self, nth: usize, held: &Object) -> Result<(), Ended> {
        let Some(dropped) = self.leaving(held) else {
            let held = held.said(&self.reading);
            let why = format!(
                "{held} is there already. If a draft of today added it, take that draft back \
                 first: nestrs g migration <name> --remove; if it is to leave, with what it holds, \
                 add --drop {held}"
            );
            return Err(self.refused(nth, why));
        };
        self.drop(dropped, held).await
    }

    /// Hold the answer `nth`, on `of`, to what the entities say.
    fn is_free(&self, nth: usize, of: &Object) -> Result<(), Ended> {
        if let (Object::Index(table, name), Answer::Drop(_)) = (of, &self.answers.given[nth].answer)
        {
            let index = self.reading.standing.index(table, name);
            if index.is_some_and(|index| index.primary) {
                let entities = self.reading.entities_of(table);
                let of = match entities {
                    [] => Object::Table(table.clone()).said(&self.reading),
                    entities => tables::keyed(entities).name.to_owned(),
                };
                return Err(self.refused(nth, format!("it is the key of {of}")));
            }
        }
        let answer = &self.answers.given[nth].answer;
        if let Answer::New(_) = answer {
            return Ok(());
        }
        if let Answer::Reorder(_) = answer {
            return match self.is_misordered(of) {
                true => Ok(()),
                false => Err(self.refused(nth, "no enum orders it otherwise")),
            };
        }
        let Some(entity) = self.says(of) else {
            return Ok(());
        };
        let may = match answer {
            Answer::Keep(_) => {
                let filled = self.is_recomputed(of) && self.is_triggered(of);
                filled || self.is_loosened(of)
            }
            _ => self.is_recomputed(of),
        };
        if may {
            return Ok(());
        }
        Err(self.refused(nth, format!("{entity} still says it")))
    }

    /// Whether `of` is a type whose enum has its labels in another order.
    fn is_misordered(&self, of: &Object) -> bool {
        let Object::Type(name) = of else {
            return false;
        };
        let types = self.types();
        let (held, said) = (self.reading.standing.of_type(name), types.get(name));
        held.zip(said)
            .is_some_and(|(held, said)| labels::misordered(&said.labels, &held.labels).is_some())
    }

    /// Whether `of` is a column never null, whose field may be.
    fn is_loosened(&self, of: &Object) -> bool {
        self.differs(of, |met| matches!(met.what, Differing::Nullable(false)))
    }

    /// Whether `of` is a plain column whose field the database computes.
    fn is_recomputed(&self, of: &Object) -> bool {
        self.differs(of, |met| {
            let place = met.column.unwrap_or_default();
            met.what == Differing::Unfilled && columns::is_computed(met.entity, place)
        })
    }

    fn is_triggered(&self, of: &Object) -> bool {
        matches!(of, Object::Column(table, _) if self.reading.trigger(table).is_some())
    }

    /// Whether `of` is a column that differs as `how` says.
    fn differs(&self, of: &Object, how: impl Fn(&Difference) -> bool) -> bool {
        self.differences().iter().any(|met| {
            let column = met.column.map(|place| columns::name(met.entity, place));
            let column =
                column.map(|column| Object::Column(self.reading.table_of(met.entity), column));
            how(met) && column.as_ref() == Some(of)
        })
    }

    /// The answer that `of` is to leave, where it still stands.
    fn leaving(&self, of: &Object) -> Option<usize> {
        let mut given = self.answers.given.iter().enumerate();
        given.position(|(nth, given)| {
            let found = || given.of.clone().or_else(|| self.found(nth).ok());
            given.is_to_leave() && found().as_ref() == Some(of)
        })
    }

    /// Drop `of`, once what holds it left where the developer said it does.
    async fn drop(&mut self, nth: usize, of: &Object) -> Result<(), Ended> {
        if let Object::Label(name, _) = of {
            return self.remake(name).await;
        }
        self.answers.given[nth].done = true;
        while let Some((first, why)) = of.held(&self.reading) {
            let mut first = first.iter();
            let next = first.find_map(|one| Some((self.leaving(one)?, one)));
            let Some((first, one)) = next else {
                return Err(self.refused(nth, why));
            };
            Box::pin(self.drop(first, one)).await?;
        }
        let (reading, standing) = (&self.reading, &self.reading.standing);
        let drawn = match of {
            Object::Table(name) => standing.table(name).map(|_| tables::drop(reading, name)),
            Object::Column(table, name) => standing
                .column(table, name)
                .map(|_| columns::drop(reading, table, name)),
            Object::Index(table, name) => standing
                .index(table, name)
                .map(|held| indexes::drop(reading, table, held)),
            Object::ForeignKey(table, name) => standing
                .foreign_key(table, name)
                .map(|held| foreign_keys::drop(reading, table, held)),
            // Each label of a type at once.
            Object::Label(..) => None,
            Object::Type(name) => standing
                .of_type(name)
                .map(|held| labels::drop_type(reading, held)),
        };
        // It left with its column or its table, or an index took its place.
        let Some(piece) = drawn else {
            return Ok(());
        };
        let words = match of {
            Object::Table(_) => "dropped, with its rows",
            Object::Column(..) => "dropped, with its values",
            _ => "dropped",
        };
        let functions = match of {
            Object::Table(_) | Object::Column(..) => naming(reading, of.name(), false),
            Object::Type(_) => naming(reading, of.name(), true),
            _ => String::new(),
        };
        let said = of.said(reading);
        let mut words = format!("{words}{functions}");
        self.touch(of);
        self.play(piece).await?.told(&mut words);
        self.say(&format!("{said}: {words}"));
        self.read().await
    }
}
