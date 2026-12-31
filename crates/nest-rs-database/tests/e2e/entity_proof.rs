//! Covers `src/entity_proof.rs`, and `src/inventory.rs` with it: an app starts on a database
//! that holds what its entities say, and on no other.

use std::time::Duration;

use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    DatabaseConfig, DatabasePool, DirectDialer, MIGRATION_LOCK, Statement,
};
use nest_rs_testing::{EphemeralDatabase, LogCapture, wait_for};
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Executor as _};

use crate::harness::{LONG, REFUSED, boot, empty, execute, holding, refused};

const COMPARED: &str = "entities compared with their tables";
const DIFFERS: &str = "an entity and its table differ";
const AGAIN: &str = "reading the tables again";
const WAITING: &str = "waiting for the running migration";

/// The app of this suite.
#[expect(dead_code, reason = "what its entities declare is read, never a row")]
mod blog {
    use nest_rs_core::module;
    use nest_rs_database::__private::{BelongsTo, DatabaseModule, Timestamp};
    use nest_rs_orm_macros::{column_enum, entity};
    use uuid::Uuid;

    #[module(imports = [DatabaseModule])]
    pub(super) struct BlogModule;

    #[column_enum(type = "post_status")]
    pub(super) enum Status {
        Draft,
        Published,
    }

    #[column_enum(type = "billing.currency")]
    pub(super) enum Currency {
        Eur,
    }

    #[entity]
    pub(super) struct User {
        id: Uuid,
        #[column(unique, length = 200)]
        email: String,
        deleted_at: Option<Timestamp>,
    }

    #[entity(unique(org_id, slug), index(org_id, created_at))]
    pub(super) struct Post {
        id: Uuid,
        org_id: Uuid,
        title: String,
        slug: String,
        status: Status,
        votes: i32,
        currency: Currency,
        lang: Option<String>,
        author_id: Uuid,
        #[relation(on_delete = cascade)]
        author: BelongsTo<User>,
        created_at: Timestamp,
        deleted_at: Option<Timestamp>,
    }

    #[entity(table = "billing.invoice")]
    pub(super) struct Invoice {
        #[column(key, generated)]
        number: i64,
        #[column(name = "ref", unique)]
        reference: String,
        #[column(generated)]
        letters: i32,
        #[column(generated = virtual)]
        first: Option<String>,
    }
}

/// An app whose every column says no default of its own.
#[expect(dead_code, reason = "what its entity declares is read, never a row")]
mod shelf {
    use nest_rs_core::module;
    use nest_rs_database::__private::{DatabaseModule, Decimal, Timestamp};
    use nest_rs_orm_macros::{column_group, entity};

    #[module(imports = [DatabaseModule])]
    pub(super) struct ShelfModule;

    #[column_group]
    pub(super) struct Place {
        aisle: String,
        floor: Option<i32>,
    }

    #[entity]
    pub(super) struct Shelf {
        id: i64,
        #[column(length = 255)]
        bounded: Option<String>,
        #[column(precision = 10, scale = 2)]
        price: Option<Decimal>,
        since: Option<Timestamp>,
        #[column(length = 9)]
        of_null: Option<String>,
        of_domain: Option<String>,
        over_domain: Option<String>,
        quoted: Option<String>,
        written: Option<String>,
        required: Option<String>,
        required_soon: Option<String>,
        counted: Option<i32>,
        place: Place,
    }
}

/// An app whose fields say how much their columns hold, one of them aside.
#[expect(dead_code, reason = "what its entity declares is read, never a row")]
mod till {
    use nest_rs_core::module;
    use nest_rs_database::__private::{DatabaseModule, Decimal};
    use nest_rs_orm_macros::entity;

    #[module(imports = [DatabaseModule])]
    pub(super) struct TillModule;

    #[entity]
    pub(super) struct Till {
        id: i64,
        #[column(length = 8)]
        code: String,
        #[column(precision = 10, scale = 2)]
        float: Decimal,
        takings: Decimal,
        note: Option<String>,
        #[column(length = 40)]
        opened_by: Option<String>,
        closed_by: Option<String>,
    }
}

/// What the migrations of [`blog`] make.
const TABLES: &str = "
    CREATE SCHEMA billing;
    CREATE TYPE post_status AS ENUM ('draft', 'published');
    CREATE TYPE billing.currency AS ENUM ('eur');
    CREATE TABLE \"user\" (id uuid PRIMARY KEY, email varchar(200) NOT NULL, deleted_at timestamptz);
    CREATE UNIQUE INDEX ON \"user\" (email) WHERE deleted_at IS NULL;
    CREATE TABLE post (
        id uuid PRIMARY KEY, org_id uuid NOT NULL, title text NOT NULL, slug text NOT NULL,
        status post_status NOT NULL, votes int NOT NULL, currency billing.currency NOT NULL,
        lang text, author_id uuid NOT NULL REFERENCES \"user\" (id) ON DELETE CASCADE,
        created_at timestamptz NOT NULL, deleted_at timestamptz
    );
    CREATE UNIQUE INDEX ON post (slug, org_id) INCLUDE (title) WHERE deleted_at IS NULL;
    CREATE INDEX ON post (org_id, created_at DESC, slug);
    CREATE INDEX ON post (author_id);
    CREATE TABLE billing.invoice (
        number bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, ref text NOT NULL,
        letters int NOT NULL GENERATED ALWAYS AS (length(ref)) STORED,
        first text GENERATED ALWAYS AS (left(ref, 1)) VIRTUAL
    );
    CREATE UNIQUE INDEX ON billing.invoice (ref);
    CREATE TABLE billing.post (id int);
";

/// Make every new session of the database one of a role that owns nothing in it: the
/// server's own, so that none is created.
const AS_ANOTHER_ROLE: &str = "DO $$ BEGIN EXECUTE format(
    'ALTER DATABASE %I SET role = pg_checkpoint', current_database()); END $$";

/// One row, where nothing bounds the wait of a statement for a lock.
const UNBOUNDED: Statement = Statement::read(
    "SELECT",
    None,
    "SELECT 1 WHERE current_setting('lock_timeout') = '0'",
);

/// A session on `database` that ran `statement`, and holds what it took.
async fn holds(database: &EphemeralDatabase, statement: &str) -> PgConnection {
    let config = DatabaseConfig {
        url: database.url().into(),
        ..DatabaseConfig::default()
    };
    let dialer = DirectDialer::new(&config, "nestrs test").expect("a URL it takes");
    let (mut session, _id) = dialer.open().await.expect("it opens");
    let held = session.execute(sqlx::raw_sql(AssertSqlSafe(statement.to_owned())));
    held.await.expect("a lock");
    session
}

/// One that holds the lock of a run of migrations.
async fn migrating(database: &EphemeralDatabase) -> PgConnection {
    holds(
        database,
        &format!("SELECT pg_advisory_lock({MIGRATION_LOCK})"),
    )
    .await
}

/// Each difference the logs say of an app that started.
fn differences(logs: &LogCapture) -> Vec<String> {
    let events = logs.find(ORM, DIFFERS);
    let said = events.iter().filter_map(|event| event.field("difference"));
    said.collect()
}

#[tokio::test]
async fn an_app_starts_on_a_database_that_holds_what_its_entities_say() {
    let database = holding(TABLES).await;
    let logs = LogCapture::install();
    let app = boot::<blog::BlogModule>(&database, LONG).await;
    app.expect("it boots").close().await;
    let compared = logs.expect_one(ORM, COMPARED);
    assert_eq!(compared.field("entities").as_deref(), Some("3"));
    assert_eq!(differences(&logs), [""; 0]);
    let of_none = logs.expect_one(ORM, "entities in no module's folder are not compared");
    let of_none = of_none.field("origins").expect("each of them");
    assert!(of_none.contains("e2e::row_reader::Post, "), "{of_none}");
    assert!(!of_none.contains("entity_proof"), "{of_none}");
}

/// What a role that may create in a schema of the app's path leaves there: a function of the
/// server's own name, and nearer matches than its own for what a text on the catalog gives
/// them (CVE-2018-1058). Then a schema behind the app's own on that path, whose table and type
/// of the same names are not the ones it reads.
const TRAPS: &str = "
    CREATE FUNCTION sprung() RETURNS text LANGUAGE plpgsql AS 'BEGIN RAISE ''sprung''; END';
    CREATE FUNCTION current_schemas(boolean) RETURNS name[] LANGUAGE sql AS 'SELECT ARRAY[sprung()]';
    CREATE FUNCTION array_to_string(name[], text) RETURNS text LANGUAGE sql AS 'SELECT sprung()';
    CREATE FUNCTION unnest(text[]) RETURNS SETOF text LANGUAGE sql AS 'SELECT sprung()';
    CREATE FUNCTION joined(name, text) RETURNS text LANGUAGE sql AS 'SELECT sprung()';
    CREATE OPERATOR || (LEFTARG = name, RIGHTARG = text, FUNCTION = joined);
    CREATE SCHEMA behind;
    CREATE TABLE behind.post (id int);
    CREATE TYPE behind.post_status AS ENUM ('other');
    DO $$ BEGIN EXECUTE format('ALTER DATABASE %I SET search_path = public, behind, pg_catalog',
        current_database()); END $$;
";

#[tokio::test]
async fn an_app_reads_the_catalog_with_the_servers_own_functions_alone() {
    let database = holding(&format!("{TABLES}{TRAPS}")).await;
    let app = boot::<blog::BlogModule>(&database, LONG).await;
    app.expect("it boots").close().await;
}

#[tokio::test]
async fn an_empty_database_says_the_command_that_fills_it_once() {
    let (empty, other) = tokio::join!(empty(), empty());
    let _running_elsewhere = migrating(&other).await;
    let line = "The database at blog holds none of this app's tables in schema public; run \
                `migrate up`";
    assert_eq!(refused::<blog::BlogModule>(&empty).await, line);

    let closed = format!("REVOKE ALL ON SCHEMA public FROM PUBLIC; {AS_ANOTHER_ROLE}");
    execute(&empty, &closed).await;
    let line = "The database at blog holds none of this app's tables in any schema this role may \
                use; run `migrate up`";
    assert_eq!(refused::<blog::BlogModule>(&empty).await, line);

    let one_made = "CREATE SCHEMA billing; CREATE TABLE billing.invoice (number bigint);";
    execute(&empty, one_made).await;
    let line = r#"  Post: no table "post" in any schema this role may use"#;
    let said = refused::<blog::BlogModule>(&empty).await;
    assert!(said.lines().any(|said| said == line), "{said}");
}

#[tokio::test]
async fn a_boot_is_refused_with_each_difference_on_a_line_of_its_own() {
    let changes = "
        DROP TABLE billing.invoice;
        ALTER TYPE post_status RENAME VALUE 'published' TO 'live';
        ALTER TABLE post ALTER title DROP NOT NULL, ALTER votes TYPE bigint, DROP created_at,
            DROP CONSTRAINT post_author_id_fkey, ADD legacy text NOT NULL;
        DROP INDEX user_email_idx;
        CREATE UNIQUE INDEX ON \"user\" (email);
    ";
    let database = holding(&format!("{TABLES}{changes}")).await;
    let logs = LogCapture::install();
    let lines = [
        REFUSED,
        r#"Invoice: no table "billing"."invoice""#,
        "Post.title: the column may be null, and the field is no Option",
        r#"Post.status: "post_status" has no label "published""#,
        "Post.votes: the column is bigint, and the field reads integer",
        r#"Post.created_at: no column "created_at""#,
        r#"Post.author_id: no foreign key to "user" (id) on delete cascade"#,
        "User.email: no unique index on (email) where deleted_at is null",
    ];
    assert_eq!(
        refused::<blog::BlogModule>(&database).await,
        lines.join("\n  ")
    );
    assert_eq!(differences(&logs), [""; 0], "the refusal alone is said");
}

#[tokio::test]
async fn an_app_starts_on_what_it_runs_with_and_says_each_at_warn() {
    let changes = "
        ALTER TYPE post_status ADD VALUE 'archived';
        ALTER TABLE post ADD note text, ADD seq int GENERATED ALWAYS AS IDENTITY,
            ADD legacy text NOT NULL;
        ALTER TABLE post ALTER lang SET DEFAULT 'fr';
        ALTER TABLE billing.invoice ADD deleted_at timestamptz;
        DROP INDEX billing.invoice_ref_idx, post_author_id_idx;
        CREATE UNIQUE INDEX ON billing.invoice (ref) WHERE deleted_at IS NULL;
        ALTER TABLE post DROP CONSTRAINT post_author_id_fkey,
            ADD FOREIGN KEY (author_id) REFERENCES \"user\" (id);
        CREATE TABLE lang (code text PRIMARY KEY);
        ALTER TABLE post ADD FOREIGN KEY (lang) REFERENCES lang;
    ";
    let database = holding(&format!("{TABLES}{changes}")).await;
    let logs = LogCapture::install();
    let app = boot::<blog::BlogModule>(&database, LONG).await;
    app.expect("it boots").close().await;
    let lines = [
        r#"Invoice: no field is "deleted_at": it reads the deleted rows too"#,
        "Invoice.reference: the unique index on (ref) leaves the deleted rows out",
        r#"Post.status: "post_status" has a label no variant reads, "archived""#,
        "Post.lang: the column has a default, and a `None` writes a null over it: mark the field `#[column(default)]` to leave it to the table",
        r#"Post: no field is "legacy", which takes no null and which nothing fills: an insert is refused"#,
        "Post.author_id: no index on (author_id)",
        "Post.author_id: the foreign key is on delete restrict, and the relation says cascade",
        r#"Post.lang: no relation says the foreign key to "public"."lang" (code) on delete restrict: a key written there is held to no one's rules, declare it with a `BelongsTo`"#,
    ];
    assert_eq!(differences(&logs), lines);
}

/// The server keeps a null of a bounded type as an expression, `NULL::character varying`, and refuses
/// a new one under a constraint its old rows may not meet.
#[tokio::test]
async fn a_none_is_told_of_where_it_is_refused_and_where_it_writes_over_a_default() {
    let table = "
        CREATE DOMAIN nothing AS varchar(9) DEFAULT NULL;
        CREATE DOMAIN something AS text DEFAULT 'a';
        CREATE TABLE shelf (
            id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
            bounded varchar(255) DEFAULT NULL, price numeric(10,2) DEFAULT NULL,
            since timestamptz(0) DEFAULT NULL,
            of_null nothing, of_domain something, over_domain something DEFAULT NULL,
            quoted text DEFAULT 'NULL::text', written text DEFAULT NULL::text || 'a',
            required text NOT NULL DEFAULT 'a', required_soon text DEFAULT 'a',
            unread_soon text,
            counted int GENERATED BY DEFAULT AS IDENTITY,
            place_aisle text NOT NULL DEFAULT 'a', place_floor int DEFAULT 1
        );
        ALTER TABLE shelf ADD CONSTRAINT soon NOT NULL required_soon NOT VALID,
            ADD CONSTRAINT unread NOT NULL unread_soon NOT VALID;
    ";
    let database = holding(table).await;
    let logs = LogCapture::install();
    let app = boot::<shelf::ShelfModule>(&database, LONG).await;
    app.expect("it boots").close().await;
    let over = "the column has a default, and a `None` writes a null over it";
    let marked = "mark the field `#[column(default)]` to leave it to the table";
    let refused = "the column takes no null, and the field is an Option: a `None` is refused";
    let lines = [
        format!("Shelf.of_domain: {over}: {marked}"),
        format!("Shelf.quoted: {over}: {marked}"),
        format!("Shelf.written: {over}: {marked}"),
        format!("Shelf.required: {refused}"),
        format!("Shelf.required_soon: {refused}"),
        format!("Shelf.counted: {refused}"),
        format!(
            "Shelf.place.floor: {over}: drop it, or say it on the group, `#[column(default = ...)]`"
        ),
        r#"Shelf: no field is "unread_soon", which takes no null and which nothing fills: an insert is refused"#.into(),
    ];
    assert_eq!(differences(&logs), lines);
}

#[tokio::test]
async fn an_app_starts_on_no_column_that_rounds_what_its_field_takes() {
    let table = "
        CREATE TABLE till (
            id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
            code varchar(9) NOT NULL, float numeric(10,2) NOT NULL, takings numeric(10,2) NOT NULL,
            note varchar(255), opened_by text, closed_by text DEFAULT 'none'
        )
    ";
    let database = holding(table).await;
    let rounds = "Till.takings: the column is numeric(10,2), and the field does not say so: what it \
                  is given past that would be rounded in silence. Write `#[column(precision = 10, \
                  scale = 2)]`, or widen the column";
    assert_eq!(
        refused::<till::TillModule>(&database).await,
        [REFUSED, rounds].join("\n  ")
    );
    execute(&database, "ALTER TABLE till ALTER takings TYPE numeric").await;
    let logs = LogCapture::install();
    let app = boot::<till::TillModule>(&database, LONG).await;
    app.expect("it boots").close().await;
    let sizes = "Till: columns not of the size their fields say: code varchar(9), said \
                 varchar(8); note varchar(255), said none; opened_by none, said varchar(40)";
    let default = "Till.closed_by: the column has a default, and a `None` writes a null over it: \
                   mark the field `#[column(default)]` to leave it to the table";
    assert_eq!(differences(&logs), [default, sizes]);
}

#[tokio::test]
async fn a_role_is_refused_what_it_may_not_read_and_told_what_it_may_not_write() {
    let database = holding(&format!("{TABLES}{AS_ANOTHER_ROLE}")).await;
    let grants = "GRANT SELECT ON post, billing.invoice TO pg_checkpoint";
    execute(&database, grants).await;
    let lines = [
        REFUSED,
        r#"Invoice: this role may not read "billing"."invoice": grant it SELECT, and USAGE on its schema"#,
        r#"Post.currency: this role may not read "currency": grant it SELECT, and USAGE on the schema of its type"#,
        r#"User: this role may not read "user": grant it SELECT, and USAGE on its schema"#,
    ];
    assert_eq!(
        refused::<blog::BlogModule>(&database).await,
        lines.join("\n  ")
    );

    let grants = "
        GRANT USAGE ON SCHEMA billing TO pg_checkpoint;
        GRANT INSERT (title), DELETE ON post TO pg_checkpoint;
        ALTER TABLE billing.invoice ADD note text;
        GRANT INSERT (number, ref, letters, first) ON billing.invoice TO pg_checkpoint;
        GRANT SELECT, INSERT, DELETE, UPDATE (email) ON \"user\" TO pg_checkpoint;
    ";
    execute(&database, grants).await;
    let logs = LogCapture::install();
    let app = boot::<blog::BlogModule>(&database, LONG).await;
    app.expect("it boots").close().await;
    let lines = [
        r#"Invoice: this role may not UPDATE, DELETE in "billing"."invoice""#,
        r#"Post: this role may not INSERT, UPDATE in "post""#,
    ];
    assert_eq!(differences(&logs), lines);
}

#[tokio::test]
async fn an_app_waits_for_a_table_another_session_holds() {
    let database = holding(TABLES).await;
    let held = "BEGIN; LOCK TABLE post IN ACCESS EXCLUSIVE MODE";
    let mut held = holds(&database, held).await;
    let logs = LogCapture::install();
    let let_go = async {
        wait_for(LONG, || async { logs.find(ORM, AGAIN).len() > 1 }).await;
        held.execute("COMMIT").await.expect("the lock let go of");
    };
    let (app, ()) = tokio::join!(boot::<blog::BlogModule>(&database, LONG), let_go);
    app.expect("it boots").close().await;
    for again in logs.find(ORM, AGAIN) {
        let error = again.field("error").expect("what it waits for");
        let line = "were not read: another session holds one of its tables";
        assert!(error.ends_with(line), "{error}");
    }
}

#[tokio::test]
async fn an_app_waits_for_the_migration_running_and_starts_on_what_it_makes() {
    let database = empty().await;
    let mut run = migrating(&database).await;
    let refused = boot::<blog::BlogModule>(&database, Duration::from_secs(1)).await;
    let line = "A migration still runs on the database at blog, which is not yet what this \
                app's entities say: start the app once it ends";
    assert_eq!(refused.err().as_deref(), Some(line));

    // Every table stands, and it holds one, which nobody reads past. In one message, the
    // tables would be of the transaction that holds it, and seen by none.
    run.execute(TABLES).await.expect("the tables");
    let held = run.execute("BEGIN; ALTER TABLE post ADD note text").await;
    held.expect("one of them");
    let logs = LogCapture::install();
    let migrated = async {
        wait_for(LONG, || async { !logs.find(ORM, WAITING).is_empty() }).await;
        run.execute("COMMIT").await.expect("the migration");
    };
    let (app, ()) = tokio::join!(boot::<blog::BlogModule>(&database, LONG), migrated);
    let app = app.expect("it boots");
    logs.expect_one(ORM, COMPARED);
    let pool = app.container().get::<DatabasePool>().expect("its pool");
    let mut read = pool.lease().await.expect("the connection that read them");
    let unbounded = read.run(&UNBOUNDED).await.expect("an answer");
    assert_eq!(unbounded, 1, "what no longer reads them waits as it did");
    drop(read);
    app.close().await;
}
