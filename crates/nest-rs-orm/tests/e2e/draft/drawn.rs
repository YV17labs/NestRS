//! [`Drawn`] — the entities of an app drawn at random, then edited as a developer edits theirs, and
//! the dump of what a database holds.
//!
//! Drawn away, for a draft leaves them to the developer or never sees them: a cast that alters a
//! value, a size taken off a column, a computed column, a default no constant says, a constant
//! taken off a column that stays required, or whose name a group's member takes, and two names that
//! collide.

use std::any::TypeId;
use std::sync::Mutex;

use nest_rs_database::__private::{
    Changeset, ColumnInfo, ColumnSize, EntityInfo, FieldInfo, IndexInfo, MemberInfo, OnDelete,
    RelationInfo, SqlType, Table, Value, columns,
};
use sqlx::postgres::PgConnectOptions;

use crate::lab::Lab;

/// SplitMix64: a round is drawn from its seed alone, the same on every run.
pub(super) struct Draws(pub(super) u64);

impl Draws {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut drawn = self.0;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        drawn ^ (drawn >> 31)
    }

    /// One of the numbers under `count`.
    pub(super) fn under(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }

    fn of<T: Clone>(&mut self, among: &[T]) -> Option<T> {
        (!among.is_empty()).then(|| among[self.under(among.len())].clone())
    }

    fn chance(&mut self, per_cent: u64) -> bool {
        self.next() % 100 < per_cent
    }
}

/// What a column holds, `Enum` and `Enums` being of the type at that place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain(SqlType),
    List(&'static SqlType),
    Enum(usize),
    Enums(usize),
}

const PLAIN: [SqlType; 14] = [
    SqlType::Uuid,
    SqlType::Text,
    SqlType::SmallInt,
    SqlType::Int,
    SqlType::BigInt,
    SqlType::Bool,
    SqlType::Real,
    SqlType::Double,
    SqlType::Inet,
    SqlType::Numeric,
    SqlType::Date,
    SqlType::Time,
    SqlType::LocalDateTime,
    SqlType::Bytes,
];

const LISTS: [&SqlType; 4] = [
    &SqlType::Text,
    &SqlType::SmallInt,
    &SqlType::BigInt,
    &SqlType::Uuid,
];

/// What a key holds.
const KEYS: [SqlType; 4] = [SqlType::BigInt, SqlType::Int, SqlType::Uuid, SqlType::Text];

/// The one label each type has, which is the default of its columns and of the texts: a column that
/// takes the place of another has the same.
const IDLE: &str = "idle";

/// The constant that fills a column of a type that has one, but a label's, which is [`IDLE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Says {
    One,
    Another,
    /// None, and it may be null.
    Nothing,
}

#[derive(Clone, Debug)]
struct Column {
    name: &'static str,
    kind: Kind,
    nullable: bool,
    /// Which constant fills it.
    says: Says,
    /// Whether its size is the larger of the two its type has, where [`is_sized`] says it has one.
    large: bool,
    /// The place of the table it points to, whether by its second entity, and what deleting there
    /// does.
    points: Option<(usize, bool, OnDelete)>,
}

#[derive(Clone, Debug)]
struct Drawing {
    /// What it is among the tables, whatever it is called.
    id: usize,
    schema: Option<&'static str>,
    name: &'static str,
    /// Its key's first, then the others.
    columns: Vec<Column>,
    /// How many columns its key has.
    key: usize,
    soft: bool,
    /// The names of its columns, and whether it is unique.
    indexes: Vec<(Vec<&'static str>, bool)>,
    /// The column another entity of the table is found by, reading it and every other one of what
    /// it holds.
    second: Option<&'static str>,
}

/// The entities of an app.
#[derive(Clone, Debug, Default)]
pub(super) struct Drawn {
    tables: Vec<Drawing>,
    /// Each type of labels: its name, and its labels in the order of its variants.
    types: Vec<(&'static str, Vec<&'static str>)>,
    /// How many names were given: none is given twice.
    named: usize,
}

const SCHEMAS: [Option<&str>; 3] = [None, None, Some("billing")];

fn leak<T>(held: Vec<T>) -> &'static [T] {
    Box::leak(held.into_boxed_slice())
}

impl Drawn {
    /// An app of two to five tables.
    pub(super) fn at_first(draws: &mut Draws) -> Self {
        let mut drawn = Self::default();
        for _ in 0..1 + draws.under(2) {
            drawn.add_type(draws);
        }
        for _ in 0..2 + draws.under(4) {
            drawn.add_table(draws);
        }
        for table in 0..drawn.tables.len() {
            for _ in 0..draws.under(3) {
                drawn.add_relation(draws, table);
            }
        }
        drawn
    }

    fn name(&mut self, of: &str) -> &'static str {
        self.named += 1;
        Box::leak(format!("{of}{}", self.named).into_boxed_str())
    }

    fn add_type(&mut self, draws: &mut Draws) {
        let mut labels = vec![IDLE];
        for _ in 0..1 + draws.under(3) {
            labels.push(self.name("label "));
        }
        let name = self.type_name(draws);
        self.types.push((name, labels));
    }

    fn type_name(&mut self, draws: &mut Draws) -> &'static str {
        self.name(if draws.chance(30) {
            "billing.kind"
        } else {
            "kind"
        })
    }

    fn kind(&self, draws: &mut Draws) -> Kind {
        match draws.under(10) {
            0 | 1 => Kind::Enum(draws.under(self.types.len())),
            2 => Kind::Enums(draws.under(self.types.len())),
            3 => Kind::List(LISTS[draws.under(LISTS.len())]),
            4 => Kind::Plain(SqlType::Json),
            _ => Kind::Plain(PLAIN[draws.under(PLAIN.len())]),
        }
    }

    fn column(&mut self, draws: &mut Draws) -> Column {
        Column {
            name: self.name(if draws.chance(50) { "cs" } else { "c" }),
            kind: self.kind(draws),
            nullable: draws.chance(50),
            says: Says::One,
            large: draws.chance(50),
            points: None,
        }
    }

    /// The columns of a group, whose names open with its own.
    fn group(&mut self, draws: &mut Draws) -> [Column; 2] {
        let group = self.name("g");
        ["a", "bs"].map(|member| {
            let member = self.name(&format!("{group}_{member}"));
            Column {
                name: member,
                ..self.column(draws)
            }
        })
    }

    fn add_table(&mut self, draws: &mut Draws) {
        let keyed = |name, kind| Column {
            name,
            kind: Kind::Plain(kind),
            nullable: false,
            says: Says::One,
            large: false,
            points: None,
        };
        let key = if draws.chance(75) { 1 } else { 2 };
        let mut columns = match key {
            1 => vec![keyed("id", KEYS[draws.under(3)])],
            _ => vec![
                keyed(self.name("k"), KEYS[draws.under(4)]),
                keyed(self.name("k"), KEYS[draws.under(4)]),
            ],
        };
        for _ in 0..2 + draws.under(5) {
            columns.push(self.column(draws));
        }
        if draws.chance(30) {
            columns.extend(self.group(draws));
        }
        // One of its own, which none of another table is taken for.
        let by = if draws.chance(50) { "bys" } else { "by" };
        columns.push(keyed(self.name(by), KEYS[draws.under(4)]));
        let table = Drawing {
            id: self.named,
            schema: SCHEMAS[draws.under(3)],
            name: self.name("t"),
            columns,
            key,
            soft: draws.chance(40),
            indexes: Vec::new(),
            second: None,
        };
        self.tables.push(table);
        let place = self.tables.len() - 1;
        for _ in 0..draws.under(3) {
            self.add_index(draws, place);
        }
        if draws.chance(25) {
            self.add_second(draws, place);
        }
    }

    fn add_index(&mut self, draws: &mut Draws, table: usize) {
        let table = &mut self.tables[table];
        let sorted = |column: &&Column| column.kind != Kind::Plain(SqlType::Json);
        let mut free: Vec<_> = table.columns[table.key..].iter().filter(sorted).collect();
        let mut columns = Vec::new();
        for _ in 0..1 + draws.under(2) {
            if !free.is_empty() {
                columns.push(free.remove(draws.under(free.len())).name);
            }
        }
        // `#[entity]` refuses two over the same columns, a relation's own among them.
        let same = |held: &[&str]| held == columns;
        let of_relation = |column: &Column| column.points.is_some() && same(&[column.name]);
        let taken = table.indexes.iter().any(|(held, _)| same(held))
            || table.columns.iter().any(of_relation);
        if !columns.is_empty() && !taken {
            table.indexes.push((columns, draws.chance(50)));
        }
    }

    /// Whether `column` may be the key of an entity.
    fn finds(column: &Column) -> bool {
        // A text of any other column has a default, which a key has not.
        let named = |kind| kind != SqlType::Text || column.name.starts_with("by");
        let key = |kind| column.kind == Kind::Plain(kind) && named(kind);
        !column.nullable && column.points.is_none() && KEYS.into_iter().any(key)
    }

    fn add_second(&mut self, draws: &mut Draws, table: usize) {
        let table = &mut self.tables[table];
        let able = table.columns[table.key..]
            .iter()
            .filter(|column| Self::finds(column));
        let able: Vec<_> = able.map(|column| column.name).collect();
        table.second = draws.of(&able);
    }

    /// The column a relation to `table` finds, where one column does.
    fn found(&self, table: usize, by_second: bool) -> Option<&Column> {
        let table = &self.tables[table];
        match by_second {
            true => table
                .columns
                .iter()
                .find(|column| Some(column.name) == table.second),
            false => (table.key == 1).then(|| &table.columns[0]),
        }
    }

    fn add_relation(&mut self, draws: &mut Draws, from: usize) {
        let (to, by_second) = (draws.under(self.tables.len()), draws.chance(30));
        let Some(kind) = self.found(to, by_second).map(|column| column.kind) else {
            return;
        };
        let nullable = draws.chance(50);
        let on_delete = self.on_delete(draws, nullable);
        let name = self.name(if draws.chance(50) { "rs" } else { "r" });
        self.tables[from].columns.push(Column {
            name,
            kind,
            nullable,
            says: Says::One,
            large: draws.chance(50),
            points: Some((to, by_second, on_delete)),
        });
    }

    fn on_delete(&self, draws: &mut Draws, nullable: bool) -> OnDelete {
        match draws.under(if nullable { 3 } else { 2 }) {
            0 => OnDelete::Restrict,
            1 => OnDelete::Cascade,
            _ => OnDelete::SetNull,
        }
    }

    /// Each column pointing to what `to` answers yes of.
    fn pointing(&mut self, to: impl Fn(usize, bool) -> bool) -> impl Iterator<Item = &mut Column> {
        let columns = self.tables.iter_mut().flat_map(|table| &mut table.columns);
        columns.filter(move |column| column.points.is_some_and(|(at, by, _)| to(at, by)))
    }

    /// Edit it `count` times, and say how.
    pub(super) fn edited(&mut self, draws: &mut Draws, count: usize) -> Vec<String> {
        let mut said = Vec::new();
        for _ in 0..count * 20 {
            if said.len() == count {
                break;
            }
            said.extend(self.edit(draws));
        }
        said
    }

    /// One edit, where the one drawn can be made.
    fn edit(&mut self, draws: &mut Draws) -> Option<String> {
        let at = draws.under(self.tables.len());
        let table = self.tables[at].clone();
        // Any but its key's and the one no other table has.
        let own = |column: &Column| {
            table.columns[table.key..]
                .iter()
                .any(|c| c.name == column.name)
        };
        let free = |column: &&Column| own(column) && !column.name.starts_with("by");
        let columns: Vec<_> = table.columns.iter().filter(free).map(|c| c.name).collect();
        let one = draws.of(&columns);
        let place = |name: &str| table.columns.iter().position(|column| column.name == name);
        let said = |what: &str, of: &str| Some(format!("{what} {}.{of}", table.name));
        match draws.under(28) {
            0 => {
                self.add_table(draws);
                Some("add a table".into())
            }
            1 if self.tables.len() > 2 => {
                self.pointing(|to, _| to == at)
                    .for_each(|column| column.points = None);
                self.tables.remove(at);
                self.pointing(|to, _| to > at).for_each(|column| {
                    column.points = column.points.map(|(to, by, on)| (to - 1, by, on));
                });
                said("drop", "")
            }
            2 => {
                self.tables[at].name = self.name("t");
                said("rename", self.tables[at].name)
            }
            3 => {
                self.tables[at].schema = match table.schema {
                    None => Some("billing"),
                    Some(_) => None,
                };
                said("move", "")
            }
            4 | 5 => {
                let column = self.column(draws);
                let name = column.name;
                self.tables[at].columns.push(column);
                said("add", name)
            }
            6 | 7 => {
                let name = one?;
                self.lose(at, name);
                said("drop", name)
            }
            8 | 9 => {
                let of_key = if draws.chance(30) {
                    table.key
                } else {
                    table.columns.len()
                };
                let columns = table.columns[..of_key].iter();
                let columns: Vec<_> = columns.map(|column| column.name).collect();
                let old = draws.of(&columns).filter(|name| *name != "id")?;
                let new = self.name(old.trim_end_matches(char::is_numeric));
                self.renamed(at, old, new);
                Some(format!("rename {}.{old} to {new}", table.name))
            }
            10 | 11 => {
                let name = one?;
                let place = place(name)?;
                let column = &table.columns[place];
                if column.points.is_some() || table.second == Some(name) {
                    return None;
                }
                self.tables[at].columns[place].kind = self.wider(draws, column.kind)?;
                said("retype", name)
            }
            12 => {
                let int = |column: &Column| column.kind == Kind::Plain(SqlType::Int);
                if table.key != 1 || !int(&table.columns[0]) {
                    return None;
                }
                let larger = Kind::Plain(SqlType::BigInt);
                self.tables[at].columns[0].kind = larger;
                self.pointing(|to, by| to == at && !by)
                    .for_each(|column| column.kind = larger);
                said("retype", "id")
            }
            13 => {
                let name = one.filter(|name| table.second != Some(name))?;
                let column = &mut self.tables[at].columns[place(name)?];
                column.says = Says::One;
                if column.nullable
                    && let Some((_, _, on_delete @ OnDelete::SetNull)) = &mut column.points
                {
                    *on_delete = OnDelete::Restrict;
                }
                column.nullable = !column.nullable;
                said("null or not", name)
            }
            14 => {
                self.add_index(draws, at);
                said("index", "")
            }
            15 if !table.indexes.is_empty() => {
                let index = draws.under(table.indexes.len());
                let indexes = &mut self.tables[at].indexes;
                match draws.chance(50) {
                    true => drop(indexes.remove(index)),
                    false => indexes[index].1 = !indexes[index].1,
                }
                said("change an index of", "")
            }
            16 => {
                self.tables[at].soft = !table.soft;
                said("delete softly or not", "")
            }
            17 => {
                self.add_relation(draws, at);
                said("point from", "")
            }
            18 => {
                let place = place(one?)?;
                let points = table.columns[place].points?;
                let nullable = table.columns[place].nullable;
                let on_delete = self.on_delete(draws, nullable);
                self.tables[at].columns[place].points = match draws.chance(50) {
                    true => None,
                    false => Some((points.0, points.1, on_delete)),
                };
                said("point otherwise from", table.columns[place].name)
            }
            19 => {
                match table.second {
                    None => self.add_second(draws, at),
                    Some(_) => {
                        self.pointing(|to, by| to == at && by)
                            .for_each(|column| column.points = None);
                        self.tables[at].second = None;
                    }
                }
                said("another entity or none of", "")
            }
            20 => Some(self.relabelled(draws)),
            21 | 22 => {
                let name = one?;
                let column = &mut self.tables[at].columns[place(name)?];
                column.says = match column.says {
                    Says::One if column.nullable && draws.chance(50) => Says::Nothing,
                    Says::One => Says::Another,
                    _ => Says::One,
                };
                said("another constant or none of", name)
            }
            23 => {
                let group = self.group(draws);
                let name = group[0].name;
                self.tables[at].columns.extend(group);
                said("add a group with", name)
            }
            24 | 25 => {
                let of = draws.under(self.types.len());
                let (name, labels) = &mut self.types[of];
                labels.rotate_left(1);
                Some(format!("other order of {name}: {labels:?}"))
            }
            26 | 27 => {
                let sized = |column: &&Column| size(column).is_some();
                let columns: Vec<_> = table.columns.iter().filter(sized).collect();
                let name = draws.of(&columns)?.name;
                let column = &mut self.tables[at].columns[place(name)?];
                column.large = !column.large;
                said("another size of", name)
            }
            _ => None,
        }
    }

    fn relabelled(&mut self, draws: &mut Draws) -> String {
        let at = draws.under(self.types.len());
        let new = self.name("label ");
        let of = self.types[at].1.len();
        let label = 1 + draws.under(of);
        let labels = &mut self.types[at].1;
        // The default of its columns is one of its labels.
        let may_go = label < of && labels[label] != IDLE;
        match draws.under(4) {
            0 => labels.insert(label, new),
            1 if may_go => labels[label] = new,
            2 if of > 2 && may_go => drop(labels.remove(label)),
            _ => {
                self.types[at].0 = self.type_name(draws);
                return format!("rename a type to {}", self.types[at].0);
            }
        }
        format!(
            "other labels of {}: {:?}",
            self.types[at].0, self.types[at].1
        )
    }

    /// A type every value of `kind` is one of, or whose values it holds as they are, or is refused.
    fn wider(&self, draws: &mut Draws, kind: Kind) -> Option<Kind> {
        let plain: &[SqlType] = match kind {
            Kind::Plain(SqlType::Text) => return Some(Kind::Enum(draws.under(self.types.len()))),
            Kind::Enum(_) if draws.chance(50) => return Some(Kind::Plain(SqlType::Text)),
            Kind::Enum(held) => {
                let to = draws.under(self.types.len());
                return (to != held).then_some(Kind::Enum(to));
            }
            Kind::Enums(_) => return Some(Kind::List(&SqlType::Text)),
            Kind::List(SqlType::Text) => {
                return Some(Kind::Enums(draws.under(self.types.len())));
            }
            Kind::List(SqlType::SmallInt) => return Some(Kind::List(&SqlType::BigInt)),
            Kind::Plain(SqlType::SmallInt) => &[
                SqlType::Int,
                SqlType::BigInt,
                SqlType::Real,
                SqlType::Numeric,
            ],
            Kind::Plain(SqlType::Int) => &[SqlType::SmallInt, SqlType::BigInt, SqlType::Double],
            Kind::Plain(SqlType::BigInt) => &[SqlType::Int, SqlType::Numeric],
            Kind::Plain(SqlType::Real) => &[SqlType::Double],
            Kind::Plain(SqlType::Date) => &[SqlType::LocalDateTime],
            _ => &[],
        };
        draws.of(plain).map(Kind::Plain)
    }

    /// `name` read by no field any more.
    fn lose(&mut self, at: usize, name: &str) {
        let table = &mut self.tables[at];
        table.columns.retain(|column| column.name != name);
        table
            .indexes
            .retain(|(columns, _)| !columns.contains(&name));
        if table.second == Some(name) {
            table.second = None;
            self.pointing(|to, by| to == at && by)
                .for_each(|column| column.points = None);
        }
    }

    fn renamed(&mut self, at: usize, old: &str, new: &'static str) {
        let table = &mut self.tables[at];
        let columns = table.columns.iter_mut().map(|column| &mut column.name);
        let indexed = table.indexes.iter_mut().flat_map(|(columns, _)| columns);
        let named = columns.chain(indexed).chain(&mut table.second);
        named
            .filter(|name| **name == old)
            .for_each(|name| *name = new);
    }

    fn sql(&self, kind: Kind) -> SqlType {
        let of = |at: usize| {
            let (name, labels) = &self.types[at];
            SqlType::Enum(name, leak(labels.clone()))
        };
        match kind {
            Kind::Plain(sql) => sql,
            Kind::List(item) => SqlType::Array(item),
            Kind::Enum(at) => of(at),
            Kind::Enums(at) => SqlType::Array(Box::leak(Box::new(of(at)))),
        }
    }

    /// It as a binary links it: until another is asked for, since a relation reads a slot of the
    /// binary's own.
    pub(super) fn infos(&self) -> Vec<&'static EntityInfo> {
        assert!(self.tables.len() * 2 <= SLOTS.len(), "a slot for each");
        let mut infos = Vec::new();
        for (at, table) in self.tables.iter().enumerate() {
            for by_second in [false, true] {
                if by_second && table.second.is_none() {
                    continue;
                }
                let info: &'static EntityInfo =
                    Box::leak(Box::new(self.info(at, table, by_second)));
                held()[slot(at, by_second)] = Some(info);
                infos.push(info);
            }
        }
        infos.sort_by_key(|info| info.name);
        infos
    }

    fn info(&self, at: usize, table: &Drawing, by_second: bool) -> EntityInfo {
        let slot = &SLOTS[slot(at, by_second)];
        let read = |(place, column): &(usize, &Column)| {
            !by_second || Some(column.name) == table.second || place % 2 == 1
        };
        let read: Vec<_> = table.columns.iter().enumerate().filter(read).collect();
        let read: Vec<_> = read.into_iter().map(|(_, column)| column).collect();
        let place = |name: &str| read.iter().position(|column| column.name == name);
        let mut columns: Vec<_> = read
            .iter()
            .map(|column| {
                let sql = self.sql(column.kind);
                let field = format!("{}{}", column.name, suffix(column.says));
                let field = Box::leak(field.into_boxed_str());
                ColumnInfo {
                    field,
                    filled: column.name == "id" && sql != SqlType::Uuid,
                    given: column.name != "id" && constant(field, sql).is_none(),
                    size: size(column),
                    ..info(column.name, sql, column.nullable)
                }
            })
            .collect();
        columns.push(info("created_at", SqlType::Timestamp, false));
        if table.soft {
            columns.push(info("deleted_at", SqlType::Timestamp, true));
        }
        let key: Vec<_> = match by_second {
            true => table.second.and_then(place).into_iter().collect(),
            false => (0..table.key).collect(),
        };
        let indexes = table.indexes.iter().filter_map(|(names, unique)| {
            let places: Option<Vec<_>> = names.iter().map(|name| place(name)).collect();
            Some(IndexInfo {
                columns: leak(places?),
                unique: *unique,
            })
        });
        let relations = read.iter().enumerate().filter_map(|(key, column)| {
            let (to, by_second, on_delete) = column.points?;
            Some(RelationInfo {
                name: "points",
                key,
                target: SLOTS[self::slot(to, by_second)].info,
                to: None,
                on_delete,
            })
        });
        let name = match table.schema {
            Some(schema) => format!("{schema}.{}", table.name),
            None => table.name.to_owned(),
        };
        let read = read.len();
        let entity = format!("{}{}", if by_second { "Other" } else { "Of" }, table.id);
        EntityInfo {
            id: (slot.id)(),
            name: Box::leak(entity.into_boxed_str()),
            origin: module_path!(),
            table: Table::new(Box::leak(name.into_boxed_str())),
            columns: leak(columns),
            key: leak(key),
            created_at: Some(read),
            updated_at: None,
            deleted_at: table.soft.then_some(read + 1),
            tenant: None,
            indexes: leak(indexes.collect()),
            relations: leak(relations.collect()),
            inverses: &[],
            constants: slot.constants,
        }
    }
}

/// Whether the column `name` says a size, where its type has one: another column takes its place
/// alone where it does too, for a draft leaves a size no field says.
pub(super) fn is_sized(name: &str) -> bool {
    name.trim_end_matches(char::is_numeric).ends_with('s')
}

/// Of two lengths, each holds the other's defaults; of two precisions, each rounds as the other.
fn size(column: &Column) -> Option<ColumnSize> {
    let of = match column.kind {
        Kind::Plain(SqlType::Text) => [ColumnSize::Length(8), ColumnSize::Length(16)],
        Kind::Plain(SqlType::Numeric) => [10, 12].map(|precision| ColumnSize::Digits {
            precision,
            scale: 2,
        }),
        _ => return None,
    };
    is_sized(column.name).then_some(of[usize::from(column.large)])
}

fn info(name: &'static str, sql: SqlType, nullable: bool) -> ColumnInfo {
    let group = name.split_once('_').filter(|_| name.starts_with('g'));
    let (column, name) = group.map_or((name, None), |(group, member)| (group, Some(member)));
    let [info] = columns(&[FieldInfo {
        field: column,
        column,
        members: leak(vec![MemberInfo::of::<bool>(name)]),
        size: None,
        nullable: false,
        generated: false,
        stored: true,
        granted: false,
        filled: false,
        given: false,
    }]);
    ColumnInfo {
        sql,
        nullable,
        ..info
    }
}

/// What an entity says by a function, which holds nothing: it answers for the one in its slot.
struct Slot {
    info: fn() -> &'static EntityInfo,
    id: fn() -> TypeId,
    constants: fn(&mut Changeset),
}

/// The entity in each slot.
static HELD: Mutex<[Option<&EntityInfo>; 32]> = Mutex::new([None; 32]);

fn held() -> std::sync::MutexGuard<'static, [Option<&'static EntityInfo>; 32]> {
    HELD.lock().expect("no test holds it as it fails")
}

fn slot(table: usize, by_second: bool) -> usize {
    table * 2 + usize::from(by_second)
}

fn held_at<const N: usize>() -> &'static EntityInfo {
    held()[N].expect("the entity it points to")
}

fn constants<const N: usize>(row: &mut Changeset) {
    for column in held_at::<N>().columns {
        if let Some(constant) = constant(column.field, column.sql) {
            row.fill(column.name, constant);
        }
    }
}

/// What the name of a field ends with, so that a slot, which holds nothing, tells its constant.
fn suffix(says: Says) -> &'static str {
    match says {
        Says::One => "",
        Says::Another => " another",
        Says::Nothing => " nothing",
    }
}

/// What an insert leaves in the column of `field`, where that says so.
fn constant(field: &str, sql: SqlType) -> Option<Value> {
    let another = field.ends_with(suffix(Says::Another));
    match sql {
        _ if field.ends_with(suffix(Says::Nothing)) => None,
        SqlType::Text if field.starts_with(['c', 'r']) => {
            Some(Value::Text(if another { "another" } else { IDLE }.into()))
        }
        SqlType::Enum(..) => Some(Value::Label(sql, IDLE)),
        SqlType::Bool => Some(Value::Bool(another)),
        _ => None,
    }
}

const fn in_slot<const N: usize>() -> Slot {
    Slot {
        info: held_at::<N>,
        id: TypeId::of::<[(); N]>,
        constants: constants::<N>,
    }
}

macro_rules! slots {
    ($($place:literal)*) => {
        [$(in_slot::<$place>()),*]
    };
}

static SLOTS: [Slot; 32] = slots!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31
);

impl Lab {
    /// Its schema as `pg_dump` says it, taken on the server, which has that of its own release.
    pub(super) async fn dump(&mut self) -> String {
        let at: PgConnectOptions = self.url().parse().expect("a Postgres URL");
        let (user, database) = (at.get_username(), at.get_database().expect("its name"));
        self.execute(&format!(
            "DROP TABLE IF EXISTS pg_temp.dump; \
             CREATE TEMP TABLE dump (place int GENERATED ALWAYS AS IDENTITY, line text); \
             COPY dump (line) FROM PROGRAM 'pg_dump --schema-only --no-owner \
             --exclude-table=nestrs_* -U {user} -d {database}' \
             WITH (FORMAT csv, DELIMITER e'\\x01', QUOTE e'\\x02')"
        ))
        .await;
        let lines: Vec<(Option<String>,)> = self
            .rows("SELECT line FROM pg_temp.dump ORDER BY place")
            .await;
        let lines: Vec<_> = lines.into_iter().filter_map(|(line,)| line).collect();
        flat(&lines)
    }
}

/// A dump without what says how a schema came to be: the order of a table's columns, the name of a `NOT NULL`, which keeps its first, and that of a sequence, which does too;
/// and a schema left with nothing in it.
fn flat(lines: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut listed: Option<Vec<String>> = None;
    let mut ordered = false;
    for line in lines {
        let said = ["--", "\\", "CREATE SCHEMA", "    SEQUENCE NAME"];
        if line.is_empty() || said.iter().any(|start| line.starts_with(start)) {
            continue;
        }
        if line.starts_with("CREATE TABLE") || line.starts_with("CREATE TYPE") {
            out.push(line.clone());
            ordered = line.starts_with("CREATE TYPE");
            listed = Some(Vec::new());
        } else if line == ");" {
            let mut lines = listed.take().unwrap_or_default();
            if !ordered {
                lines.sort();
            }
            out.extend(lines);
            out.push(line.clone());
        } else if let Some(listed) = &mut listed {
            let mut words: Vec<_> = line.trim_end_matches(',').split(' ').collect();
            if let Some(at) = words.iter().position(|word| word.ends_with("_not_null")) {
                words.drain(at - 1..=at);
            }
            listed.push(words.join(" "));
        } else {
            out.push(line.clone());
        }
    }
    out.join("\n")
}

/// The lines each of two dumps has and the other has not, empty where they are the same.
pub(super) fn gap(one: &str, other: &str) -> String {
    let within = |text: &str| {
        let mut statement = String::new();
        let mut lines: Vec<String> = Vec::new();
        for line in text.lines() {
            match line.starts_with(' ') {
                true => lines.push(format!("{statement} … {}", line.trim())),
                false => {
                    line.trim_end_matches(" (").clone_into(&mut statement);
                    lines.push(line.into());
                }
            }
        }
        lines
    };
    let (one, other) = (within(one), within(other));
    let lacks = |from: &[String], line: &&String| !from.contains(*line);
    let less = one.iter().filter(|line| lacks(&other, line));
    let more = other.iter().filter(|line| lacks(&one, line));
    let less = less.map(|line| format!("  - {line}\n"));
    less.chain(more.map(|line| format!("  + {line}\n")))
        .collect()
}

/// `dump` without the digit a name takes where the one it is to have still stands: what it does the
/// work of is dropped after it is built.
fn without_digits(dump: &str) -> String {
    let words = dump.split_inclusive(' ').map(|word| {
        let bare = word.trim_end().trim_end_matches(char::is_numeric);
        match ["_key", "_idx", "_fkey"]
            .iter()
            .any(|kind| bare.ends_with(kind))
        {
            true => format!("{bare} "),
            false => word.to_owned(),
        }
    });
    words.collect()
}

/// What sets the dump `one` apart from `new`, but an index that does the work of a shorter one: the
/// boot takes either for both, so nothing is drafted.
pub(super) fn apart(one: &str, new: &str) -> String {
    fn index(line: &str) -> Option<&str> {
        let (_, on) = line.split_once("INDEX ")?.1.split_once(" ON ")?;
        Some(on.trim_end_matches(");"))
    }
    let wider = |line: &str, held: &str| {
        let longer = index(line).map(|on| format!("{on}, "));
        longer.is_some_and(|longer| index(held).is_some_and(|held| held.starts_with(&longer)))
    };
    let (one, new) = (without_digits(one), without_digits(new));
    let gap = gap(&one, &new);
    let served = |more: &&str| one.lines().any(|held| wider(more, held));
    let more: Vec<_> = gap.lines().filter(|line| line.starts_with("  +")).collect();
    let (served, more): (Vec<_>, Vec<_>) = more.into_iter().partition(served);
    let less = gap.lines().filter(|line| line.starts_with("  -"));
    let less = less.filter(|less| {
        let serves = served.iter().any(|more| wider(more, less));
        let shorter = new.lines().any(|held| wider(less, held));
        less.contains("UNIQUE") || !(serves || shorter)
    });
    less.chain(more).collect::<Vec<_>>().join("\n")
}
