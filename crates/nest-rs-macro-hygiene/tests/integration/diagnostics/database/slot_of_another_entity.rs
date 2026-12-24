//! A slot holds a column of its select's entity, a value a column could hold, or a list of them.

use nest_rs::database::__private::Select;
use nest_rs_orm_macros::{condition, entity};

#[entity]
pub struct Post {
    pub id: i64,
}

#[entity]
pub struct Comment {
    pub id: i64,
}

fn main() {
    let _ = Select::<Post>::unscoped().filter(condition!("{Comment::id} > 1"));
    let _ = condition!("{Post::id} = {Comment::id}");
    let _ = Select::<Post>::unscoped().filter(condition!("now() > {1_u64}"));
    let _ = condition!("{Post::id} = ANY({[1_i64, 2]})");
}
