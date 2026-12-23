//! `#[capability]` takes no argument: a capability is named by its type.

use nest_rs::authz::capability;

#[capability(name = "exporting")]
pub struct Exporting;

fn main() {}
