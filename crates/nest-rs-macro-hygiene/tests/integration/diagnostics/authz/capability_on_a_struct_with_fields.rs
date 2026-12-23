//! A capability names a class and holds nothing: a rule grants it whole, and an
//! entity is what has rows a rule narrows.

use nest_rs::authz::capability;

#[capability]
pub struct Exporting {
    pub org: u32,
}

fn main() {}
