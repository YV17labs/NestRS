//! [`TableShape`] — what a table is made of, as its entity says it and as the database holds
//! it.

use std::fmt;

use serde::Deserialize;

use crate::column_size::ColumnSize;
use crate::entity::EntityInfo;
use crate::sql::quoted;

/// A table, made of names and of what holds between them: no text of a default or of a check
/// is in it, nor any value.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TableShape {
    /// Its name, after its schema's where the database says it.
    pub name: String,
    /// Whether it is no table: a view, or a foreign table.
    pub view: bool,
    /// Its columns, in their order.
    pub columns: Vec<ColumnShape>,
    /// Its indexes, its key's among them.
    pub indexes: Vec<IndexShape>,
    /// What its columns point to.
    pub foreign_keys: Vec<ForeignKeyShape>,
    /// Each way of writing it the app's role is denied: `INSERT`.
    pub denied: Vec<String>,
}

/// One column.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ColumnShape {
    /// Its name.
    pub name: String,
    /// The word for its type, then each other a field may read it by.
    pub sql: Vec<String>,
    /// How much it holds at most, of a text or a number that is bounded.
    pub size: Option<ColumnSize>,
    /// The labels of its type, where it is one of labels.
    pub labels: Vec<String>,
    /// Whether one of its rows may hold a null.
    pub nullable: bool,
    /// Whether it refuses a null written now, which rows older than its constraint may hold.
    pub required: bool,
    /// Whether the database computes it, and takes no value in its place.
    pub generated: bool,
    /// Whether its table keeps it, rather than computes it as it is read.
    pub stored: bool,
    /// Whether the database fills it where a row is written without it.
    pub filled: bool,
    /// Whether its table has a default for it; of an entity's, whether no insert is given it.
    pub defaulted: bool,
    /// Whether the app's role reads it.
    pub readable: bool,
}

/// One index.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct IndexShape {
    /// Its name, where the database says it.
    pub name: Option<String>,
    /// Its columns, in its order: `None` stands for an expression.
    pub columns: Vec<Option<String>>,
    /// Whether no two of its rows hold the same values.
    pub unique: bool,
    /// The column that is null on each of its rows, where they are the live ones alone.
    pub live: Option<String>,
}

/// One foreign key.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ForeignKeyShape {
    /// Its name, where the database says it.
    pub name: Option<String>,
    /// Each of its columns, beside the one it points to.
    pub columns: Vec<(String, String)>,
    /// Each word for the table it points to.
    pub tables: Vec<String>,
    /// What deleting the row it points to does: `set null`.
    pub on_delete: String,
}

/// What `entity` says of its table: its key is an index, and so is each relation's.
impl From<&EntityInfo> for TableShape {
    fn from(entity: &EntityInfo) -> Self {
        let name = |place: usize| entity.columns[place].name.to_string();
        let index = |places: &[usize], unique, live: Option<usize>| IndexShape {
            name: None,
            columns: places.iter().map(|place| Some(name(*place))).collect(),
            unique,
            live: live.map(name),
        };
        let key = [index(entity.key, true, None)];
        let said = entity.indexes.iter().map(|said| {
            let live = entity.deleted_at.filter(|_| said.unique);
            index(said.columns, said.unique, live)
        });
        let keys = entity
            .relations
            .iter()
            .map(|by| index(&[by.key], false, None));
        let columns = entity.columns.iter().map(|column| ColumnShape {
            name: column.name.to_string(),
            sql: vec![column.sql.to_string()],
            size: column.size,
            labels: column.sql.labels(),
            nullable: column.nullable,
            required: !column.nullable,
            generated: column.generated,
            stored: column.stored,
            filled: column.filled,
            defaulted: !column.given,
            readable: true,
        });
        let foreign_keys = entity.relations.iter().map(|by| ForeignKeyShape {
            name: None,
            columns: vec![(name(by.key), by.found_by().name.to_string())],
            tables: vec![(by.target)().table.to_string()],
            on_delete: by.on_delete.to_string(),
        });
        Self {
            name: entity.table.to_string(),
            view: false,
            columns: columns.collect(),
            indexes: key.into_iter().chain(said).chain(keys).collect(),
            foreign_keys: foreign_keys.collect(),
            denied: Vec::new(),
        }
    }
}

/// As its statement would say it: `unique index on (slug) where deleted_at is null`.
impl fmt::Display for IndexShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unique = if self.unique { "unique " } else { "" };
        let columns: Vec<_> = self.columns.iter().flatten().map(String::as_str).collect();
        write!(f, "{unique}index on ({})", columns.join(", "))?;
        let live = self.live.iter();
        live.into_iter()
            .try_for_each(|live| write!(f, " where {live} is null"))
    }
}

/// As its statement would say it: `foreign key to "user" (id) on delete cascade`.
impl fmt::Display for ForeignKeyShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let to: Vec<_> = self.columns.iter().map(|(_, to)| to.as_str()).collect();
        let (table, to) = (quoted(&self.tables[0]), to.join(", "));
        write!(
            f,
            "foreign key to {table} ({to}) on delete {}",
            self.on_delete
        )
    }
}
