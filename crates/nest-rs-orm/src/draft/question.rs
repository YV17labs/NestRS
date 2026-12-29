//! [`Question`] — what the entities do not say and the draft does not guess.

use std::collections::BTreeMap;
use std::fmt;

use nest_rs_core::__private::LineSafe;
use nest_rs_database::__private::{
    ColumnShape, Difference, Differing, EntityInfo, Leftover, leftovers,
};

use super::answer::Answer;
use super::columns;
use super::labels::Said;
use super::names::Name;
use super::object::Object;
use super::rehearsal::Reading;

/// What was found, and each way of settling it.
#[derive(Clone, Debug)]
pub struct Question {
    pub(super) said: String,
    pub(super) ways: Vec<Way>,
}

/// The answers that settle a question together, and what they make of it.
#[derive(Clone, Debug)]
pub(super) struct Way {
    pub(super) answers: Vec<Answer>,
    pub(super) does: String,
}

impl Question {
    /// The answers each way of settling it takes together.
    pub fn ways(&self) -> impl Iterator<Item = &[Answer]> {
        self.ways.iter().map(|way| &way.answers[..])
    }
}

impl Way {
    pub(super) fn new(answers: impl Into<Vec<Answer>>, does: impl Into<String>) -> Self {
        Self {
            answers: answers.into(),
            does: does.into(),
        }
    }

    /// What a rename of it makes, after what it is in: two questions may take one name.
    fn takes(&self) -> Option<String> {
        self.answers.iter().find_map(|answer| match answer {
            Answer::Rename(old, new) => {
                let of = old.rsplit_once('.').map_or("", |(of, _)| of);
                Some(format!("{of}.{new}"))
            }
            _ => None,
        })
    }
}

/// An answer to each of `questions`: the first rename no other took, else to keep it.
pub(super) fn suggested(questions: &[Question]) -> Vec<Answer> {
    let mut taken = Vec::new();
    let mut suggested = Vec::new();
    for question in questions {
        let kept = |way: &&Way| matches!(way.answers[..], [Answer::Keep(_)]);
        let free = |way: &&Way| way.takes().is_some_and(|takes| !taken.contains(&takes));
        let mut ways = question.ways.iter();
        let way = ways.clone().find(free).or_else(|| ways.find(kept));
        if let Some(way) = way {
            suggested.extend(way.answers.iter().cloned());
            taken.extend(way.takes());
        }
    }
    suggested
}

impl fmt::Display for Question {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}. One of:", LineSafe(&self.said))?;
        let ways = self.ways.iter().map(|way| (typed(&way.answers), &way.does));
        let ways: Vec<_> = ways.collect();
        let wide = ways.iter().map(|(typed, _)| typed.chars().count()).max();
        let wide = wide.unwrap_or_default();
        for (typed, does) in ways {
            write!(f, "\n    {typed:<wide$}   {}", LineSafe(does))?;
        }
        Ok(())
    }
}

/// `answers` as a command takes them.
pub(super) fn typed(answers: &[Answer]) -> String {
    let flags: Vec<_> = answers.iter().map(ToString::to_string).collect();
    LineSafe(&flags.join(" ")).to_string()
}

/// What stands, and what the entities say of it: where a question is looked for.
pub(super) struct Asking<'a> {
    pub(super) reading: &'a Reading,
    pub(super) entities: &'a [&'static EntityInfo],
    pub(super) differences: &'a [Difference],
    pub(super) types: &'a BTreeMap<Name, Said>,
}

/// A question, and what it is of: an answer on that settles it.
type Asked = (Object, Question);

impl Asking<'_> {
    /// Each one, whether it was answered or not.
    pub(super) fn questions(&self) -> Vec<Asked> {
        let of = [self.tables(), self.types(), self.columns(), self.labels()];
        of.into_iter().flatten().collect()
    }

    fn table_of(&self, entity: &EntityInfo) -> Name {
        self.reading.standing.table_of(&entity.table.to_string())
    }

    /// Each entity whose rows stand in `table`.
    fn entities_of(&self, table: &Name) -> Vec<&'static EntityInfo> {
        let mut of = self.entities.to_vec();
        of.retain(|entity| self.table_of(entity) == *table);
        of
    }

    /// A table no entity says beside a missing one that has each of its columns.
    fn tables(&self) -> Vec<Asked> {
        let missing = self.differences.iter();
        let missing = missing.filter(|met| matches!(met.what, Differing::NoTable(_)));
        let mut missing: Vec<_> = missing
            .map(|met| (self.table_of(met.entity), met.entity.name))
            .collect();
        missing.dedup_by(|one, before| one.0 == before.0);
        let standing = self.reading.standing.tables.iter();
        let unsaid = standing.filter(|table| self.entities_of(&table.name).is_empty());
        let asked = unsaid.filter_map(|table| {
            let has = |(name, _): &&(Name, &'static str)| {
                let of = self.entities_of(name);
                let mut columns = table.columns.iter();
                columns.all(|held| {
                    let mut read = of.iter().flat_map(|entity| entity.columns);
                    read.any(|column| column.name.to_string() == held.name)
                })
            };
            let new: Vec<_> = missing.iter().filter(has).collect();
            let of = Object::Table(table.name.clone());
            let old = of.said(self.reading);
            let names: Vec<_> = new.iter().map(|(_, entity)| (*entity).to_owned()).collect();
            let said = match &names[..] {
                [] => return None,
                [one] => format!("{one}, which has each of its columns, has no table"),
                several => {
                    let several = several.join(", ");
                    format!("{several}, which have each of its columns, have no table")
                }
            };
            let renames = new.iter().map(|(new, _)| {
                let does = match new.schema == table.name.schema {
                    true => "the same table, under its new name",
                    false => "the same table, in its new schema",
                };
                Way::new(
                    [Answer::Rename(old.clone(), beside(&table.name, new))],
                    does,
                )
            });
            let said = format!("{old} is the table of no entity, and {said}");
            Some((of, question(said, renames, &old, "rows")))
        });
        asked.collect()
    }

    /// A type no field reads beside a missing one of the same labels.
    fn types(&self) -> Vec<Asked> {
        let standing = self.reading.standing.types.iter();
        let unsaid = standing.filter(|held| !self.types.contains_key(&held.name));
        let asked = unsaid.filter_map(|held| {
            let new = self.types.iter().filter(|(name, said)| {
                let same = said.labels.iter().eq(&held.labels);
                same && self.reading.standing.of_type(name).is_none()
            });
            let new: Vec<_> = new.map(|(name, _)| beside(&held.name, name)).collect();
            let of = Object::Type(held.name.clone());
            let old = of.said(self.reading);
            let said = format!(
                "{old} is a type no field reads, and {}, of the same labels",
                missing(&new)?
            );
            let renames = new.into_iter().map(|new| {
                let does = "the same type, under its new name";
                Way::new([Answer::Rename(old.clone(), new)], does)
            });
            Some((of, question(said, renames, &old, "")))
        });
        asked.collect()
    }

    /// A column no field reads: beside a missing one of its type, or beside one of another type that
    /// a field now reads as its own, or refusing each insert.
    fn columns(&self) -> Vec<Asked> {
        let mut asked = Vec::new();
        for table in &self.reading.standing.tables {
            let of = self.entities_of(&table.name);
            let Some(shape) = self.reading.shape(&table.name).filter(|_| !of.is_empty()) else {
                continue;
            };
            for left in leftovers(&of, shape) {
                let Leftover::Column(name) = left else {
                    continue;
                };
                let mut columns = shape.columns.iter();
                let held = columns.find(|column| column.name == name);
                asked.extend(held.and_then(|held| self.column(&table.name, held)));
            }
        }
        asked
    }

    fn column(&self, table: &Name, held: &ColumnShape) -> Option<Asked> {
        let of = Object::Column(table.clone(), held.name.clone());
        let old = of.said(self.reading);
        let whole = |name: &str| Object::Column(table.clone(), name.into()).said(self.reading);
        let met = self.differences.iter();
        let met = met.filter(|met| self.table_of(met.entity) == *table);
        // Each column of its type a field reads, and whether one stands under that name.
        let mut new: Vec<(String, Option<&str>)> = Vec::new();
        for met in met {
            let Some(place) = met.column else { continue };
            let wanted = &met.entity.columns[place];
            let stands = match &met.what {
                Differing::NoColumn => None,
                Differing::Type(stands) => Some(&**stands),
                _ => continue,
            };
            let one = (columns::name(met.entity, place), stands);
            if held.sql.contains(&wanted.sql.to_string()) && !new.contains(&one) {
                new.push(one);
            }
        }
        let refuses = !held.nullable && !held.filled;
        let gone: Vec<_> = new.iter().filter(|(_, stands)| stands.is_none()).collect();
        let gone: Vec<_> = gone.into_iter().map(|(name, _)| name.clone()).collect();
        if let Some(missing) = missing(&gone) {
            let said = format!("{old} is read by no field, and {missing}, of the same type");
            let renames = gone.into_iter().map(|new| {
                let does = "the same column, under its new name";
                Way::new([Answer::Rename(old.clone(), new)], does)
            });
            let mut question = question(said, renames, &old, "values");
            if refuses {
                question.keeps("it stays beside the new one, and may be null");
            }
            return Some((of, question));
        }
        if let Some((name, Some(stands))) = new.first() {
            let (one, reads) = (whole(name), &held.sql[0]);
            let said = format!(
                "{old} is read by no field, and {one} is {stands} where its field reads {reads}, \
                 the type of {old}"
            );
            let renamed = [
                Answer::Drop(one.clone()),
                Answer::Rename(old.clone(), name.clone()),
            ];
            let does =
                format!("the column a field now calls {name}; {one} leaves, with its values");
            let renames = [Way::new(renamed, does)];
            let mut question = question(said, renames, &old, "values");
            question.keeps(&format!("it stays, and {one} is made {reads}"));
            question.drops(&format!(", and {one} is made {reads}"));
            return Some((of, question));
        }
        refuses.then(|| {
            let said = format!(
                "{old} is read by no field, is never null, and nothing fills it: an insert is \
                 refused"
            );
            let mut question = question(said, [], &old, "values");
            question.keeps("it stays, and may be null");
            (of, question)
        })
    }

    /// A label no variant reads beside a missing one.
    fn labels(&self) -> Vec<Asked> {
        let mut asked = Vec::new();
        for (name, said) in self.types {
            let Some(held) = self.reading.standing.of_type(name) else {
                continue;
            };
            let new = said.labels.iter().map(ToString::to_string);
            let new: Vec<_> = new.filter(|label| !held.labels.contains(label)).collect();
            let Some(missing) = missing(&new) else {
                continue;
            };
            let unread = held.labels.iter();
            for label in unread.filter(|label| !said.labels.contains(&label.as_str())) {
                let of = Object::Label(name.clone(), label.clone());
                let old = of.said(self.reading);
                let said = format!("{old} is a label no variant reads, and {missing}");
                let renames = new.iter().map(|new| {
                    let does = "the same label, under its new name";
                    Way::new([Answer::Rename(old.clone(), new.clone())], does)
                });
                let mut question = question(said, renames, &old, "");
                question.keeps("it stays beside the new one: a row that holds it is not read");
                asked.push((of, question));
            }
        }
        asked
    }
}

impl Question {
    /// Say what keeping it does.
    fn keeps(&mut self, does: &str) {
        for way in &mut self.ways {
            if let [Answer::Keep(_)] = way.answers[..] {
                does.clone_into(&mut way.does);
            }
        }
    }

    /// Say what dropping it does besides.
    fn drops(&mut self, does: &str) {
        for way in &mut self.ways {
            if let [Answer::Drop(_)] = way.answers[..] {
                way.does.push_str(does);
            }
        }
    }
}

/// The question on `old`: `renames`, or it stays, or it leaves with what it `holds`.
fn question(
    said: String,
    renames: impl IntoIterator<Item = Way>,
    old: &str,
    holds: &str,
) -> Question {
    let with = match holds {
        "" => String::new(),
        holds => format!(", with its {holds}"),
    };
    let left = [
        Way::new(
            [Answer::Keep(old.into())],
            format!("it stays beside the new one{with}"),
        ),
        Way::new([Answer::Drop(old.into())], format!("it leaves{with}")),
    ];
    Question {
        said,
        ways: renames.into_iter().chain(left).collect(),
    }
}

/// That `names` are missing, `None` where there is none.
fn missing(names: &[String]) -> Option<String> {
    let quoted: Vec<_> = names.iter().map(|name| format!("{name:?}")).collect();
    match &quoted[..] {
        [] => None,
        [one] => Some(format!("{one} is missing")),
        several => Some(format!("{} are missing", several.join(", "))),
    }
}

/// `new` as a rename of `old` writes it: its schema first where it is another.
fn beside(old: &Name, new: &Name) -> String {
    match old.schema == new.schema {
        true => new.name.clone(),
        false => new.to_string(),
    }
}
