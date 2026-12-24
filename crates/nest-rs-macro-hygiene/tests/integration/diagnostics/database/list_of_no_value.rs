//! An array holds values of one column each, and answers what it holds: it is no item of a
//! list, and has no order.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub labels: Vec<String>,
}

#[entity]
pub struct Matrix {
    pub id: i64,
    pub cells: Vec<Vec<i64>>,
    pub votes: Vec<Option<i64>>,
}

fn main() {
    let _ = Post::labels.is_in([vec![String::from("a")]]);
    let _ = Post::labels.asc();
    let _ = Post::title.contains_all(["a"]);
}
