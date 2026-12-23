//! `fields` narrows the columns an entity's grant reaches; a capability has none,
//! so the call is refused saying so.

use nest_rs::authz::{AbilityBuilder, Action, capability};

#[capability]
pub struct Exporting;

fn main() {
    let mut ab = AbilityBuilder::new();
    ab.can(Action::Manage, Exporting).fields(Vec::new());
}
