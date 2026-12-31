//! The people of a project: linked to it by rows of three shapes, and one to another.

use nest_rs_database::__private::{BelongsTo, BelongsToMany, Timestamp};
use nest_rs_orm_macros::entity;
use uuid::Uuid;

#[entity]
pub(crate) struct Project {
    pub(crate) id: i64,
    #[relation(filter = Membership::role.eq(1))]
    pub(crate) owners: BelongsToMany<Person, Membership>,
    #[relation(filter = Membership::role.eq(2))]
    pub(crate) guests: BelongsToMany<Person, Membership>,
    #[relation(filter = Membership::role.eq(2) & Membership::since.gt(0))]
    pub(crate) late: BelongsToMany<Person, Membership>,
    /// Held to no role.
    pub(crate) anyone: BelongsToMany<Person, Membership>,
    #[relation(filter = Membership::role.is_in([2]))]
    pub(crate) staff: BelongsToMany<Person, Membership>,
    #[relation(filter = Membership::role.eq(1) | Membership::role.eq(2))]
    pub(crate) either: BelongsToMany<Person, Membership>,
    pub(crate) seats: BelongsToMany<Person, Seat>,
}

#[entity]
pub(crate) struct Person {
    pub(crate) id: i64,
    pub(crate) name: String,
    #[relation(key = (follower_id, followed_id))]
    pub(crate) follows: BelongsToMany<Person, Follow>,
    #[relation(key = (followed_id, follower_id))]
    pub(crate) followers: BelongsToMany<Person, Follow>,
}

#[entity]
pub(crate) struct Membership {
    #[column(key)]
    pub(crate) project_id: i64,
    pub(crate) project: BelongsTo<Project>,
    #[column(key)]
    pub(crate) person_id: i64,
    pub(crate) person: BelongsTo<Person>,
    #[column(key)]
    pub(crate) role: i64,
    #[column(default)]
    pub(crate) since: i64,
}

#[entity]
pub(crate) struct Follow {
    #[column(key)]
    pub(crate) follower_id: i64,
    #[relation(key = follower_id)]
    pub(crate) follower: BelongsTo<Person>,
    #[column(key)]
    pub(crate) followed_id: i64,
    #[relation(key = followed_id)]
    pub(crate) followed: BelongsTo<Person>,
}

/// Keyed by a column of its own, its pair unique beside it among the live ones.
#[entity(unique(project_id, person_id))]
pub(crate) struct Seat {
    pub(crate) id: Uuid,
    pub(crate) project_id: i64,
    pub(crate) project: BelongsTo<Project>,
    pub(crate) person_id: i64,
    pub(crate) person: BelongsTo<Person>,
    #[column(default = 1)]
    pub(crate) rank: i64,
    pub(crate) deleted_at: Option<Timestamp>,
}

/// Its tables, two projects and six people.
pub(crate) const PROJECTS: &str = "\
    CREATE TABLE project (id bigint PRIMARY KEY); CREATE TABLE person (id bigint PRIMARY KEY, name text NOT NULL); \
    CREATE TABLE membership (project_id bigint REFERENCES project, person_id bigint REFERENCES person, role bigint, since bigint NOT NULL DEFAULT 0, \
        PRIMARY KEY (project_id, person_id, role)); \
    CREATE TABLE follow (follower_id bigint REFERENCES person, followed_id bigint REFERENCES person, PRIMARY KEY (follower_id, followed_id)); \
    CREATE TABLE seat (id uuid PRIMARY KEY, project_id bigint NOT NULL REFERENCES project, person_id bigint NOT NULL REFERENCES person, \
        rank bigint NOT NULL, deleted_at timestamptz); \
    CREATE UNIQUE INDEX seat_pair ON seat (project_id, person_id) WHERE deleted_at IS NULL; \
    INSERT INTO project VALUES (1), (2); INSERT INTO person SELECT n, 'p' || n FROM generate_series(1, 6) n;";
