//! `.expose()` on what exposes nothing says so, on a row lent, on a list of either, and on anything
//! that is no row.

use nest_rs_orm::__private::Expose;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    #[expose]
    pub id: i64,
}

#[entity]
pub struct Audit {
    pub id: i64,
}

fn exposed(posts: Vec<Post>, audit: Audit, audits: Vec<Audit>) {
    let _ = posts.first().expose();
    let _ = (&posts[0]).expose();
    let _ = audit.expose();
    let _ = audits.expose();
    let _ = 7.expose();
}

fn main() {}
