CREATE TABLE shop (
    id uuid DEFAULT … PRIMARY KEY, -- to write: the default of Shop.id, in place of the …
    label text GENERATED ALWAYS AS (…) STORED NOT NULL, -- to write: what Shop.label is computed from, in place of the …
    last_order_id uuid
);
CREATE INDEX shop_last_order_id_idx ON shop (last_order_id);

CREATE SCHEMA billing;

CREATE TYPE billing.order_state AS ENUM ('it''s new', 'paid');

CREATE TABLE billing."order" (
    id uuid PRIMARY KEY,
    shop_id uuid NOT NULL REFERENCES shop (id) ON DELETE RESTRICT,
    number integer NOT NULL,
    state billing.order_state NOT NULL,
    past billing.order_state[] NOT NULL,
    note text NOT NULL DEFAULT E'it''s a \\ note',
    "Total" bigint NOT NULL DEFAULT -1,
    parent_id uuid REFERENCES billing."order" (id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX order_shop_id_number_key ON billing."order" (shop_id, number);
CREATE INDEX order_shop_id_state_idx ON billing."order" (shop_id, state);
CREATE INDEX order_parent_id_idx ON billing."order" (parent_id);

CREATE TABLE measurements_of_every_sensor_in_every_warehouse_of_the_company (
    warehouse integer NOT NULL,
    sensor integer NOT NULL,
    taken_at timestamptz NOT NULL,
    taken_by uuid NOT NULL,
    shop_id uuid NOT NULL CONSTRAINT measurements_of_every_sensor_in_every_warehouse_of_the_908042cc REFERENCES shop (id) ON DELETE RESTRICT,
    CONSTRAINT measurements_of_every_sensor_in_every_warehouse_of_the_9d1fadfa PRIMARY KEY (warehouse, sensor)
);
CREATE INDEX measurements_of_every_sensor_in_every_warehouse_of_the_8da6d86b ON measurements_of_every_sensor_in_every_warehouse_of_the_company (taken_at);
CREATE INDEX measurements_of_every_sensor_in_every_warehouse_of_the_b8be014f ON measurements_of_every_sensor_in_every_warehouse_of_the_company (taken_by);
CREATE INDEX measurements_of_every_sensor_in_every_warehouse_of_the_d8263536 ON measurements_of_every_sensor_in_every_warehouse_of_the_company (shop_id);

ALTER TABLE shop ADD CONSTRAINT shop_last_order_id_fkey FOREIGN KEY (last_order_id) REFERENCES billing."order" (id) ON DELETE SET NULL;

-- down
ALTER TABLE shop DROP CONSTRAINT shop_last_order_id_fkey;

DROP TABLE measurements_of_every_sensor_in_every_warehouse_of_the_company;

DROP TABLE billing."order";

DROP TYPE billing.order_state;

DROP SCHEMA billing;

DROP TABLE shop;
