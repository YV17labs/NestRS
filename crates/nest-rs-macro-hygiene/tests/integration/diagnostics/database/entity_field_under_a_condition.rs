//! A table has the same columns in every build, so no field carries a condition.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Org {
    pub id: i64,
    #[cfg(windows)]
    pub plan: Option<String>,
    pub owner_id: i64,
    #[cfg(windows)]
    pub owner: BelongsTo<User>,
    #[cfg_attr(windows, column(name = "ref"))]
    pub reference: String,
    #[cfg_attr(windows, doc = "What it is called.")]
    pub name: String,
}

fn main() {}
