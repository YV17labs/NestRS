//! [`Question`] — what the entities do not say and the draft does not guess.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;

use nest_rs_core::__private::LineSafe;
use nest_rs_database::__private::{ColumnShape, Difference, Differing, Leftover, leftovers};

use super::answer::Answer;
use super::columns;
use super::labels::{Said, misordered};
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
}

/// What keeps each of `questions` as it stands, where one may be kept: a command is pasted as it is
/// printed, and nothing is guessed in it that loses a value.
pub(super) fn kept(questions: &[Question]) -> Vec<Answer> {
    let ways = questions.iter().flat_map(Question::ways);
    let kept = ways.filter(|way| matches!(way, [Answer::Keep(_)]));
    kept.flatten().cloned().collect()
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
    pub(super) differences: &'a [Difference],
    pub(super) types: &'a BTreeMap<Name, Said>,
}

/// What dropping a column does.
const LEAVES: &str = "it leaves, with its values";

/// A question, and what it is of: an answer on that settles it.
type Asked = (Object, Question);

impl Asking<'_> {
    /// Each one, whether it was answered or not.
    pub(super) fn questions(&self) -> Vec<Asked> {
        let of = [
            self.tables(),
            self.types(),
            self.columns(),
            self.computed(),
            self.labels(),
            self.orders(),
        ];
        of.into_iter().flatten().collect()
    }

    /// A table no entity says beside each one that is missing.
    fn tables(&self) -> Vec<Asked> {
        let missing = self.differences.iter();
        let missing = missing.filter(|met| matches!(met.what, Differing::NoTable(_)));
        let mut missing: Vec<_> = missing
            .map(|met| (self.reading.table_of(met.entity), met.entity.name))
            .collect();
        missing.dedup_by(|one, before| one.0 == before.0);
        let standing = self.reading.standing.tables.iter();
        let unsaid = standing.filter(|table| self.reading.entities_of(&table.name).is_empty());
        let unsaid = unsaid.filter(|_| !missing.is_empty());
        let asked = unsaid.map(|table| {
            let read = |name: &Name, column: &str| {
                let of = self.reading.entities_of(name).iter();
                let mut read = of.flat_map(|entity| entity.columns);
                read.any(|read| read.name.to_string() == column)
            };
            let shared = |name: &Name| {
                let columns = table.columns.iter();
                columns.filter(|held| read(name, &held.name)).count()
            };
            let of = Object::Table(table.name.clone());
            let old = of.said(self.reading);
            let mut new: Vec<_> = missing
                .iter()
                .map(|(name, _)| (shared(name), name))
                .collect();
            new.sort_by_key(|(shared, _)| Reverse(*shared));
            let renames = new.into_iter().map(|(shared, new)| {
                let new_place = match new.schema == table.name.schema {
                    true => "under its new name",
                    false => "in its new schema",
                };
                let does = format!(
                    "the same table, {new_place}: {shared} of its {} columns {} there",
                    table.columns.len(),
                    if shared == 1 { "is" } else { "are" }
                );
                let rename = Answer::Rename(old.clone(), beside(&table.name, new));
                Way::new([rename], does)
            });
            let entities: Vec<_> = missing.iter().map(|(_, entity)| *entity).collect();
            let has = if entities.len() == 1 { "has" } else { "have" };
            let said = format!(
                "{old} is the table of no entity, and {} {has} no table",
                entities.join(", ")
            );
            let keep = "it stays beside the new one, with its rows";
            let drop = "it leaves, with its rows";
            (of, question(said, renames, &old, keep, drop))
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
            let keep = "it stays beside the new one";
            Some((of, question(said, renames, &old, keep, "it leaves")))
        });
        asked.collect()
    }

    /// A column no field reads: beside a missing one of its type, or beside one of another type that
    /// a field now reads as its own, or refusing each insert.
    fn columns(&self) -> Vec<Asked> {
        let mut asked = Vec::new();
        for table in &self.reading.standing.tables {
            let of = self.reading.entities_of(&table.name);
            let Some(shape) = self.reading.shape(&table.name).filter(|_| !of.is_empty()) else {
                continue;
            };
            for left in leftovers(of, shape) {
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
        let met = met.filter(|met| self.reading.table_of(met.entity) == *table);
        // Each missing column a rename may make it, and each that stands under a type a field no
        // longer reads, where the field reads that of this one.
        let (mut gone, mut taken) = (Vec::new(), None);
        for met in met {
            let Some(place) = met.column else { continue };
            let wanted = &met.entity.columns[place];
            let name = columns::name(met.entity, place);
            let sql = wanted.sql.to_string();
            let same = held.sql.contains(&sql);
            match &met.what {
                Differing::NoColumn if !wanted.generated => gone.push((!same, name, sql)),
                Differing::Type(stands) if same && taken.is_none() => taken = Some((name, stands)),
                _ => {}
            }
        }
        // Those of its type first.
        gone.sort_by_key(|(other, ..)| *other);
        gone.dedup();
        let alike = gone.iter().filter(|(other, ..)| !other).count();
        let refuses = !held.nullable && !held.filled;
        let names: Vec<_> = gone.iter().map(|(_, name, _)| name.clone()).collect();
        if let Some(missing) = missing(&names)
            && (alike > 0 || taken.is_none())
        {
            let of_type = if alike == gone.len() {
                ", of the same type"
            } else {
                ""
            };
            let said = format!("{old} is read by no field, and {missing}{of_type}");
            let renames = gone.into_iter().map(|(other, new, sql)| {
                let made = if other {
                    format!(", made {sql}")
                } else {
                    String::new()
                };
                let does = format!("the same column, under its new name{made}");
                Way::new([Answer::Rename(old.clone(), new)], does)
            });
            let keep = match refuses {
                true => "it stays beside the new one, and may be null",
                false => "it stays beside the new one, with its values",
            };
            return Some((of, question(said, renames, &old, keep, LEAVES)));
        }
        if let Some((name, stands)) = taken {
            let (one, reads) = (whole(&name), &held.sql[0]);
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
            let made = format!("and {one} is made {reads}");
            let keep = format!("it stays, {made}");
            let drop = format!("{LEAVES}, {made}");
            return Some((of, question(said, renames, &old, keep, drop)));
        }
        refuses.then(|| {
            let said = match self.reading.trigger(table) {
                None => format!(
                    "{old} is read by no field, is never null, and nothing fills it: an insert is \
                     refused"
                ),
                Some(trigger) => format!(
                    "{old} is read by no field, is never null, and has no default: an insert is \
                     refused, unless the trigger {trigger} fills it"
                ),
            };
            let keep = "it stays, and may be null";
            (of, question(said, [], &old, keep, LEAVES))
        })
    }

    /// A plain column whose field the database computes: Postgres makes no such one of it.
    fn computed(&self) -> Vec<Asked> {
        let mut asked: Vec<Asked> = Vec::new();
        for met in self.differences {
            let (Differing::Unfilled, Some(place)) = (&met.what, met.column) else {
                continue;
            };
            let table = self.reading.table_of(met.entity);
            let of = Object::Column(table.clone(), columns::name(met.entity, place));
            if !columns::is_computed(met.entity, place) || asked.iter().any(|(one, _)| *one == of) {
                continue;
            }
            let old = of.said(self.reading);
            let said = format!(
                "{old} is a plain column, and its field is computed by the database: none is made \
                 of one that stands"
            );
            let keep = self.reading.trigger(&table).map(|trigger| {
                let does = format!("it stays as it is: the trigger {trigger} fills it");
                Way::new([Answer::Keep(old.clone())], does)
            });
            let does = format!("{LEAVES}, and is made again, computed");
            let drop = Way::new([Answer::Drop(old)], does);
            let ways = keep.into_iter().chain([drop]).collect();
            asked.push((of, Question { said, ways }));
        }
        asked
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
                let keep = "it stays beside the new one: a row that holds it is not read";
                asked.push((of, question(said, renames, &old, keep, "it leaves")));
            }
        }
        asked
    }

    /// A type whose labels its enum orders otherwise.
    fn orders(&self) -> Vec<Asked> {
        let types = self.types.iter().filter_map(|(name, said)| {
            let held = self.reading.standing.of_type(name)?;
            let (held, wanted) = misordered(&said.labels, &held.labels)?;
            let of = Object::Type(name.clone());
            let old = of.said(self.reading);
            let question = Question {
                said: format!(
                    "{old} is ordered {}, and its enum {}: ORDER BY, < and > follow the type",
                    held.join(", "),
                    wanted.join(", ")
                ),
                ways: vec![
                    Way::new(
                        [Answer::Keep(old.clone())],
                        "it stays so: nothing changes for an app that never sorts by it",
                    ),
                    Way::new(
                        [Answer::Reorder(old)],
                        "ORDER BY, < and > follow the enum; each table that stores it is rewritten",
                    ),
                ],
            };
            Some((of, question))
        });
        types.collect()
    }
}

/// The question on `old`: one of `renames`, or it stays, or it leaves, each saying what that does.
fn question(
    said: String,
    renames: impl IntoIterator<Item = Way>,
    old: &str,
    keep: impl Into<String>,
    drop: impl Into<String>,
) -> Question {
    let left = [
        Way::new([Answer::Keep(old.into())], keep),
        Way::new([Answer::Drop(old.into())], drop),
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
