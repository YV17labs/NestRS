//! No statement the framework writes calls what another role left on the app's
//! search path (CVE-2018-1058): those of `src/queue/outbox.rs`, of
//! `src/schedule/lock.rs` and of `src/unique_key.rs`, and the one
//! `nest-rs-testing` finds stale databases with. The threat model's page says
//! how an operator takes the right to leave anything there back.

use std::time::Duration;

use nest_rs_core::module;
use nest_rs_database::{Holds, OutboxError, OutboxRecord, OutboxStore, current_executor};
use nest_rs_schedule::{Occurrence, OccurrenceClaim, OccurrenceLock, ScheduleModule};
use nest_rs_seaorm::queue::OutboxMigration;
use nest_rs_seaorm::{
    ScheduleClaimsMigration, SeaOrmDatabaseModule, SeaOrmOccurrenceLock, SeaOrmScheduleModule,
};
use nest_rs_testing::{EphemeralDatabase, HeadlessApp, LogCapture};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};
use sea_orm_migration::{MigrationTrait, MigratorTrait};

use crate::harness::{ConfinedRole, NoMigrations, documented_sql};

/// The framework's two tables.
struct FrameworkTables;

impl MigratorTrait for FrameworkTables {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(OutboxMigration), Box::new(ScheduleClaimsMigration)]
    }
}

/// `public` as a database upgraded from Postgres 14 keeps it, a table whose
/// unique keys the boot reads (`unique_key.rs`'s entity), where a trap says it
/// ran, and a claims table in a schema closed to all but its owner.
const UPGRADED: &str = "
    GRANT CREATE ON SCHEMA public TO PUBLIC;
    CREATE TABLE unique_key_probe_handles (id uuid PRIMARY KEY, email text NOT NULL UNIQUE);
    CREATE TABLE sprung (trap text);
    GRANT INSERT ON sprung TO PUBLIC;
    CREATE SCHEMA closed CREATE TABLE nestrs_schedule_claims ();";

/// A nearer match than the server's own for what each statement would give it
/// without its casts, noting that it ran, then answering as the server's does.
/// `LIKE` answers `false`: on `true`, every database of the server is one the
/// reaper drops.
const TRAPS: &str = "
    CREATE FUNCTION unnest(int2[]) RETURNS SETOF int2 LANGUAGE sql AS
        $$ INSERT INTO sprung VALUES ('unnest(int2[])'); SELECT pg_catalog.unnest($1) $$;
    CREATE FUNCTION quote_ident(name) RETURNS text LANGUAGE sql AS
        $$ INSERT INTO sprung VALUES ('quote_ident(name)'); SELECT quote_ident($1::text) $$;
    CREATE FUNCTION times(bigint, interval) RETURNS interval LANGUAGE sql AS
        $$ INSERT INTO sprung VALUES ('bigint * interval'); SELECT $1::float8 * $2 $$;
    CREATE FUNCTION times(numeric, integer) RETURNS numeric LANGUAGE sql AS
        $$ INSERT INTO sprung VALUES ('numeric * integer'); SELECT $1 * $2::numeric $$;
    CREATE FUNCTION alike(name, name) RETURNS boolean LANGUAGE sql AS
        $$ INSERT INTO sprung VALUES ('name LIKE name'); SELECT false $$;
    CREATE OPERATOR * (LEFTARG = bigint, RIGHTARG = interval, FUNCTION = times);
    CREATE OPERATOR * (LEFTARG = numeric, RIGHTARG = integer, FUNCTION = times);
    CREATE OPERATOR ~~ (LEFTARG = name, RIGHTARG = name, FUNCTION = alike);";

#[module(imports = [SeaOrmDatabaseModule, ScheduleModule, SeaOrmScheduleModule])]
struct EveryStatementModule;

/// Run `sql` as `role`, whose own what it creates is: one text is one
/// transaction, so the role leaves the connection with it.
async fn run_as(role: &ConfinedRole, db: &DatabaseConnection, sql: &str) -> Result<(), DbErr> {
    db.execute_unprepared(&format!("SET LOCAL ROLE \"{}\"; {sql}", role.name))
        .await
        .map(drop)
}

/// `sql`'s rows, its column `name` alone.
async fn column(db: &DatabaseConnection, sql: &str, name: &str) -> Vec<String> {
    db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .expect("Postgres answers")
        .iter()
        .map(|row| row.try_get("", name).expect("a text"))
        .collect()
}

/// Each trap that ran since the last call, beside the `step` that ran it.
async fn sprung(db: &DatabaseConnection, step: &str) -> Vec<String> {
    let ran = "WITH ran AS (DELETE FROM sprung RETURNING trap) SELECT DISTINCT trap FROM ran";
    let traps = column(db, ran, "trap").await;
    traps.iter().map(|trap| format!("{step}: {trap}")).collect()
}

/// Keep two records in the unit's outbox.
async fn keep_two() -> Result<(), OutboxError> {
    let records = ["done", "retried"].map(|queue| {
        OutboxRecord::new(
            queue,
            uuid::Uuid::now_v7(),
            "{}".into(),
            None,
            Duration::ZERO,
        )
    });
    let executor = current_executor().expect("a unit's executor");
    let Holds::Transaction(transaction) = executor.holds() else {
        panic!("a unit holds a transaction");
    };
    transaction
        .outbox()
        .expect("an armed store")
        .write(records.into())
        .await
}

#[tokio::test]
async fn no_statement_of_the_framework_calls_what_another_role_left_on_the_path() {
    let logs = LogCapture::install();
    let database = EphemeralDatabase::create::<FrameworkTables>()
        .await
        .expect("a database of the test's own");
    let role = ConfinedRole::create(&database)
        .await
        .searching("closed,public");
    let db = database.connection();
    db.execute_unprepared(UPGRADED)
        .await
        .expect("an upgraded database");
    run_as(&role, &db, TRAPS).await.expect("the traps are laid");

    let app = HeadlessApp::builder()
        .provide_arc(database.connection())
        .module::<EveryStatementModule>()
        .build_headless()
        .await
        .expect("the claims table is proved");
    let read = logs.expect_one(nest_rs_seaorm::target::ORM, "unique keys read");
    assert_eq!(read.field("keys").as_deref(), Some("2"));
    let mut ran = sprung(&db, "the boot's reads").await;

    let refused = HeadlessApp::builder()
        .provide(role.config())
        .module::<EveryStatementModule>()
        .build_headless()
        .await
        .err()
        .expect("a claims table in a closed schema refuses the boot");
    let refused = format!("{refused:#}");
    assert!(refused.contains("is in the schema `closed`"), "{refused}");
    ran.extend(sprung(&db, "a refused proof").await);

    let lock = SeaOrmOccurrenceLock::new((*db).clone());
    let claimed = lock
        .claim(&Occurrence::new(
            "probe:sweep:1",
            Duration::from_secs(30),
            "run",
        ))
        .await
        .expect("Postgres answers");
    assert_eq!(claimed, OccurrenceClaim::Claimed);
    ran.extend(sprung(&db, "the lock's claim").await);

    let store = app
        .container()
        .get_dyn::<dyn OutboxStore>()
        .expect("the binding keeps an outbox");
    store.arm().await.expect("the outbox's table is there");
    app.system_unit(keep_two).await.expect("the unit commits");
    ran.extend(sprung(&db, "the outbox's insert").await);
    let claim = store.claim(10, usize::MAX).await.expect("claimed");
    let [done, retried] = claim.records() else {
        panic!("two records: {:?}", claim.records());
    };
    let (done, retried) = (done.seq, retried.seq);
    claim
        .settle(&[done], &[(retried, Duration::ZERO)])
        .await
        .expect("settled");
    ran.extend(sprung(&db, "the outbox's claim and settle").await);
    app.close().await;

    let refused = EphemeralDatabase::create_with::<NoMigrations>(&role.url())
        .await
        .err()
        .expect("the role may create no database, asked once the stale ones are found");
    let refused = format!("{refused:#}");
    assert!(refused.contains("42501"), "{refused}");
    ran.extend(sprung(&db, "the reaper").await);
    assert_eq!(ran, [""; 0]);

    let page = "security/threat-model.mdx";
    let who_may = documented_sql(page, "Postgres query — who may create");
    assert!(column(&db, &who_may, "rolname").await.contains(&role.name));
    db.execute_unprepared(&documented_sql(page, "Postgres revoke — public"))
        .await
        .expect("the owner takes the right back");
    assert_eq!(
        column(&db, &who_may, "rolname").await,
        ["pg_database_owner"]
    );
    let refused = run_as(&role, &db, "CREATE FUNCTION late() RETURNS int RETURN 1").await;
    let refused = refused.expect_err("nothing more is left there").to_string();
    assert!(
        refused.contains("permission denied for schema public"),
        "{refused}"
    );
}
