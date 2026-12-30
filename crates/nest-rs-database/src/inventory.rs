//! The entities linked into the binary, those of the modules an app imports, and the relations
//! that point to each.

use nest_rs_core::__private::ModuleFolders;
use nest_rs_core::{Container, UngatedDiscoveryError};

use crate::column_name::ColumnName;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::relation_info::RelationInfo;
use crate::sql::quoted;
use crate::table;
use crate::target::ORM;

/// Link-time entry `#[entity]` submits: an app linking a module it does not import is not
/// held to its tables.
pub struct LinkedEntity(pub fn() -> &'static EntityInfo);

nest_rs_core::inventory::collect!(LinkedEntity);

/// Every entity linked into the binary, by name.
pub fn linked_entities() -> Vec<&'static EntityInfo> {
    let linked = nest_rs_core::inventory::iter::<LinkedEntity>();
    let mut linked: Vec<_> = linked.map(|LinkedEntity(info)| info()).collect();
    linked.sort_unstable_by_key(|entity| (entity.name, entity.origin));
    linked
}

/// The entities of the modules `container`'s app imports, by name. One that no module's
/// folder holds is said at `warn`: nothing tells whose it is.
pub(crate) fn imported_entities(
    container: &Container,
) -> Result<Vec<&'static EntityInfo>, UngatedDiscoveryError> {
    let folders = ModuleFolders::of(container, "#[entity]")?;
    let (mut imported, mut of_none) = (Vec::new(), Vec::new());
    for entity in linked_entities() {
        match folders.imports(entity.origin) {
            Some(true) => imported.push(entity),
            Some(false) => {}
            None => of_none.push(format!("{}::{}", entity.origin, entity.name)),
        }
    }
    if !of_none.is_empty() {
        of_none.sort_unstable();
        let origins = of_none.join(", ");
        tracing::warn!(target: ORM, origins, "entities in no module's folder are not compared");
    }
    Ok(imported)
}

/// The entity linked whose table `text`, a part of a statement, starts by naming.
pub(crate) fn standing_in(text: &str) -> Option<&'static EntityInfo> {
    let mut linked =
        nest_rs_core::inventory::iter::<LinkedEntity>().map(|LinkedEntity(info)| info());
    linked.find(|entity| {
        let past = text.strip_prefix(&quoted(&entity.table.to_string()));
        past.is_some_and(|past| past.starts_with(' '))
    })
}

/// A relation, and the entity it is one of.
pub type Pointer = (&'static EntityInfo, &'static RelationInfo);

/// The relations of every linked entity that `kept` keeps, each key once: a table's rows are the
/// same whichever of its entities reads them. An app need not import their modules: their rows stand
/// in its database all the same.
fn relations(kept: impl Fn(Pointer) -> bool) -> Vec<Pointer> {
    let key = |(of, by): Pointer| of.columns[by.key].name;
    let mut relations: Vec<Pointer> = Vec::new();
    for LinkedEntity(info) in nest_rs_core::inventory::iter::<LinkedEntity>() {
        let from = info();
        for relation in from.relations {
            let one = (from, relation);
            let known = relations
                .iter()
                .any(|known| known.0.table == from.table && key(*known) == key(one));
            if !known && kept(one) {
                relations.push(one);
            }
        }
    }
    relations
}

/// The columns of `entity` through which one of its rows may point to another, by their places, each
/// with the relation it is the key of: its own, else the one another entity of its table says.
pub(crate) fn keys(entity: &'static EntityInfo) -> Vec<(usize, Pointer)> {
    let linked = nest_rs_core::inventory::iter::<LinkedEntity>().map(|LinkedEntity(info)| info());
    let mut others: Vec<_> = linked.filter(|other| other.table == entity.table).collect();
    others.sort_unstable_by_key(|other| (other.name, other.origin));
    others.insert(0, entity);
    let of = |(place, column): (usize, &ColumnInfo)| {
        let said = |from: &&'static EntityInfo| {
            let mut relations = from.relations.iter();
            let by = relations.find(|by| from.columns[by.key].name == column.name)?;
            Some((*from, by))
        };
        Some((place, others.iter().find_map(said)?))
    };
    entity.columns.iter().enumerate().filter_map(of).collect()
}

/// The columns by which a row of `entity` may point to another of its own table, each beside the one
/// that other is found by.
pub fn pointing_within(entity: &'static EntityInfo) -> Vec<(ColumnName, ColumnName)> {
    let own = |(_, (_, by)): &&(usize, Pointer)| (by.target)().table == entity.table;
    let own = table::keys(entity).iter().filter(own);
    own.map(|(place, (_, by))| (entity.columns[*place].name, by.found_by().name))
        .collect()
}

/// A column of a table, and the relations through which a row may point to one of it by that column.
pub type Pointed = (&'static ColumnInfo, Vec<Pointer>);

/// The columns by which a row may point to one of `entity`'s table, each once: another entity of it
/// may have another key.
pub fn pointing_to(entity: &EntityInfo) -> Vec<Pointed> {
    let mut pointed: Vec<Pointed> = Vec::new();
    for pointer in relations(|(_, relation)| (relation.target)().table == entity.table) {
        let column = pointer.1.found_by();
        match pointed.iter_mut().find(|(by, _)| by.name == column.name) {
            Some((_, pointers)) => pointers.push(pointer),
            None => pointed.push((column, vec![pointer])),
        }
    }
    pointed
}

/// A relation to an entity whose deleted rows stay, the entity it is one of, and the column of its
/// table that says since when one is deleted.
pub type Over = (Pointer, ColumnName);

/// The relations by which a row of `entity`'s table may point to a deleted one.
pub fn over(entity: &EntityInfo) -> Vec<Over> {
    let deleted = |relation: &RelationInfo| {
        let target = (relation.target)();
        Some(target.columns[target.deleted_at?].name)
    };
    let own = relations(|(from, by)| from.table == entity.table && deleted(by).is_some());
    let own = own.into_iter();
    own.filter_map(|pointer| Some((pointer, deleted(pointer.1)?)))
        .collect()
}
