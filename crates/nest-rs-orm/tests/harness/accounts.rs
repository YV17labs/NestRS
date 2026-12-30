//! The accounts of two orgs, which two entities read, each by a key of its own, and what points to
//! them by the one or the other.

use nest_rs_database::__private::{BelongsTo, HasMany, Timestamp};
use nest_rs_orm_macros::entity;

#[entity]
pub(crate) struct Region {
    pub(crate) id: i64,
    pub(crate) deleted_at: Option<Timestamp>,
}

#[entity]
pub(crate) struct Account {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    #[column(unique)]
    pub(crate) external_id: i64,
    pub(crate) region_id: i64,
    pub(crate) region: BelongsTo<Region>,
    pub(crate) deleted_at: Option<Timestamp>,
    pub(crate) sessions: HasMany<Session>,
    #[relation(key = external_id, to = external_id)]
    pub(crate) badges: HasMany<Badge>,
}

/// The same rows, by the id another system gives them.
#[entity(table = "account")]
pub(crate) struct ExternalAccount {
    #[column(key)]
    pub(crate) external_id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) deleted_at: Option<Timestamp>,
    #[relation(key = external_id)]
    pub(crate) badges: HasMany<Badge>,
}

#[entity]
pub(crate) struct Session {
    pub(crate) id: i64,
    pub(crate) account_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) account: BelongsTo<Account>,
    pub(crate) deleted_at: Option<Timestamp>,
}

#[entity]
pub(crate) struct Badge {
    pub(crate) id: i64,
    pub(crate) external_id: i64,
    #[relation(key = external_id, on_delete = cascade)]
    pub(crate) account: BelongsTo<ExternalAccount>,
    pub(crate) deleted_at: Option<Timestamp>,
}

#[entity]
pub(crate) struct Device {
    pub(crate) id: i64,
    pub(crate) account_id: Option<i64>,
    #[relation(on_delete = set_null)]
    pub(crate) account: BelongsTo<Account>,
}

#[entity]
pub(crate) struct Invoice {
    pub(crate) id: i64,
    pub(crate) account_id: i64,
    pub(crate) account: BelongsTo<Account>,
}

/// What points to an account of org 1 is numbered under 20, and to the one of org 2 past it: the
/// id one of the two goes by is what another system calls the other.
pub(crate) const ACCOUNTS: &str = "\
CREATE TABLE region (id bigint PRIMARY KEY, deleted_at timestamptz);
CREATE TABLE account (
    id bigint PRIMARY KEY, org_id bigint NOT NULL, external_id bigint NOT NULL UNIQUE,
    region_id bigint NOT NULL REFERENCES region, deleted_at timestamptz);
CREATE TABLE session (
    id bigint PRIMARY KEY, account_id bigint NOT NULL REFERENCES account ON DELETE CASCADE,
    deleted_at timestamptz);
CREATE TABLE badge (
    id bigint PRIMARY KEY, deleted_at timestamptz,
    external_id bigint NOT NULL REFERENCES account (external_id) ON DELETE CASCADE);
CREATE TABLE device (
    id bigint PRIMARY KEY, account_id bigint REFERENCES account ON DELETE SET NULL);
CREATE TABLE invoice (id bigint PRIMARY KEY, account_id bigint NOT NULL REFERENCES account);
INSERT INTO region VALUES (5);
INSERT INTO account VALUES (1, 1, 2, 5), (2, 2, 1, 5), (3, 1, 4, 5);
INSERT INTO session VALUES (10, 1), (20, 2);
INSERT INTO badge VALUES (11, NULL, 2), (21, NULL, 1);
INSERT INTO device VALUES (12, 1), (22, 2);
INSERT INTO invoice VALUES (13, 3), (23, 2)";
