//! The entities linked into the binary, and those of the modules an app imports.

use nest_rs_core::__private::ModuleFolders;
use nest_rs_core::{Container, UngatedDiscoveryError};

use crate::entity::EntityInfo;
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
