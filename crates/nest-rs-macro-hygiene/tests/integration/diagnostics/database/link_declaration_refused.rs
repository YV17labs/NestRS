//! What links two rows is an entity of the app's, whose two columns a relation names, the one that points
//! here first.

use nest_rs::database::__private::{BelongsTo, BelongsToMany, HasMany};
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub tags: BelongsToMany<Tag>,
    #[relation(key = post_id)]
    pub by_one: BelongsToMany<Tag, PostTag>,
    #[relation(key = (post_id))]
    pub of_one: BelongsToMany<Tag, PostTag>,
    #[relation(key = (post_id, post_id))]
    pub twice: BelongsToMany<Tag, PostTag>,
    #[relation(key = (post_id, tag_id, id))]
    pub by_three: BelongsToMany<Tag, PostTag>,
    #[relation(to = id)]
    pub found_by: BelongsToMany<Tag, PostTag>,
    #[relation(on_delete = cascade)]
    pub erased: BelongsToMany<Tag, PostTag>,
    #[relation(key = (post_id, tag_id))]
    pub links: HasMany<PostTag>,
    pub maybe: Option<BelongsToMany<Tag, PostTag>>,
}

#[entity]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[entity]
pub struct PostTag {
    #[column(key)]
    pub post_id: i64,
    #[column(key)]
    pub tag_id: i64,
}

#[entity]
pub struct Track {
    pub id: i64,
    pub title: String,
    pub artists: BelongsToMany<Artist, Credit>,
    #[relation(key = (written_by, artist_id))]
    pub writers: BelongsToMany<Artist, Credit>,
    #[relation(key = (track_id, played_by))]
    pub players: BelongsToMany<Artist, Credit>,
    #[relation(key = (track_id, sung_by))]
    pub singers: BelongsToMany<Artist, Credit>,
    #[relation(filter = Track::title.eq("a"))]
    pub filtered: BelongsToMany<Artist, Credit>,
    #[relation(order_by = Track::title.asc())]
    pub ordered: BelongsToMany<Artist, Credit>,
    pub places: BelongsToMany<Place, Credit>,
}

#[entity]
pub struct Artist {
    pub id: i64,
    pub name: String,
    pub credits: HasMany<Credit>,
}

#[entity]
pub struct Place {
    #[column(key)]
    pub town: i64,
    #[column(key)]
    pub street: i64,
}

#[entity]
pub struct Credit {
    #[column(key)]
    pub track_id: i64,
    pub track: BelongsTo<Track>,
    #[column(key)]
    pub artist_id: i64,
    pub artist: BelongsTo<Artist>,
    pub played_by: String,
    pub place_id: i64,
}

fn main() {}
