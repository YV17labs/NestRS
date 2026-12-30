//! The sales of two orgs, a column of each type the database adds up or tells the least of.

use std::net::IpAddr;

use nest_rs_database::__private::{BelongsTo, Date, Decimal, LocalDateTime, Time, Timestamp};
use nest_rs_orm_macros::{column_enum, column_type, entity};
use uuid::Uuid;

#[column_type(i64)]
#[derive(PartialEq)]
pub(crate) struct Grams(pub(crate) i64);

impl TryFrom<i64> for Grams {
    type Error = &'static str;

    fn try_from(held: i64) -> Result<Self, Self::Error> {
        match held {
            0.. => Ok(Self(held)),
            _ => Err("nothing weighs less than nothing"),
        }
    }
}

#[column_enum(type = "stage")]
pub(crate) enum Stage {
    Packed,
    Sent,
}

#[entity]
pub(crate) struct Shop {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
}

#[entity]
pub(crate) struct Sale {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) shop_id: Option<i64>,
    pub(crate) shop: BelongsTo<Shop>,
    pub(crate) stage: Stage,
    pub(crate) tiny: i8,
    pub(crate) small: i16,
    pub(crate) medium: i32,
    pub(crate) big: i64,
    pub(crate) near: f32,
    pub(crate) exact: f64,
    pub(crate) price: Decimal,
    pub(crate) refund: Option<Decimal>,
    pub(crate) weight: Grams,
    pub(crate) note: String,
    pub(crate) host: IpAddr,
    pub(crate) day: Date,
    pub(crate) hour: Time,
    pub(crate) local: LocalDateTime,
    pub(crate) sold_at: Timestamp,
    pub(crate) bytes: Vec<u8>,
    pub(crate) paid: bool,
    pub(crate) token: Uuid,
    pub(crate) deleted_at: Option<Timestamp>,
}

/// Four sales of org 1, whose numbers are their id's; 5, deleted; and two of org 2, each number of
/// which is none.
pub(crate) const SALES: &str = "\
CREATE TYPE stage AS ENUM ('packed', 'sent');
CREATE TABLE shop (id bigint PRIMARY KEY, org_id bigint NOT NULL);
CREATE TABLE sale (
    id bigint PRIMARY KEY, org_id bigint NOT NULL, shop_id bigint REFERENCES shop,
    stage stage NOT NULL, tiny int2 NOT NULL, small int2 NOT NULL, medium int4 NOT NULL,
    big int8 NOT NULL, near float4 NOT NULL, exact float8 NOT NULL, price numeric NOT NULL,
    refund numeric, weight int8 NOT NULL, note text NOT NULL, host inet NOT NULL,
    day date NOT NULL, hour time NOT NULL, local timestamp NOT NULL,
    sold_at timestamptz NOT NULL, bytes bytea NOT NULL, paid boolean NOT NULL,
    token uuid NOT NULL, deleted_at timestamptz);
INSERT INTO shop VALUES (1, 1), (2, 1), (3, 2);
INSERT INTO sale
SELECT id, org, shop, stage::stage, n, n * 10, n * 100, n * 1000, n * 0.5, n * 0.25, n * 1.5,
    CASE WHEN n % 2 = 0 THEN n END, n, chr(96 + id), ('10.0.0.' || id)::inet,
    date '2026-01-01' + id, time '10:00' + id * interval '1 minute',
    timestamp '2026-01-01 10:00' + id * interval '1 day',
    -- 23:30 there is the next day in Paris.
    timestamptz '2026-01-01T23:30:00Z' + (id / 3) * interval '1 day',
    decode(lpad(to_hex(id), 2, '0'), 'hex'), id % 2 = 0,
    ('00000000-0000-0000-0000-00000000000' || id)::uuid, deleted
FROM (VALUES
    (1, 1, 1, 'packed', 1, NULL::timestamptz), (2, 1, 1, 'sent', 2, NULL),
    (3, 1, 2, 'sent', 3, NULL), (4, 1, NULL, 'sent', 4, NULL),
    (5, 1, 1, 'packed', 0, now()), (6, 2, 3, 'packed', 0, NULL), (7, 2, 3, 'sent', 0, NULL)
) sold (id, org, shop, stage, n, deleted);
ANALYZE sale; ANALYZE shop;";
