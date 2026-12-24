//! A key the grammar does not take is refused with the ones it does, and what is written
//! beside it is still read. A flag given a value is told it takes none.

use nest_rs_orm_macros::entity;

#[entity(tabel = "posts")]
pub struct Post {
    pub id: i64,
    #[column(nmae = "ref")]
    pub reference: String,
}

#[entity(index, soft_delete)]
pub struct Country {
    #[column(uniqe, key)]
    pub code: String,
    #[column(name = "of")]
    #[column(names = "of")]
    pub capital: String,
}

/// Its key may stand in what the first refusal leaves unread.
#[entity]
pub struct Currency {
    #[column(name = iso code, key)]
    pub code: String,
}

/// A flag takes no value.
#[entity(soft_delete = "removed_at")]
pub struct Region {
    #[column(key = true)]
    pub code: String,
    #[column(name = "removed_at")]
    pub deleted_at: Option<nest_rs::database::__private::Timestamp>,
}

fn main() {}
