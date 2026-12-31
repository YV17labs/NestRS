//! [`RelationInfo`] and [`InverseInfo`] — a relation, as its entity says it.

use crate::column_name::ColumnName;
use crate::declared::Declared;
use crate::engine_error::{EngineError, ErrorClass, Names};
use crate::entity::{ColumnInfo, EntityInfo};
use crate::on_delete::OnDelete;

/// What an entity says of one relation to the row it points to.
#[derive(Debug)]
pub struct RelationInfo {
    /// Its field.
    pub name: &'static str,
    /// The place of its key among the entity's columns.
    pub key: usize,
    /// What it points to: asked for, since two entities may point to each other.
    pub target: fn() -> &'static EntityInfo,
    /// The column of it that its key finds, where that is not its key.
    pub to: Option<ColumnName>,
    /// What deleting the row it points to does.
    pub on_delete: OnDelete,
}

/// What an entity says of the rows of another that point to one of its own.
#[derive(Debug)]
pub struct InverseInfo {
    /// Its field.
    pub name: &'static str,
    /// The entity that points here.
    pub target: fn() -> &'static EntityInfo,
    /// The column of it that does.
    pub key: ColumnName,
    /// The place of the column it points to among the entity's columns.
    pub to: usize,
    /// Whether one row does at most, no order saying which.
    pub one: bool,
    /// What each of them points to beside, where they link rows of it to one of this.
    pub link: Option<LinkInfo>,
    /// What it asks of them more.
    pub declared: fn() -> Option<&'static Declared>,
}

/// What a link to a row points to beside it.
#[derive(Debug)]
pub struct LinkInfo {
    /// The column it does by.
    pub key: ColumnName,
    /// The entity it is one of.
    pub target: fn() -> &'static EntityInfo,
}

impl RelationInfo {
    /// The column of the row it points to that its key finds.
    pub fn found_by(&self) -> &'static ColumnInfo {
        let target = (self.target)();
        let to = |to: ColumnName| target.columns.iter().find(|column| column.name == to);
        let found = self.to.and_then(to);
        found.unwrap_or(&target.columns[target.key[0]])
    }

    /// That a live row of `from`, the entity it is one of, points to one being deleted.
    pub fn held(&self, from: &EntityInfo) -> EngineError {
        let (table, key) = (&from.table, from.columns[self.key].name);
        let said = format!("a row of `{table}` points to it by `{key}`: delete that one first");
        self.broken(from, said)
    }

    /// That a row of `from` given back points to one that is deleted.
    pub fn dangling(&self, from: &EntityInfo) -> EngineError {
        let (table, key) = (&(self.target)().table, from.columns[self.key].name);
        let said = format!(
            "a row given back points by `{key}` to a deleted one of `{table}`: \
                            restore that one first"
        );
        self.broken(from, said)
    }

    /// That a write gives a row of `from` a key no live one is found by.
    pub fn missing(&self, from: &EntityInfo) -> EngineError {
        let (table, key) = (&(self.target)().table, from.columns[self.key].name);
        self.broken(from, format!("`{key}` points to no live row of `{table}`"))
    }

    fn broken(&self, from: &EntityInfo, said: String) -> EngineError {
        EngineError::met(ErrorClass::ForeignKeyViolation, said).naming(Names {
            constraint: None,
            table: Some(from.table.to_string().into()),
            column: Some(from.columns[self.key].name.to_string().into()),
        })
    }
}
