//! `when` narrows the rows an entity's rule reaches; a capability has no rows, so
//! the call is refused saying so.

use nest_rs::authz::{AbilityBuilder, Action, capability};

#[capability]
pub struct Exporting;

fn main() {
    let mut ab = AbilityBuilder::new();
    ab.can(Action::Manage, Exporting).when(|_| unreachable!());
}
