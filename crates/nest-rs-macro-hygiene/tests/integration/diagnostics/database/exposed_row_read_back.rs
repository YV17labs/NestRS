//! A row that goes out is read back by nothing: a body would say what no judgement did.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    #[expose]
    pub id: i64,
}

fn main() {
    let _ = serde_json::from_str::<ExposedPost>("{}");
}
