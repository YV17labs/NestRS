//! One ordered list of columns has one index, said on the column when it is alone, and
//! every name of a list is a column.

use nest_rs_orm_macros::entity;

#[entity(
    unique(slug),
    index(slg, org_id),
    unique(slug, slug),
    unique(org_id, slug),
    index(org_id, slug),
    index(org_id, author_id),
    unique(org_id, author_id),
    index,
    index()
)]
pub struct Post {
    #[column(index)]
    pub id: i64,
    pub org_id: i64,
    #[column(unique, index)]
    pub slug: String,
    #[column(index)]
    pub author_id: i64,
    pub author: BelongsTo<User>,
}

fn main() {}
