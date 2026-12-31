//! [`Difference`] — what an entity says of its table that the database does not hold so.

use std::fmt;

use nest_rs_core::__private::LineSafe;

use crate::column_name::ColumnName;
use crate::column_size::ColumnSize;
use crate::declared::Declared;
use crate::entity::EntityInfo;
use crate::on_delete::OnDelete;
use crate::relation_criteria::RelationCriteria;
use crate::relation_info::{InverseInfo, RelationInfo};
use crate::sql::quoted;
use crate::table;
use crate::table_shape::{ColumnShape, ForeignKeyShape, IndexShape, TableShape};

/// One difference between an entity and its table.
#[derive(Clone, Debug)]
pub struct Difference {
    /// The entity.
    pub entity: &'static EntityInfo,
    /// The place of its column, where it is about one.
    pub column: Option<usize>,
    /// What it is.
    pub what: Differing,
}

/// How an entity and its table differ.
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2, matched whole by nest-rs-orm's draft"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Differing {
    /// There is no such table: in none of these schemas, where its name says none.
    NoTable(Option<String>),
    /// Under its name stands a view, or a foreign table.
    View,
    /// The app's role may not read it.
    Unreadable,
    /// The app's role may not write it in each of these ways: `INSERT`.
    Unwritable(Vec<String>),
    /// There is no such column.
    NoColumn,
    /// The column is of this type.
    Type(String),
    /// The column is of this size, and rounds in silence some number its field takes.
    Rounds(ColumnSize),
    /// The column is of this size, or of none, and its field says otherwise.
    Size(Option<ColumnSize>),
    /// The column may be null and its field is no `Option`, or takes no null and its field is one.
    Nullable(bool),
    /// The database computes the column, and the app gives it a value.
    Generated,
    /// Nothing fills the column, and the app leaves it to the database.
    Unfilled,
    /// The database computes the column, and keeps it or not otherwise than its field says.
    Stored(bool),
    /// The column has a default, and an insert writes a null over it.
    Defaulted,
    /// The column's type lacks this label.
    NoLabel(String),
    /// The column's type has this label, which no variant reads.
    UnknownLabel(String),
    /// The table has this column, which takes no null and nothing fills, and no field reads.
    UnknownRequired(String),
    /// The table has this column, which says since when a row is deleted, and no field reads
    /// it: `true` where another entity of the table does.
    UnknownDeletedAt(String, bool),
    /// Another entity of the table says whose tenant a row is by this column, and this one does
    /// not.
    UnknownTenant(String),
    /// No index does what this one says.
    NoIndex(IndexShape),
    /// The one index that does what this one says holds the live rows alone, and more is found by
    /// it: the entity does not tell them from the others, or a relation's key is looked through for
    /// each row that points to one deleted.
    LiveIndex(IndexShape),
    /// The column this one points to, after its table, is not one its entity says unique: `true`
    /// where it is among live rows, a foreign key being held to every one.
    NotAKey(String, bool),
    /// The relation of this name is the way back of one that no relation of its entity says: what it
    /// would point by, and to.
    NoRelationBack(BackShape),
    /// Several rows of its entity may point to one by this column, after its table, and the relation
    /// of this name says neither that there is one nor which.
    SeveralRows(&'static str, String),
    /// Several rows of the entity that links them may link one pair by the relation of this name: it, and the
    /// two fields it goes by.
    SeveralLinks(&'static str, &'static str, [&'static str; 2]),
    /// What the relation of this name declares never ends, these asking for one another.
    Endless(&'static str, String),
    /// No foreign key does what this one says.
    NoForeignKey(ForeignKeyShape),
    /// The table has this foreign key, and no relation says its column's.
    UnknownForeignKey(ForeignKeyShape),
    /// Another entity of the table, this one, does the second where the row this column points to is
    /// deleted, and the relation says the first.
    UnlikeOnDelete(OnDelete, &'static str, OnDelete),
    /// The foreign key does the first where the row it points to is deleted, and the relation
    /// says the second.
    OnDelete(String, String),
}

/// The relation that a way back asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackShape {
    /// The way back's own name.
    name: &'static str,
    /// The entity whose rows would point here.
    from: &'static str,
    /// The column they would point by, after its table.
    by: String,
    /// The entity one of whose rows they would point to.
    entity: &'static str,
    /// The column of that one, after its table.
    to: String,
    /// The field they do point to instead, where they do.
    instead: Option<&'static str>,
}

/// Each difference between `entities` and their tables, `held` being what the database holds
/// under the name of each, a name with no schema looked for in `schemas`.
pub fn differences(
    entities: &[&'static EntityInfo],
    schemas: &str,
    held: &[Option<TableShape>],
) -> Vec<Difference> {
    let said = |place: fn(&EntityInfo) -> Option<usize>| -> Vec<(&str, String)> {
        let said = entities.iter().zip(held).filter_map(|(entity, held)| {
            let column = &entity.columns[place(entity)?];
            Some((&*held.as_ref()?.name, column.name.to_string()))
        });
        said.collect()
    };
    let deleted_at = said(|entity| entity.deleted_at);
    let tenants = said(|entity| entity.tenant);
    let of_the_table = |name: &str| -> Vec<&'static EntityInfo> {
        let named = |held: &Option<TableShape>| held.as_ref().is_some_and(|held| held.name == name);
        let of = entities.iter().zip(held).filter(|(_, held)| named(held));
        of.map(|(entity, _)| *entity).collect()
    };
    let met = entities.iter().zip(held).flat_map(|(entity, held)| {
        let of_one = match held {
            None => {
                let named = entity.table.to_string().contains('.');
                vec![(None, Differing::NoTable((!named).then(|| schemas.into())))]
            }
            Some(held) => {
                let mut met = compared(&TableShape::from(*entity), held, &deleted_at);
                let own = entity
                    .tenant
                    .map(|place| entity.columns[place].name.to_string());
                let mut others = tenants
                    .iter()
                    .filter(|(of, by)| *of == held.name && own.as_ref() != Some(by));
                let other = others.next().map(|(_, by)| by.clone());
                met.extend(other.map(|by| (None, Differing::UnknownTenant(by))));
                met.extend(unlike(entity, &of_the_table(&held.name)));
                met.extend(entity.relations.iter().filter_map(not_a_key));
                let inverses = entity.inverses.iter();
                met.extend(inverses.flat_map(|inverse| ill_pointed(entity, inverse)));
                let tenant = |column: &str| {
                    let mut tenants = tenants.iter();
                    tenants.any(|(of, by)| *of == held.name && by == column)
                };
                met.extend(unheld(entity, held, tenant));
                met
            }
        };
        of_one.into_iter().map(|(column, what)| Difference {
            entity,
            column,
            what,
        })
    });
    met.collect()
}

/// Each relation of `entity` by whose key one of `others`, the entities of its table, says that a
/// delete does something else.
fn unlike(
    entity: &'static EntityInfo,
    others: &[&'static EntityInfo],
) -> Vec<(Option<usize>, Differing)> {
    let key = |of: &EntityInfo, by: &RelationInfo| of.columns[by.key].name;
    let mut met = Vec::new();
    for own in entity.relations {
        let unlike = others.iter().find_map(|other| {
            let mut theirs = other.relations.iter();
            let theirs = theirs
                .find(|by| key(other, by) == key(entity, own) && by.on_delete != own.on_delete);
            Some(Differing::UnlikeOnDelete(
                own.on_delete,
                other.name,
                theirs?.on_delete,
            ))
        });
        met.extend(unlike.map(|unlike| (Some(own.key), unlike)));
    }
    met
}

/// That `relation` points to a column by which several rows of its entity may be found.
fn not_a_key(relation: &RelationInfo) -> Option<(Option<usize>, Differing)> {
    let (target, to) = ((relation.target)(), relation.found_by().name);
    let live = target.is_unique(&[to]);
    if live && (target.deleted_at.is_none() || target.is_key(to)) {
        return None;
    }
    Some((
        Some(relation.key),
        Differing::NotAKey(target.column(to), live),
    ))
}

/// That no relation of the entity whose rows `inverse` finds says its column `by` points to the one `entity`
/// has at `to`.
fn unsaid(
    inverse: &InverseInfo,
    by: ColumnName,
    (entity, to): (&'static EntityInfo, usize),
) -> Option<Differing> {
    let (from, to) = ((inverse.target)(), entity.columns[to].name);
    let mut keys = table::keys(from).iter();
    let by_it = keys.find(|(place, _)| from.columns[*place].name == by);
    let said = by_it.map(|(_, (_, relation))| relation);
    let here = said.filter(|said| (said.target)().table == entity.table);
    let found = here.map(|here| here.found_by().name);
    if found == Some(to) {
        return None;
    }
    Some(Differing::NoRelationBack(BackShape {
        name: inverse.name,
        from: from.name,
        by: from.column(by),
        entity: entity.name,
        to: entity.column(to),
        // The relation of a link takes no `to`.
        instead: found.filter(|_| inverse.link.is_none()).and_then(|found| {
            let mut columns = entity.columns.iter();
            Some(columns.find(|column| column.name == found)?.field)
        }),
    }))
}

/// What `inverse` says of the rows that point to one of `entity`'s, and that their own entity does
/// not: that they do, by a relation of theirs, that one alone does where it is written as one, and that one
/// alone links a pair.
fn ill_pointed(
    entity: &'static EntityInfo,
    inverse: &'static InverseInfo,
) -> Vec<(Option<usize>, Differing)> {
    let target = (inverse.target)();
    let mut met = Vec::new();
    met.extend(unsaid(inverse, inverse.key, (entity, inverse.to)));
    if let Some(link) = &inverse.link {
        let there = (link.target)();
        met.extend(unsaid(inverse, link.key, (there, there.key[0])));
        let mut asked = RelationCriteria::new(Some(link.key));
        if let Some(declared) = (inverse.declared)() {
            declared.ask(&mut asked);
        }
        let pair = [inverse.key, link.key];
        let pinned = asked.pinned().0.into_iter().map(|(column, _)| column);
        let held: Vec<_> = pair.into_iter().chain(pinned).collect();
        if met.is_empty() && !target.tells_apart(&held) {
            let pair = pair.map(|by| target.columns[target.place(by)].field);
            met.push(Differing::SeveralLinks(inverse.name, target.name, pair));
        }
    }
    if inverse.one && !target.is_unique(&[inverse.key]) {
        let by = target.column(inverse.key);
        met.push(Differing::SeveralRows(inverse.name, by));
    }
    let endless = (inverse.declared)().and_then(Declared::endless);
    met.extend(endless.map(|ring| Differing::Endless(inverse.name, ring)));
    met.into_iter().map(|met| (None, met)).collect()
}

/// Each foreign key of `held` by a column `entity` reads which no relation says of any of its columns,
/// whichever entity of the table: but for one that is the `tenant`'s, a write gives it unasked.
fn unheld(
    entity: &'static EntityInfo,
    held: &TableShape,
    tenant: impl Fn(&str) -> bool,
) -> Vec<(Option<usize>, Differing)> {
    let name = |place: usize| entity.columns[place].name.to_string();
    let keys: Vec<String> = table::keys(entity).iter().map(|key| name(key.0)).collect();
    let unheld = held.foreign_keys.iter().filter_map(|key| {
        let columns = key.columns.iter().map(|(column, _)| column);
        let own: Vec<&String> = columns.filter(|column| !tenant(column)).collect();
        if own.iter().any(|column| keys.contains(column)) {
            return None;
        }
        let place = (0..entity.columns.len()).find(|place| own.contains(&&name(*place)))?;
        Some((Some(place), Differing::UnknownForeignKey(key.clone())))
    });
    unheld.collect()
}

/// What `held` does not hold as `said`, each beside the place of the column it is about.
/// `deleted_at` is each column an entity reads the deleted rows of its table by.
fn compared(
    said: &TableShape,
    held: &TableShape,
    deleted_at: &[(&str, String)],
) -> Vec<(Option<usize>, Differing)> {
    if held.view {
        return vec![(None, Differing::View)];
    }
    let mut met = Vec::new();
    let place = |name: &str| said.columns.iter().position(|column| column.name == name);
    let unreadable = held.columns.iter().all(|column| !column.readable);
    if unreadable {
        met.push((None, Differing::Unreadable));
    }
    if !held.denied.is_empty() {
        met.push((None, Differing::Unwritable(held.denied.clone())));
    }
    for (place, said) in said.columns.iter().enumerate() {
        let mut differs = |what| met.push((Some(place), what));
        let Some(held) = held.columns.iter().find(|held| held.name == said.name) else {
            differs(Differing::NoColumn);
            continue;
        };
        if !held.readable && !unreadable {
            differs(Differing::Unreadable);
        }
        if held.nullable && !said.nullable || held.required && said.nullable {
            differs(Differing::Nullable(!said.nullable));
        }
        if held.generated && !said.filled {
            differs(Differing::Generated);
        } else if held.stored != said.stored && held.generated {
            differs(Differing::Stored(held.stored));
        } else if held.defaulted && !held.required && said.nullable && !said.defaulted {
            differs(Differing::Defaulted);
        }
        if said.filled && !held.filled {
            differs(Differing::Unfilled);
        }
        if !held.sql.contains(&said.sql[0]) {
            differs(Differing::Type(held.sql[0].clone()));
            continue;
        }
        if held.size != said.size {
            differs(match held.size {
                Some(size) if size.rounds(said.size) && !said.generated => Differing::Rounds(size),
                size => Differing::Size(size),
            });
        }
        let lacking = |label: &&String| !held.labels.contains(label);
        for label in said.labels.iter().filter(lacking) {
            differs(Differing::NoLabel(label.clone()));
        }
        let unknown = |label: &&String| !said.labels.contains(label);
        for label in held.labels.iter().filter(unknown) {
            differs(Differing::UnknownLabel(label.clone()));
        }
    }
    let unknown = |column: &&ColumnShape| place(&column.name).is_none();
    for column in held.columns.iter().filter(unknown) {
        let name = column.name.clone();
        let read = deleted_at.contains(&(&held.name, name.clone()));
        if read || name == "deleted_at" {
            met.push((None, Differing::UnknownDeletedAt(name, read)));
        } else if column.required && !column.filled {
            met.push((None, Differing::UnknownRequired(name)));
        }
    }
    for (at, index) in said.indexes.iter().enumerate() {
        let mut indexes = held.indexes.iter();
        if indexes.any(|held| answers(said, index, held)) {
            continue;
        }
        let mut serving = held.indexes.iter().filter(|held| held.serves(index));
        let live = serving.any(|held| live_alone(said, index, held));
        let alone = match &*index.columns {
            [Some(column)] => place(column),
            _ => None,
        };
        // The first is the key, which finds the one row a statement names.
        let what = if at == 0 || !live {
            Differing::NoIndex(index.clone())
        } else {
            Differing::LiveIndex(index.clone())
        };
        met.push((alone, what));
    }
    for key in &said.foreign_keys {
        let serving = held.foreign_keys.iter().filter(|held| held.serves(key));
        let ways: Vec<_> = serving.map(|held| &held.on_delete).collect();
        let what = match ways.first() {
            _ if ways.contains(&&key.on_delete) => continue,
            Some(way) => Differing::OnDelete((*way).clone(), key.on_delete.clone()),
            None => Differing::NoForeignKey(key.clone()),
        };
        met.push((place(&key.columns[0].0), what));
    }
    met
}

/// Whether `held` does, for each row it finds, what `index`, one that `said` says, does.
pub(crate) fn answers(said: &TableShape, index: &IndexShape, held: &IndexShape) -> bool {
    held.serves(index)
        && !live_alone(said, index, held)
        && (!index.unique || held.live == index.live)
}

/// Whether `held` leaves out rows found by `index`, one that `said` says.
fn live_alone(said: &TableShape, index: &IndexShape, held: &IndexShape) -> bool {
    let key = |key: &ForeignKeyShape| index.columns == [Some(key.columns[0].0.clone())];
    let of_relation = !index.unique && said.foreign_keys.iter().any(key);
    let known = |by: &String| said.columns.iter().any(|column| column.name == *by);
    let live = held.live.as_ref();
    live.is_some_and(|by| of_relation || !known(by))
}

/// Where a table named with no schema was looked for: the path the role may use of `schemas`.
pub(crate) fn looked_in(schemas: &str) -> String {
    match schemas {
        "" => "any schema this role may use".into(),
        schemas => format!("schema {}", LineSafe(schemas)),
    }
}

/// The sizes `met`, all of one entity: what each column is, and what its field says.
pub(crate) fn resized(met: &[Difference]) -> String {
    let size = |size: Option<ColumnSize>| size.map_or("none".to_owned(), |size| size.to_string());
    let columns = met.iter().filter_map(|met| {
        let column = &met.entity.columns[met.column?];
        let Differing::Size(held) = met.what else {
            return None;
        };
        let (held, said) = (size(held), size(column.size));
        Some(format!("{} {held}, said {said}", column.name))
    });
    format!(
        "{}: columns not of the size their fields say: {}",
        met.first().map_or("", |met| met.entity.name),
        columns.collect::<Vec<_>>().join("; ")
    )
}

/// That a column is of the size `held` and its field says `said`, and what to write where it says none.
fn sizes(held: Option<ColumnSize>, said: Option<ColumnSize>, rounds: bool) -> String {
    let is = held.map_or("has no bound".to_owned(), |held| format!("is {held}"));
    let silent = if rounds {
        ": what it is given past that would be rounded in silence"
    } else {
        ""
    };
    if let Some(said) = said {
        return format!("the column {is}, and the field says {said}{silent}");
    }
    let (write, widen) = if rounds {
        (". Write", ". Widen")
    } else {
        (": write", ": widen")
    };
    let remedy = match held.and_then(ColumnSize::word) {
        Some(word) => format!("{write} `#[column({word})]`, or widen the column"),
        None => format!("{widen} the column"),
    };
    format!("the column {is}, and the field does not say so{silent}{remedy}")
}

impl IndexShape {
    /// Whether it does what `said` says for the rows it holds: unique by the same columns, or
    /// its columns found first.
    fn serves(&self, said: &Self) -> bool {
        if !said.unique {
            return self.columns.starts_with(&said.columns);
        }
        let holds = |column| self.columns.contains(column);
        let same = self.columns.len() == said.columns.len() && said.columns.iter().all(holds);
        self.unique && same
    }
}

impl ForeignKeyShape {
    /// Whether it points where `said` does, whatever column it holds besides.
    pub fn serves(&self, said: &Self) -> bool {
        said.columns.iter().all(|pair| self.columns.contains(pair))
            && said.tables.iter().any(|table| self.tables.contains(table))
    }
}

impl Difference {
    /// Whether the app does not start on it. It starts on what a deployment may mean: a right
    /// withheld, a migration in two releases, one rolled back under an app that worked. There
    /// a write may be refused, and a row whose label no variant reads, each at its statement;
    /// a search may be slow, a deleted row read, a default unused, a deletion may do what the
    /// table says, and a key may point to a row its writer may not read. A column that rounds what
    /// its field takes is meant by none: nothing would say that a value changed.
    pub fn refuses(&self) -> bool {
        !matches!(
            self.what,
            Differing::Unwritable(_)
                | Differing::Size(_)
                | Differing::Nullable(false)
                | Differing::Defaulted
                | Differing::Stored(true)
                | Differing::UnknownLabel(_)
                | Differing::UnknownRequired(_)
                | Differing::UnknownDeletedAt(_, false)
                | Differing::NoIndex(IndexShape { unique: false, .. })
                | Differing::LiveIndex(_)
                | Differing::OnDelete(..)
                | Differing::UnknownForeignKey(_)
        )
    }
}

/// The entity or its field, then what to write or to correct, on one line.
impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entity = self.entity;
        let column = self.column.map(|place| &entity.columns[place]);
        let at = self.column.map(|place| entity.field(place));
        let at = at.unwrap_or_else(|| match &self.what {
            Differing::NoRelationBack(BackShape { name, .. })
            | Differing::SeveralRows(name, _)
            | Differing::SeveralLinks(name, ..)
            | Differing::Endless(name, _) => format!("{}.{name}", entity.name),
            _ => entity.name.to_owned(),
        });
        let held = column.map(|column| column.name.to_string());
        let held = quoted(&held.unwrap_or_else(|| entity.table.to_string()));
        let said = column.and_then(|column| column.size);
        let sql = column.map(|column| column.sql.to_string());
        let sql = sql.unwrap_or_default();
        write!(f, "{at}: ")?;
        match &self.what {
            Differing::NoTable(None) => write!(f, "no table {held}"),
            Differing::NoTable(Some(schemas)) => {
                write!(f, "no table {held} in {}", looked_in(schemas))
            }
            Differing::View => write!(
                f,
                "{held} is a view or a foreign table, and an entity reads a table"
            ),
            Differing::Unreadable => {
                let of = column.map_or("its schema", |_| "the schema of its type");
                write!(
                    f,
                    "this role may not read {held}: grant it SELECT, and USAGE on {of}"
                )
            }
            Differing::Unwritable(ways) => {
                write!(f, "this role may not {} in {held}", ways.join(", "))
            }
            Differing::NoColumn => write!(f, "no column {held}"),
            Differing::Type(held) => {
                let held = LineSafe(held);
                write!(f, "the column is {held}, and the field reads {sql}")
            }
            Differing::Rounds(held) => f.write_str(&sizes(Some(*held), said, true)),
            Differing::Size(held) => f.write_str(&sizes(*held, said, false)),
            Differing::Nullable(true) => {
                f.write_str("the column may be null, and the field is no Option")
            }
            Differing::Nullable(false) => f.write_str(
                "the column takes no null, and the field is an Option: a `None` is refused",
            ),
            Differing::Generated => {
                f.write_str("the column is generated, and the field does not say so")
            }
            Differing::Stored(true) => f.write_str(
                "the table stores the column, and the field says it is computed as it is read: \
                 write `#[column(generated)]`",
            ),
            Differing::Stored(false) => f.write_str(
                "the column is computed as it is read, which may fail, and the field does not say \
                 so: write `#[column(generated = virtual)]`",
            ),
            Differing::Unfilled => {
                f.write_str("the column has no default, and an insert leaves it to the database")
            }
            Differing::Defaulted => {
                f.write_str("the column has a default, and a `None` writes a null over it: ")?;
                f.write_str(match column.and_then(|column| column.name.member) {
                    Some(_) => "drop it, or say it on the group, `#[column(default = ...)]`",
                    None => "mark the field `#[column(default)]` to leave it to the table",
                })
            }
            Differing::NoLabel(label) => write!(f, "{sql} has no label {label:?}"),
            Differing::UnknownLabel(label) => {
                write!(f, "{sql} has a label no variant reads, {label:?}")
            }
            Differing::UnknownRequired(name) => write!(
                f,
                "no field is {name:?}, which takes no null and which nothing fills: an insert is \
                 refused"
            ),
            Differing::UnknownDeletedAt(name, _) => {
                write!(f, "no field is {name:?}: it reads the deleted rows too")
            }
            Differing::UnknownTenant(name) => write!(
                f,
                "no field marked `tenant` is {name:?}: it reads the rows of every tenant"
            ),
            Differing::NoIndex(index) => write!(f, "no {index}"),
            Differing::LiveIndex(index) => {
                write!(f, "the {index} leaves the deleted rows out")
            }
            Differing::NotAKey(to, false) => {
                write!(f, "it points to {to}, which is not unique: mark it so")
            }
            Differing::NotAKey(to, true) => write!(
                f,
                "it points to {to}, unique among live rows alone, and a foreign key is held to \
                 every row: point to the key, or to an entity of that table keyed by it"
            ),
            Differing::NoRelationBack(BackShape {
                from,
                by,
                entity,
                to,
                instead: None,
                ..
            }) => write!(
                f,
                "no relation points to {to} by {by}: declare it in `{from}` with a \
                 `BelongsTo<{entity}>`"
            ),
            Differing::NoRelationBack(BackShape {
                from,
                by,
                instead: Some(instead),
                ..
            }) => write!(
                f,
                "the relation of `{from}` by {by} points to `{instead}`: say `to = {instead}`"
            ),
            Differing::SeveralRows(_, by) => write!(
                f,
                "{by} is not unique: mark it so, or say which row with `order_by`"
            ),
            Differing::SeveralLinks(_, link, [near, far]) => write!(
                f,
                "several rows of `{link}` may link one pair: key it by `{near}` and `{far}`, or ask for the \
                 links themselves with a `HasMany<{link}>`"
            ),
            Differing::Endless(_, ring) => write!(
                f,
                "what it asks never ends, {ring}: ask one of them of its rows' columns alone"
            ),
            Differing::NoForeignKey(key) => write!(f, "no {key}"),
            Differing::UnknownForeignKey(key) => write!(
                f,
                "no relation says the {}: a key written there is held to no one's rules, declare \
                 it with a `BelongsTo`",
                LineSafe(&key.to_string())
            ),
            Differing::UnlikeOnDelete(own, other, theirs) => write!(
                f,
                "its relation says `on_delete = {}`, and {other}'s, by the same column of the \
                 same table, `{}`",
                own.said(),
                theirs.said()
            ),
            Differing::OnDelete(held, said) => write!(
                f,
                "the foreign key is on delete {held}, and the relation says {said}"
            ),
        }
    }
}
