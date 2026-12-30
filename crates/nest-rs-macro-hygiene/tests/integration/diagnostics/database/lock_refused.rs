//! A lock says once what becomes of a row another transaction holds, and holds rows alone: neither
//! what they add up to nor the pieces of a walk.

use nest_rs::authz::Read;
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Export {
    pub id: i64,
    pub owner_id: i64,
}

fn refused() {
    let exports = || Repo::<Export>::scoped(Read).filter(Export::owner_id.eq(7));
    exports().for_update().skip_locked().no_wait();
    exports().for_share().no_wait().skip_locked();
    exports().for_update().count();
    exports().for_update().aggregate(Export::id.max());
    exports().for_update().group_by(Export::owner_id);
    exports().for_update().chunks(500);
    exports().count().for_update();
    exports().group_by(Export::owner_id).for_update();
    exports().chunks(500).for_update();
}

fn main() {}
