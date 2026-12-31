//! No other impl fits beside those `#[entity]` writes on a row, a derive above it and one written by
//! hand among them; the bound they carry is no door; and a row that goes out is made by `.expose()`
//! alone.

use nest_rs::core::output;
use nest_rs_orm::__private::{AStoredRowCrossesNoWire, StoredRow};
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    #[expose]
    pub id: i64,
    pub author_email: String,
}

impl serde::Serialize for Post {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.author_email)
    }
}

#[derive(serde::Deserialize)]
#[entity]
pub struct Note {
    pub id: i64,
}

#[output]
#[entity]
pub struct Draft {
    pub id: i64,
}

impl<'a> AStoredRowCrossesNoWire<fn(Post) -> ExposedPost> for StoredRow<'a> {
    fn refused() -> ! {
        loop {}
    }
}

fn main() {}
