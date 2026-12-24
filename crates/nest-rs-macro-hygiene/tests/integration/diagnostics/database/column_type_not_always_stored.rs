//! What a type of the app's holds is stored whatever its value, and a `Uuid` is read into it.

use nest_rs_orm_macros::column_type;
use sea_orm::entity::prelude::Uuid;

#[column_type(i64)]
pub struct Votes(u64);

impl TryFrom<i64> for Votes {
    type Error = &'static str;

    fn try_from(votes: i64) -> Result<Self, Self::Error> {
        u64::try_from(votes).map(Self).map_err(|_| "fewer than none")
    }
}

/// It converts neither way.
#[derive(Clone, Debug)]
pub struct Ulid(u128);

#[column_type(Uuid)]
pub struct PostId(Ulid);

fn main() {}
