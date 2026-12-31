//! Covers `src/seed/`: an app's seeders, run as its `seed` binary runs them, each in a process of
//! its own.

use std::future::pending;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_authz::{Create, Read, Update, with_ability};
use nest_rs_config::var_name;
use nest_rs_core::{hooks, injectable, module};
use nest_rs_database::atomic;
use nest_rs_orm::__private::{Migration, Repo, RepoError, Seeder, Waits, run_seed};
use nest_rs_orm_macros::seeder;
use serde_json::Value;

use crate::blog::ability;
use crate::child::{Folder, MARKER, Migrate, Running, compiled, given_waits, given_words};
use crate::countries::{CountriesModule, Country, Customer, NewCountry, NewCustomer};
use crate::lab::{Lab, Role, events, last_event, run};

fn country(code: &str, name: &str) -> NewCountry {
    NewCountry {
        code: code.to_owned(),
        name: name.to_owned(),
    }
}

// Listed below in another order than any of the two they link in.

#[seeder]
struct CustomersSeeder;

impl Seeder for CustomersSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let customers = Repo::<Customer>::unscoped();
        if customers.count().await? == 0 {
            let french = || NewCustomer {
                country_code: Some("fr".to_owned()),
            };
            Repo::<Customer>::unscoped()
                .insert_many([french(), french()])
                .await?;
        }
        Ok(())
    }
}

#[seeder]
struct ItalySeeder;

impl Seeder for ItalySeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let italy = Repo::<Country>::unscoped().insert(country("it", "Italy"));
        italy.or_existing(Country::code).await?;
        Ok(())
    }
}

#[seeder]
struct FranceSeeder;

impl Seeder for FranceSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let france = Repo::<Country>::unscoped().insert(country("fr", "France"));
        france.or_existing(Country::code).await?;
        Ok(())
    }
}

#[module(providers = [ItalySeeder])]
struct ItalyModule;

#[module(imports = [CountriesModule, ItalyModule], providers = [FranceSeeder, CustomersSeeder])]
pub(crate) struct ShopModule;

/// Writes, then finds the country the one before it wrote.
#[seeder]
struct RepeatingSeeder;

impl Seeder for RepeatingSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let countries = || Repo::<Country>::unscoped();
        countries().insert(country("es", "Spain")).await?;
        countries().insert(country("fr", "France")).await?;
        Ok(())
    }
}

#[module(imports = [ItalyModule, PortModule], providers = [FranceSeeder, RepeatingSeeder])]
pub(crate) struct RepeatingModule;

/// Gives one key twice in a call, whatever is there.
#[seeder]
struct TwinsSeeder;

impl Seeder for TwinsSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let twins = ["Spain", "Espagne"].map(|name| country("es", name));
        let twins = Repo::<Country>::unscoped().insert_many(twins);
        twins.or_update(Country::code).await?;
        Ok(())
    }
}

#[module(providers = [TwinsSeeder])]
struct TwinsModule;

#[seeder]
struct PanickingSeeder;

impl Seeder for PanickingSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let spain = Repo::<Country>::unscoped().insert(country("es", "Spain"));
        spain.await?;
        panic!("a bug of the seeder")
    }
}

#[module(providers = [PanickingSeeder])]
struct PanickingModule;

/// Eight rows: three inserted, one in a block kept, two erased, and two changed for a user.
#[seeder]
struct CountedSeeder;

impl Seeder for CountedSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let countries = || Repo::<Country>::unscoped();
        let three = [("de", "Germany"), ("es", "Spain"), ("pt", "Portugal")];
        countries()
            .insert_many(three.map(|(code, name)| country(code, name)))
            .await?;
        let met = countries().insert(country("de", "Germany"));
        met.or_existing(Country::code).await?;
        let undone = atomic(async {
            countries().insert(country("be", "Belgium")).await?;
            Err::<(), _>(RepoError::NotFound)
        });
        assert!(undone.await.is_err());
        atomic(async { countries().insert(country("nl", "Netherlands")).await }).await?;
        countries()
            .delete_many(Country::code.is_in(["es", "pt"]))
            .await?;
        let theirs = ability(|rules| {
            rules
                .can((Read, Update), Country)
                .when(Country::name.ne("x"));
        });
        let renamed = Repo::<Country>::update_many(Country::code.is_in(["de", "nl"]));
        let renamed = renamed.set(Country::name, "Renamed").into_future();
        with_ability(Arc::new(theirs), renamed).await?;
        Ok(())
    }
}

#[module(providers = [CountedSeeder])]
struct CountedModule;

#[seeder]
struct UpdatedSeeder;

impl Seeder for UpdatedSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let france = Repo::<Country>::unscoped().insert(country("fr", "France"));
        france.or_update(Country::code).await?;
        Ok(())
    }
}

#[module(providers = [UpdatedSeeder])]
struct UpdatedModule;

/// Gives each country its key, but the last.
#[seeder]
struct NumberedSeeder;

impl Seeder for NumberedSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        for (id, code) in [(40, "fr"), (1, "it"), (2, "es")] {
            Repo::<Country>::unscoped()
                .insert(country(code, code))
                .set(Country::id, id)
                .or_existing(Country::code)
                .await?;
        }
        Ok(())
    }
}

#[seeder]
struct CountingSeeder;

impl Seeder for CountingSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let germany = Repo::<Country>::unscoped().insert(country("de", "Germany"));
        germany.or_existing(Country::code).await?;
        Ok(())
    }
}

#[module(providers = [NumberedSeeder, CountingSeeder])]
struct NumberedModule;

/// Writes for its caller, whom it never names.
#[injectable]
struct CountriesService;

impl CountriesService {
    async fn publish(&self, code: &str) -> Result<Country, RepoError> {
        Repo::<Country>::insert(country(code, code)).await
    }
}

#[seeder]
struct ServedSeeder {
    #[inject]
    svc: Arc<CountriesService>,
}

impl Seeder for ServedSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let theirs = ability(|rules| {
            rules.can((Create, Read), Country);
        });
        with_ability(Arc::new(theirs), self.svc.publish("fr")).await?;
        Ok(())
    }
}

/// Calls the same service under no rules.
#[seeder]
struct UnscopedSeeder {
    #[inject]
    svc: Arc<CountriesService>,
}

impl Seeder for UnscopedSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        self.svc.publish("it").await?;
        Ok(())
    }
}

#[module(providers = [CountriesService, ServedSeeder, UnscopedSeeder])]
struct ServedModule;

/// Ask this process to stop, and wait to be.
async fn stopped() {
    let sent = Command::new("kill")
        .arg(std::process::id().to_string())
        .status();
    assert!(sent.expect("`kill` runs").success());
    pending().await
}

#[seeder]
struct StoppedSeeder;

impl Seeder for StoppedSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        let spain = Repo::<Country>::unscoped().insert(country("es", "Spain"));
        spain.await?;
        stopped().await;
        Ok(())
    }
}

#[module(imports = [ItalyModule, PortModule], providers = [FranceSeeder, StoppedSeeder])]
struct StoppedModule;

/// Says when its app opens and closes.
#[injectable]
struct Port;

#[hooks]
impl Port {
    #[on_module_init]
    async fn open(&self) {
        tracing::info!("port opened");
    }

    #[on_application_shutdown]
    async fn close(&self) {
        tracing::info!("port closed");
    }
}

#[module(providers = [Port])]
struct PortModule;

#[injectable]
struct ClosedPort;

#[hooks]
impl ClosedPort {
    #[on_module_init]
    async fn open(&self) -> anyhow::Result<()> {
        anyhow::bail!("the port is closed")
    }
}

#[module(imports = [PortModule], providers = [ClosedPort, FranceSeeder])]
struct UnopenedModule;

#[injectable]
struct StoppedPort;

#[hooks]
impl StoppedPort {
    #[on_module_init]
    async fn open(&self) {
        stopped().await;
    }
}

#[module(imports = [PortModule], providers = [StoppedPort, FranceSeeder])]
struct StoppedAtBootModule;

/// The binary, where a test starts it: its module, then its words.
#[test]
fn an_app() {
    if let Some((module, words)) = given_words().split_first() {
        std::process::exit(command(module, words).into());
    }
}

#[nest_rs_core::main]
async fn command(module: &str, words: &[String]) -> u8 {
    println!("\n{MARKER}");
    let waits = given_waits();
    match module {
        "shop" => run_seed::<ShopModule>(words, waits).await,
        "repeating" => run_seed::<RepeatingModule>(words, waits).await,
        "twins" => run_seed::<TwinsModule>(words, waits).await,
        "panicking" => run_seed::<PanickingModule>(words, waits).await,
        "counted" => run_seed::<CountedModule>(words, waits).await,
        "numbered" => run_seed::<NumberedModule>(words, waits).await,
        "updated" => run_seed::<UpdatedModule>(words, waits).await,
        "served" => run_seed::<ServedModule>(words, waits).await,
        "stopped" => run_seed::<StoppedModule>(words, waits).await,
        "unopened" => run_seed::<UnopenedModule>(words, waits).await,
        "stopped_at_boot" => run_seed::<StoppedAtBootModule>(words, waits).await,
        _ => panic!("no such module"),
    }
}

const SHOP: &str = "\
CREATE TABLE country (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, code text NOT NULL UNIQUE,
    name text NOT NULL);
CREATE TABLE customer (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    country_code text REFERENCES country (code));

-- down
DROP TABLE customer, country;
";

/// The tables of the shop, applied in test.
pub(crate) fn shop() -> &'static [Migration] {
    compiled(Folder::new(&[("1_shop", SHOP)]).path())
}

/// The binary on the database of `lab`, in development, writing JSON.
pub(crate) struct Seed(Migrate);

impl Seed {
    pub(crate) fn on(lab: &Lab) -> Self {
        Self(Folder::new(&[]).on(lab.url()).json())
    }

    fn start(&self, words: &str) -> Running {
        self.0.clone().words(words).start_test("seed::an_app")
    }

    #[track_caller]
    pub(crate) fn run(&self, words: &str, code: i32) -> String {
        self.start(words).exits(code)
    }
}

impl Lab {
    /// The codes of its countries, in the order they were inserted.
    async fn codes(&mut self) -> Vec<String> {
        let codes: Vec<(String,)> = self.rows("SELECT code FROM country ORDER BY id").await;
        codes.into_iter().map(|(code,)| code).collect()
    }
}

/// Each seeder said, and how many rows it wrote.
fn seeded(printed: &str) -> Vec<(String, u64)> {
    let said = events(printed, "seeded");
    said.iter()
        .map(|line| {
            assert!(line["duration_ms"].is_number(), "{line}");
            let seeder = line["seeder"].as_str().expect("its name");
            (seeder.to_owned(), line["wrote"].as_u64().expect("a count"))
        })
        .collect()
}

fn told(seeders: &[(&str, u64)]) -> Vec<(String, u64)> {
    let told = seeders.iter();
    told.map(|(name, wrote)| ((*name).to_owned(), *wrote))
        .collect()
}

#[tokio::test]
async fn seeders_run_in_the_order_of_their_module() {
    let mut lab = Lab::holding(shop()).await;
    let printed = Seed::on(&lab).run("shop", 0);
    assert_eq!(
        seeded(&printed),
        told(&[("italy", 1), ("france", 1), ("customers", 2)]),
        "{printed}"
    );
    let end = last_event(&printed);
    assert_eq!(end["message"], "seed run done", "{printed}");
    assert_eq!((&end["seeders"], &end["wrote"]), (&3.into(), &4.into()));
    assert!(end["duration_ms"].is_number(), "{printed}");
    assert_eq!(lab.codes().await, ["it", "fr"]);
    assert!(lab.is("(SELECT count(*) FROM customer) = 2").await);

    // One that no module of this app lists is told once, and does not run.
    let other = printed
        .lines()
        .filter(|line| line.contains("CountedSeeder"));
    assert_eq!(other.count(), 1, "{printed}");
}

#[tokio::test]
async fn one_named_is_the_last_to_run() {
    let mut lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let printed = seed.run("shop france", 0);
    assert_eq!(
        seeded(&printed),
        told(&[("italy", 1), ("france", 1)]),
        "{printed}"
    );
    assert_eq!(lab.codes().await, ["it", "fr"]);

    let end = last_event(&seed.run("shop s3cr3t", 1));
    assert_eq!(end["message"], "nothing was run");
    assert_eq!(
        end["why"],
        "no seeder has that name: this binary runs italy, france, customers"
    );
}

#[tokio::test]
async fn a_second_run_writes_nothing() {
    let lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    seed.run("shop", 0);
    let printed = seed.run("shop", 0);
    assert_eq!(
        seeded(&printed),
        told(&[("italy", 0), ("france", 0), ("customers", 0)]),
        "{printed}"
    );
    assert_eq!(last_event(&printed)["wrote"], 0, "{printed}");
    // One that updates the row it meets writes it.
    let printed = seed.run("updated", 0);
    assert_eq!(seeded(&printed), told(&[("updated", 1)]), "{printed}");
}

#[tokio::test]
async fn what_a_seeder_wrote_is_what_it_keeps() {
    let mut lab = Lab::holding(shop()).await;
    let printed = Seed::on(&lab).run("counted", 0);
    assert_eq!(seeded(&printed), told(&[("counted", 8)]), "{printed}");
    assert_eq!(lab.codes().await, ["de", "nl"]);
}

#[tokio::test]
async fn a_seeder_that_fails_is_undone_alone_and_the_last() {
    let mut lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let printed = seed.run("repeating", 1);
    let before = told(&[("italy", 1), ("france", 1)]);
    assert_eq!(seeded(&printed), before, "{printed}");
    assert_eq!(lab.codes().await, ["it", "fr"]);
    let end = last_event(&printed);
    assert_eq!(end["message"], "seeder failed", "{printed}");
    assert_eq!(end["seeder"], "repeating");
    assert_eq!((&end["done"], &end["left"]), (&2.into(), &1.into()));
    let error = end["error"].as_str().expect("why");
    assert!(error.contains("`Country.code`"), "{error}");
    let remedy = end["remedy"].as_str().expect("a remedy");
    for told in [".or_existing(", "give every key of that table by hand"] {
        assert!(remedy.contains(told), "{remedy}");
    }
    // Its app opened and closed, once, and before that line.
    for said in ["port opened", "port closed"] {
        assert_eq!(events(&printed, said).len(), 1, "{said}: {printed}");
    }

    // No run before wrote either row, and it says itself what to write.
    let end = last_event(&seed.run("twins", 1));
    let error = end["error"].as_str().expect("why");
    assert!(error.contains("give each key once"), "{error}");
    assert_eq!(end["remedy"], Value::Null);

    let printed = seed.run("panicking", 1);
    assert_eq!(lab.codes().await, ["it", "fr"]);
    let end = last_event(&printed);
    assert_eq!(end["error"], "it panicked", "{printed}");
    assert_eq!(end["remedy"], Value::Null, "{printed}");

    // A refusal the server names nothing in.
    let role = Role::new(&mut lab, "").await;
    let theirs = Seed(seed.0.clone().var(var_name("database", "URL"), &role.url()));
    let end = last_event(&theirs.run("updated --in production", 1));
    assert_eq!(end["error"], "database error 42501, writing to \"country\"");
}

#[tokio::test]
async fn a_seeder_calls_a_service_under_the_rules_it_gives() {
    let mut lab = Lab::holding(shop()).await;
    let printed = Seed::on(&lab).run("served", 1);
    assert_eq!(seeded(&printed), told(&[("served", 1)]), "{printed}");
    assert_eq!(lab.codes().await, ["fr"]);
    let end = last_event(&printed);
    let error = end["error"].as_str().expect("why");
    assert!(error.starts_with("a seeder works for no one"), "{error}");
}

#[tokio::test]
async fn an_app_that_does_not_boot_runs_no_seeder() {
    let mut lab = Lab::holding(shop()).await;
    let printed = Seed::on(&lab).run("unopened", 1);
    let end = last_event(&printed);
    assert_eq!(end["message"], "nothing was run", "{printed}");
    let why = end["why"].as_str().expect("its chain");
    assert!(why.contains("the port is closed"), "{why}");
    assert_eq!(events(&printed, "port closed").len(), 1, "{printed}");
    assert!(lab.codes().await.is_empty());
}

#[tokio::test]
async fn a_database_with_something_to_lose_is_named_before_anything_boots() {
    let mut lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let within = |environment: &str| Seed(seed.0.within(environment));
    let named = lab.named();
    let refused = |seed: &Seed, words: &str, because: &str, to_go_on: &str| {
        let printed = seed.run(words, 1);
        let end = last_event(&printed);
        assert_eq!(end["message"], "nothing was run", "{printed}");
        assert_eq!(end["why"], "seed writes demonstration rows");
        assert_eq!(end["because"], because, "{printed}");
        assert_eq!(end["to_go_on"], to_go_on);
        assert_eq!(end["database"], *named);
        assert!(!printed.contains("s3cr3t"), "{printed}");
        assert_eq!(printed.lines().count(), 1, "it booted: {printed}");
    };

    let staging = within("staging");
    let here = "this process is in staging";
    refused(&staging, "shop", here, "seed --in staging");
    let to_go_on = "seed customers --in staging";
    refused(&staging, "shop customers --in production", here, to_go_on);
    // The words, then whose it is, then the names: this one is no seeder's.
    refused(&staging, "shop s3cr3t", here, "seed --in staging");
    assert!(lab.codes().await.is_empty());
    staging.run("shop --in staging", 0);
    seed.run("shop", 0);

    lab.execute("UPDATE nestrs_migrations SET environment = 'production'")
        .await;
    let applied = "its migrations were applied in production, and this process is in development";
    let to_go_on = "seed --in production";
    refused(&seed, "shop --in development", applied, to_go_on);
    lab.execute(
        "UPDATE nestrs_migrations SET environment = 'development'; \
         CREATE SCHEMA other; CREATE TABLE other.nestrs_migrations ()",
    )
    .await;
    let of_none = "no record says whose its tables are, and this process is in development";
    refused(&seed, "shop", of_none, to_go_on);
    // One that says as much is no doubt, one that says more is what there is to lose.
    lab.execute(
        "DROP TABLE other.nestrs_migrations; \
         CREATE TABLE other.nestrs_migrations AS SELECT environment FROM nestrs_migrations",
    )
    .await;
    seed.run("shop", 0);
    lab.execute("UPDATE other.nestrs_migrations SET environment = 'production'")
        .await;
    refused(&seed, "shop", applied, to_go_on);
    let role = Role::new(&mut lab, "").await;
    lab.execute(&format!(
        "UPDATE other.nestrs_migrations SET environment = 'development'; \
         ALTER TABLE other.nestrs_migrations OWNER TO \"{}\"",
        role.name
    ))
    .await;
    refused(&seed, "shop", of_none, to_go_on);
    lab.execute(&format!(
        "DROP SCHEMA other CASCADE; ALTER TABLE nestrs_migrations OWNER TO \"{}\"",
        role.name
    ))
    .await;
    refused(&seed, "shop", of_none, to_go_on);
    lab.execute("DROP TABLE nestrs_migrations").await;
    refused(&seed, "shop", of_none, to_go_on);
    seed.run("shop --in production", 0);
}

#[tokio::test]
async fn what_it_cannot_run_on_boots_nothing() {
    let lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let pooler = var_name("database", "POOLER");
    let pooled = Seed(seed.0.clone().var(pooler.clone(), "transaction"));
    for (seed, words, told) in [
        (&seed, "shop postgres://app:s3cr3t@db/app", "seed takes "),
        (&pooled, "shop", &*pooler),
    ] {
        let printed = seed.run(words, 1);
        let end = last_event(&printed);
        assert_eq!(end["message"], "nothing was run", "{printed}");
        assert!(
            end["why"].as_str().is_some_and(|why| why.contains(told)),
            "{printed}"
        );
        assert!(!printed.contains("s3cr3t"), "{printed}");
        assert_eq!(printed.lines().count(), 1, "it booted: {printed}");
    }
}

#[tokio::test]
async fn a_record_that_does_not_read_boots_nothing() {
    let mut lab = Lab::holding(shop()).await;
    lab.execute("ALTER TABLE nestrs_migrations DROP COLUMN checksum")
        .await;
    let printed = Seed::on(&lab).run("shop", 1);
    let end = last_event(&printed);
    assert_eq!(end["message"], "nothing was run", "{printed}");
    assert_eq!(end["code"], "42703 undefined_column", "{printed}");
    assert_eq!(end["error"], "column \"checksum\" does not exist");
    assert_eq!(printed.lines().count(), 1, "it booted: {printed}");
}

#[tokio::test]
async fn one_run_at_a_time_fills_a_database() {
    let mut lab = Lab::holding(shop()).await;
    lab.hold_the_seed_lock().await;
    let seed = Seed::on(&lab);
    let brief = seed.0.clone().waits(Waits {
        lock: Duration::from_millis(300),
        ..Waits::default()
    });
    let end = last_event(&Seed(brief).run("shop", 1));
    let held = "another run holds the seed lock: nothing was run";
    assert_eq!(end["message"], held);
    assert!(end["waited_ms"].is_number() && end["pid"].is_number());

    let runs = [(); 2].map(|()| seed.start("shop"));
    let both = "(SELECT count(*) = 2 FROM pg_stat_activity WHERE datname = current_database() \
                AND application_name = 'nestrs seed' AND query LIKE '%pg_try_advisory_lock%')";
    lab.until_true(both).await;
    assert!(lab.codes().await.is_empty());
    lab.execute("SELECT pg_advisory_unlock_all()").await;
    for printed in runs.map(|run| run.exits(0)) {
        let waiting = events(&printed, "another run holds the seed lock: waiting");
        assert!(waiting[0]["pid"].is_number(), "{printed}");
        let first = printed.lines().next().expect("a line");
        assert!(first.contains("waiting"), "it booted: {printed}");
    }
    // Each of the two found no customer, or one waited for the other.
    assert!(lab.is("(SELECT count(*) FROM customer) = 2").await);
}

#[tokio::test]
async fn a_run_whose_lock_the_server_ended_still_seeds_alone() {
    let mut lab = Lab::holding(shop()).await;
    let mut holder = lab.session().await;
    // Read by both, and written by neither until it is let go of.
    run(&mut holder, "BEGIN; LOCK TABLE customer IN SHARE MODE").await;
    let seed = Seed::on(&lab);
    let first = seed.start("shop");
    let writes =
        "EXISTS (SELECT FROM pg_locks WHERE relation = 'customer'::regclass AND NOT granted)";
    lab.until_true(writes).await;
    lab.execute(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = current_database() AND application_name = 'nestrs seed'",
    )
    .await;
    let second = seed.start("shop");
    let asks = "EXISTS (SELECT FROM pg_stat_activity WHERE datname = current_database() \
                AND query LIKE 'SELECT 1 WHERE pg_catalog.pg_try_advisory_xact_lock%')";
    lab.until_true(asks).await;
    run(&mut holder, "ROLLBACK").await;
    let printed = first.exits(0);
    assert!(!printed.contains("at line"), "{printed}");
    let unclosed = events(&printed, "connection closed without a goodbye");
    assert_eq!(unclosed[0]["error"], "57P01 admin_shutdown", "{printed}");
    second.exits(0);
    assert!(lab.is("(SELECT count(*) FROM customer) = 2").await);
}

#[tokio::test]
async fn a_migration_that_ends_as_the_app_boots_says_whose_the_database_is() {
    let mut lab = Lab::new().await;
    // Asked for again and again: a wait on a lock is given up on.
    let held = "DO $$ BEGIN WHILE NOT pg_try_advisory_xact_lock(1) LOOP \
                PERFORM pg_sleep(0.05); END LOOP; END $$;\n\n-- down";
    let held = SHOP.replace("-- down", held);
    let folder = Folder::new(&[("1_shop", &held)]);
    lab.execute("SELECT pg_advisory_lock(1)").await;
    let migrating = folder.on(lab.url()).within("production").start("up");
    lab.until(1, "wait_event = 'PgSleep'").await;
    // Its app connects once it read a database that holds nothing.
    let seeding = Seed::on(&lab).start("shop");
    let boots = "EXISTS (SELECT FROM pg_stat_activity WHERE datname = current_database() \
                 AND application_name NOT LIKE 'nestrs%')";
    lab.until_true(boots).await;
    lab.execute("SELECT pg_advisory_unlock(1)").await;
    migrating.exits(0);
    let printed = seeding.exits(1);
    let end = last_event(&printed);
    assert_eq!(end["message"], "nothing was run", "{printed}");
    assert_eq!(end["to_go_on"], "seed --in production", "{printed}");
    assert!(lab.codes().await.is_empty());
}

#[tokio::test]
async fn a_signal_undoes_the_seeder_that_runs_and_closes_the_app() {
    let mut lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let printed = seed.run("stopped", 143);
    let before = told(&[("italy", 1), ("france", 1)]);
    assert_eq!(seeded(&printed), before, "{printed}");
    let end = last_event(&printed);
    assert_eq!(end["message"], "seed stopped", "{printed}");
    assert_eq!(
        (&end["signal"], &end["seeder"]),
        (&"SIGTERM".into(), &"stopped".into())
    );
    assert_eq!((&end["done"], &end["left"]), (&2.into(), &1.into()));
    assert_eq!(events(&printed, "port closed").len(), 1, "{printed}");
    assert_eq!(lab.codes().await, ["it", "fr"]);

    // One the server keeps waiting: what it asked ends first, within its bound.
    let mut holder = lab.session().await;
    run(&mut holder, "BEGIN; LOCK TABLE country").await;
    let bound = var_name("database", "STATEMENT_TIMEOUT_SECS");
    let running = Seed(seed.0.var(bound, "1")).start("numbered");
    let waits =
        "EXISTS (SELECT FROM pg_locks WHERE relation = 'country'::regclass AND NOT granted)";
    lab.until_true(waits).await;
    running.signal("TERM");
    let printed = running.exits(143);
    assert_eq!(last_event(&printed)["seeder"], "numbered", "{printed}");
    assert!(!printed.contains("abandoned"), "{printed}");
}

#[tokio::test]
async fn a_signal_lets_the_commit_on_its_way_be_heard() {
    let mut lab = Lab::holding(shop()).await;
    // Its answer is held back until the lock is let go of.
    lab.execute(
        "CREATE FUNCTION held() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             PERFORM pg_advisory_xact_lock(1); RETURN NULL; END $$; \
         CREATE CONSTRAINT TRIGGER held AFTER INSERT ON country DEFERRABLE INITIALLY DEFERRED \
             FOR EACH ROW EXECUTE FUNCTION held()",
    )
    .await;
    let seed = Seed::on(&lab);
    for (words, code, message, done) in [
        ("shop", 143, "seed stopped", Value::from(1)),
        ("updated", 0, "seed run done", Value::Null),
    ] {
        lab.execute("SELECT pg_advisory_lock(1)").await;
        let running = seed.start(words);
        lab.until_true(
            "EXISTS (SELECT FROM pg_stat_activity WHERE datname = current_database() \
             AND query LIKE '%COMMIT' AND wait_event_type = 'Lock')",
        )
        .await;
        running.signal("TERM");
        tokio::time::sleep(Duration::from_millis(300)).await;
        lab.execute("SELECT pg_advisory_unlock(1)").await;
        let printed = running.exits(code);
        assert_eq!(seeded(&printed).len(), 1, "{printed}");
        let end = last_event(&printed);
        assert_eq!(end["message"], message, "{printed}");
        assert_eq!((&end["done"], &end["seeder"]), (&done, &Value::Null));
        assert!(!printed.contains("abandoned"), "{printed}");
    }
    assert_eq!(lab.codes().await, ["it", "fr"]);
}

#[tokio::test]
async fn a_signal_before_the_first_seeder_runs_none() {
    let mut lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let unbegun = |printed: &str, signal: &str| {
        let end = last_event(printed);
        assert_eq!(end["message"], "seed stopped", "{printed}");
        assert_eq!(end["signal"], signal, "{printed}");
        assert_eq!(end["outcome"], "nothing was run", "{printed}");
    };
    // As its app boots.
    let printed = seed.run("stopped_at_boot", 143);
    unbegun(&printed, "SIGTERM");
    assert_eq!(events(&printed, "port closed").len(), 1, "{printed}");

    // As it asks whose the database is.
    let mut holder = lab.session().await;
    run(&mut holder, "BEGIN; LOCK TABLE nestrs_migrations").await;
    let brief = seed.0.clone().waits(Waits {
        stop: Duration::from_millis(100),
        ..Waits::default()
    });
    let running = Seed(brief).start("shop");
    lab.until_true(
        "EXISTS (SELECT FROM pg_stat_activity WHERE datname = current_database() \
         AND application_name = 'nestrs seed' AND wait_event_type = 'Lock')",
    )
    .await;
    running.signal("INT");
    let printed = running.exits(130);
    unbegun(&printed, "SIGINT");
    assert_eq!(printed.lines().count(), 1, "it booted: {printed}");

    // And nobody waits for that answer past a statement's bound.
    let bound = var_name("database", "STATEMENT_TIMEOUT_SECS");
    let printed = Seed(seed.0.clone().var(bound, "1")).run("shop", 1);
    let why = last_event(&printed)["why"].to_string();
    assert!(why.contains("did not say within 1s"), "{printed}");
    for unsaid in ["app starting", "goodbye"] {
        assert!(!printed.contains(unsaid), "{printed}");
    }
    run(&mut holder, "ROLLBACK").await;
    assert!(lab.codes().await.is_empty());
}

/// What each transaction sent, in its order, by the lines of `printed`.
fn sent(printed: &str) -> Vec<String> {
    let lines = events(printed, "statement");
    let summary = |line: &Value| line["summary"].as_str().expect("its summary").to_owned();
    lines.iter().map(summary).collect()
}

#[tokio::test]
async fn an_identity_goes_on_past_a_key_given_by_hand() {
    let mut lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let seed = Seed(seed.0.var("RUST_LOG".to_owned(), "info,nest_rs::orm=debug"));
    let printed = seed.run("numbered", 0);
    // One seeder's keys, then the next one's rows, then the app's.
    lab.execute("INSERT INTO country (code, name) VALUES ('be', 'Belgium')")
        .await;
    let held: Vec<(i64, String)> = lab.rows("SELECT id, code FROM country ORDER BY id").await;
    let held: Vec<(i64, &str)> = held.iter().map(|(id, code)| (*id, &**code)).collect();
    assert_eq!(
        held,
        [(1, "it"), (2, "es"), (40, "fr"), (41, "de"), (42, "be")]
    );

    // Moved in the seeder's own transaction, after its last write, and by one that writes alone.
    let sent_once = sent(&printed);
    let mut units = sent_once.split_inclusive(|sent| sent == "COMMIT");
    for unit in [units.next(), units.next()] {
        let unit = unit.expect("one of each seeder");
        assert!(
            unit.ends_with(&["SAVEPOINT", "DO", "RELEASE", "COMMIT"].map(str::to_owned)),
            "{unit:?}"
        );
    }
    let printed = seed.run("numbered", 0);
    assert!(!sent(&printed).contains(&"DO".to_owned()), "{printed}");
}

/// Tables of every kind of counted column, and what each counts next after a seeder wrote.
const COUNTED: &[(&str, i64)] = &[
    ("tens", 51),
    ("far", 1000),
    ("reached", 1001),
    ("ahead", 101),
    ("restarted", 1000),
    ("small", 8),
    ("last", 32767),
    ("huge", 5_000_000_001),
    ("The \"Odd\" One", 8),
    ("parted", 8),
    ("hollow", 1),
    ("unset", 200_001),
    ("wide", 9_000_000_000_000_000_001),
    // Left alone, though it wrote them.
    ("down", 49),
    ("bare", 1),
    ("second", 1),
    ("worded", 1),
    ("unread", 1),
    ("uncounted", 1),
    ("unseen", 1),
    ("vast", 1),
    ("hidden", 1),
    ("widened", 1),
    ("stepped", 1),
    ("round", 1),
    // It wrote none of them.
    ("restarted_elsewhere", 1000),
    ("behind_elsewhere", 1),
];

/// Each table, and what a country's insert writes in it: a seeder's own transaction does.
const COUNTERS: &str = r#"
CREATE TABLE tens (id bigint GENERATED BY DEFAULT AS IDENTITY (INCREMENT 10) PRIMARY KEY);
CREATE TABLE far (id bigint GENERATED BY DEFAULT AS IDENTITY (START 1000) PRIMARY KEY);
CREATE TABLE reached (id bigint GENERATED BY DEFAULT AS IDENTITY (START 1000) PRIMARY KEY);
CREATE TABLE ahead (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY);
SELECT setval(pg_get_serial_sequence('ahead', 'id'), 100);
CREATE TABLE restarted (id bigserial PRIMARY KEY);
ALTER SEQUENCE restarted_id_seq RESTART WITH 1000;
CREATE TABLE small (id smallserial PRIMARY KEY);
CREATE TABLE last (id smallserial PRIMARY KEY);
CREATE TABLE huge (id bigserial PRIMARY KEY);
CREATE TABLE "The ""Odd"" One" ("The ""Id""" integer GENERATED BY DEFAULT AS IDENTITY UNIQUE);
CREATE TABLE parted (id bigint GENERATED BY DEFAULT AS IDENTITY, half int, PRIMARY KEY (id, half))
    PARTITION BY LIST (half);
CREATE TABLE parted_1 PARTITION OF parted FOR VALUES IN (1) PARTITION BY LIST (id);
CREATE TABLE parted_1_7 PARTITION OF parted_1 FOR VALUES IN (7);
CREATE TABLE hollow (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY);

CREATE TABLE down (
    id bigint GENERATED BY DEFAULT AS IDENTITY (INCREMENT -1 MINVALUE 1 MAXVALUE 100) PRIMARY KEY);
SELECT setval(pg_get_serial_sequence('down', 'id'), 50);
CREATE TABLE bare (id bigint GENERATED BY DEFAULT AS IDENTITY);
CREATE INDEX ON bare (id);
CREATE TABLE second (id bigint GENERATED BY DEFAULT AS IDENTITY, code text, PRIMARY KEY (code, id));
CREATE SEQUENCE words;
CREATE TABLE worded (id text DEFAULT 'W' || nextval('words') PRIMARY KEY);
ALTER SEQUENCE words OWNED BY worded.id;
CREATE TABLE unread (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY);
CREATE TABLE unset (id serial PRIMARY KEY);
CREATE TABLE uncounted (id serial PRIMARY KEY);
CREATE TABLE unseen (id serial PRIMARY KEY);
CREATE TABLE vast (id bigserial PRIMARY KEY);
CREATE TABLE wide (id bigint GENERATED BY DEFAULT AS IDENTITY
    (MINVALUE -9000000000000000000 START -9000000000000000000) PRIMARY KEY);
CREATE SCHEMA closed;
CREATE TABLE closed.hidden (id serial PRIMARY KEY);
CREATE TABLE widened (id serial PRIMARY KEY);
ALTER TABLE widened ALTER COLUMN id TYPE bigint;
CREATE TABLE stepped (id serial PRIMARY KEY);
ALTER SEQUENCE stepped_id_seq INCREMENT 10 MAXVALUE 100;
CREATE TABLE round (id bigint GENERATED BY DEFAULT AS IDENTITY (MAXVALUE 100 CYCLE) PRIMARY KEY);

CREATE FUNCTION fill() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER AS $$ BEGIN
    INSERT INTO tens VALUES (1), (35);
    INSERT INTO far VALUES (5);
    INSERT INTO reached VALUES (1000);
    INSERT INTO ahead VALUES (7);
    INSERT INTO restarted VALUES (5);
    INSERT INTO small VALUES (7);
    INSERT INTO last VALUES (32766);
    INSERT INTO huge VALUES (5000000000);
    INSERT INTO "The ""Odd"" One" VALUES (7);
    INSERT INTO parted VALUES (7, 1);
    INSERT INTO hollow VALUES (7);
    DELETE FROM hollow;
    INSERT INTO down VALUES (70);
    INSERT INTO bare VALUES (7);
    INSERT INTO second VALUES (7, 'a');
    INSERT INTO worded VALUES ('W7');
    INSERT INTO unread VALUES (7);
    INSERT INTO unset VALUES (200000);
    INSERT INTO uncounted VALUES (7);
    INSERT INTO unseen VALUES (7);
    INSERT INTO vast VALUES (3000000000);
    INSERT INTO wide VALUES (9000000000000000000);
    INSERT INTO closed.hidden VALUES (7);
    INSERT INTO widened VALUES (3000000000);
    INSERT INTO stepped VALUES (95);
    INSERT INTO round VALUES (99);
    RETURN NULL;
END $$;
CREATE TRIGGER fill AFTER INSERT ON country FOR EACH ROW EXECUTE FUNCTION fill();

CREATE TABLE restarted_elsewhere (id bigserial PRIMARY KEY);
INSERT INTO restarted_elsewhere VALUES (5);
ALTER SEQUENCE restarted_elsewhere_id_seq RESTART WITH 1000;
CREATE TABLE behind_elsewhere (id bigserial PRIMARY KEY);
INSERT INTO behind_elsewhere VALUES (7);
CREATE TABLE busy (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY) PARTITION BY LIST (id);
CREATE TABLE busy_7 PARTITION OF busy FOR VALUES IN (7);
"#;

#[tokio::test]
async fn each_column_counted_in_a_table_it_wrote_goes_on_past_its_highest_and_never_back() {
    let mut lab = Lab::holding(shop()).await;
    lab.execute(COUNTERS).await;
    let role = Role::new(&mut lab, "").await;
    let name = &role.name;
    lab.execute(&format!(
        "GRANT ALL ON ALL TABLES IN SCHEMA public TO \"{name}\"; \
         GRANT ALL ON ALL SEQUENCES IN SCHEMA public TO \"{name}\"; \
         GRANT ALL ON closed.hidden, closed.hidden_id_seq TO \"{name}\"; \
         REVOKE SELECT ON unread FROM \"{name}\"; \
         REVOKE UPDATE ON unset_id_seq, vast_id_seq FROM \"{name}\"; \
         REVOKE USAGE, UPDATE ON uncounted_id_seq FROM \"{name}\"; \
         REVOKE SELECT, USAGE ON unseen_id_seq FROM \"{name}\""
    ))
    .await;
    let theirs = Seed(
        Seed::on(&lab)
            .0
            .var(var_name("database", "URL"), &role.url()),
    );
    let mut holder = lab.session().await;
    run(&mut holder, "BEGIN; LOCK TABLE busy").await;
    // Every table is another role's, its record too.
    let printed = theirs.run("updated --in production", 0);
    run(&mut holder, "ROLLBACK").await;
    let behind = events(
        &printed,
        "a counter is far behind a key given by hand, and its role may not set it",
    );
    assert_eq!(behind.len(), 1, "{printed}");
    assert_eq!(behind[0]["table"], "vast");

    let next = "SELECT t.relname::text, nextval(s.oid) FROM pg_class s \
                JOIN pg_depend d ON d.objid = s.oid AND d.deptype IN ('a', 'i') \
                JOIN pg_class t ON t.oid = d.refobjid \
                WHERE s.relkind = 'S'";
    let next: Vec<(String, i64)> = lab.rows(next).await;
    for (table, expected) in COUNTED {
        let next = next.iter().find(|(name, _)| name == table);
        assert_eq!(next.map(|(_, next)| *next), Some(*expected), "{table}");
    }
}

#[tokio::test]
async fn a_counter_another_session_took_past_the_key_never_goes_back() {
    let mut lab = Lab::holding(shop()).await;
    lab.execute(
        "CREATE TABLE raced (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY); \
         CREATE FUNCTION raced() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             INSERT INTO raced VALUES (50); RETURN NULL; END $$; \
         CREATE TRIGGER raced AFTER INSERT ON country FOR EACH ROW EXECUTE FUNCTION raced()",
    )
    .await;
    // Altered, a sequence is read still and moved by nobody else: the seeder stops between the two.
    let mut other = lab.session().await;
    run(&mut other, "BEGIN; ALTER SEQUENCE raced_id_seq CACHE 1").await;
    let running = Seed::on(&lab).start("updated");
    lab.until_true(
        "EXISTS (SELECT FROM pg_locks WHERE relation = 'raced_id_seq'::regclass AND NOT granted)",
    )
    .await;
    let counted = "SELECT max(nextval('raced_id_seq')) FROM generate_series(1, 90); COMMIT";
    run(&mut other, counted).await;
    running.exits(0);
    let next: Vec<(i64,)> = lab.rows("SELECT nextval('raced_id_seq')").await;
    assert_eq!(next, [(92,)], "91 is the seeder's own step");
}
