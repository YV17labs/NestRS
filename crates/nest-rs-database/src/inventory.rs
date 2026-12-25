//! The entities linked into the binary, those of the modules an app imports, and the relations
//! that point to each.

use nest_rs_core::__private::ModuleFolders;
use nest_rs_core::{Container, UngatedDiscoveryError};

use crate::entity::EntityInfo;
use crate::relation::RelationInfo;
use crate::sql::quoted;
use crate::target::ORM;

/// Link-time entry `#[entity]` submits: an app linking a module it does not import is not
/// held to its tables.
pub struct LinkedEntity(pub fn() -> &'static EntityInfo);

nest_rs_core::inventory::collect!(LinkedEntity);

/// The entities of the modules `container`'s app imports, by name. One that no module's
/// folder holds is said at `warn`: nothing tells whose it is.
pub(crate) fn imported_entities(
    container: &Container,
) -> Result<Vec<&'static EntityInfo>, UngatedDiscoveryError> {
    let folders = ModuleFolders::of(container, "#[entity]")?;
    let (mut imported, mut of_none) = (Vec::new(), Vec::new());
    for LinkedEntity(info) in nest_rs_core::inventory::iter::<LinkedEntity>() {
        let entity = info();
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
    imported.sort_unstable_by_key(|entity| (entity.name, entity.origin));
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

/// The relations through which a row may point to one of `entity`'s table, each key once, beside
/// the entity it is one of. They are every linked entity's, whichever modules the app imports: their
/// rows stand in its database all the same.
pub fn pointing_to(entity: &EntityInfo) -> Vec<(&'static EntityInfo, &'static RelationInfo)> {
    let mut pointing: Vec<(&EntityInfo, &RelationInfo)> = Vec::new();
    for LinkedEntity(info) in nest_rs_core::inventory::iter::<LinkedEntity>() {
        let from = info();
        for relation in from.relations {
            let key = |of: &EntityInfo, relation: &RelationInfo| of.columns[relation.key].name;
            let known = pointing
                .iter()
                .any(|(of, by)| of.table == from.table && key(of, by) == key(from, relation));
            if (relation.target)().table == entity.table && !known {
                pointing.push((from, relation));
            }
        }
    }
    pointing
}
