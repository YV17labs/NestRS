//! Covers `src/seed/`: an app's seeders, run as its `seed` binary runs them, each in a process of
//! its own.

use std::future::pending;
use std::process::Command;
use std::sync::Arc;

use nest_rs_authz::__private::install_ability;
use nest_rs_authz::{Read, Update};
use nest_rs_config::var_name;
use nest_rs_core::{hooks, injectable, module};
use nest_rs_database::atomic;
use nest_rs_orm::__private::{Migration, Repo, RepoError, Seeder, run_seed};
use nest_rs_orm_macros::seeder;
use serde_json::Value;

use crate::blog::ability;
use crate::child::{Folder, MARKER, Migrate, Running, compiled, given_words};
use crate::countries::{Country, Customer, NewCountry, NewCustomer};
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

#[module(imports = [ItalyModule], providers = [FranceSeeder, CustomersSeeder])]
struct ShopModule;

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
struct RepeatingModule;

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
        install_ability(Arc::new(theirs), renamed).await?;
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
    match module {
        "shop" => run_seed::<ShopModule>(words).await,
        "repeating" => run_seed::<RepeatingModule>(words).await,
        "panicking" => run_seed::<PanickingModule>(words).await,
        "counted" => run_seed::<CountedModule>(words).await,
        "updated" => run_seed::<UpdatedModule>(words).await,
        "stopped" => run_seed::<StoppedModule>(words).await,
        "unopened" => run_seed::<UnopenedModule>(words).await,
        "stopped_at_boot" => run_seed::<StoppedAtBootModule>(words).await,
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
fn shop() -> &'static [Migration] {
    compiled(Folder::new(&[("1_shop", SHOP)]).path())
}

/// The binary on the database of `lab`, in development, writing JSON.
struct Seed(Migrate);

impl Seed {
    fn on(lab: &Lab) -> Self {
        Self(Folder::new(&[]).on(lab.url()).json())
    }

    fn start(&self, words: &str) -> Running {
        self.0.clone().words(words).start_test("seed::an_app")
    }

    #[track_caller]
    fn run(&self, words: &str, code: i32) -> String {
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
        told(&[("france", 1), ("customers", 2), ("italy", 1)]),
        "{printed}"
    );
    let end = last_event(&printed);
    assert_eq!(end["message"], "seed run done", "{printed}");
    assert_eq!((&end["seeders"], &end["wrote"]), (&3.into(), &4.into()));
    assert!(end["duration_ms"].is_number(), "{printed}");
    assert_eq!(lab.codes().await, ["fr", "it"]);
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
    let printed = seed.run("shop customers", 0);
    assert_eq!(
        seeded(&printed),
        told(&[("france", 1), ("customers", 2)]),
        "{printed}"
    );
    assert_eq!(lab.codes().await, ["fr"]);

    let end = last_event(&seed.run("shop s3cr3t", 1));
    assert_eq!(end["message"], "nothing was run");
    assert_eq!(
        end["why"],
        "no seeder has that name: this binary runs france, customers, italy"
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
        told(&[("france", 0), ("customers", 0), ("italy", 0)]),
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
    assert_eq!(seeded(&printed), told(&[("france", 1)]), "{printed}");
    assert_eq!(lab.codes().await, ["fr"]);
    let end = last_event(&printed);
    assert_eq!(end["message"], "seeder failed", "{printed}");
    assert_eq!(end["seeder"], "repeating");
    assert_eq!((&end["done"], &end["left"]), (&1.into(), &2.into()));
    let error = end["error"].as_str().expect("why");
    assert!(error.contains("`Country.code`"), "{error}");
    let remedy = end["remedy"].as_str().expect("a remedy");
    assert!(remedy.contains(".or_existing("), "{remedy}");
    // Its app opened and closed, once, and before that line.
    for said in ["port opened", "port closed"] {
        assert_eq!(events(&printed, said).len(), 1, "{said}: {printed}");
    }

    let printed = seed.run("panicking", 1);
    assert_eq!(lab.codes().await, ["fr"]);
    let end = last_event(&printed);
    assert_eq!(end["error"], "it panicked", "{printed}");
    assert_eq!(end["remedy"], Value::Null, "{printed}");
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
    // The words, then whose it is, then the names: this one is no seeder's.
    let to_go_on = "seed ports --in staging";
    refused(&staging, "shop ports --in production", here, to_go_on);
    assert!(lab.codes().await.is_empty());
    staging.run("shop --in staging", 0);
    seed.run("shop", 0);

    lab.execute("UPDATE nestrs_migrations SET environment = 'production'")
        .await;
    let applied = "its migrations were applied in production, and this process is in development";
    let to_go_on = "seed --in production";
    refused(&seed, "shop --in development", applied, to_go_on);
    let of_none = "no record says whose its tables are, and this process is in development";
    let role = Role::new(&mut lab, "").await;
    lab.execute(&format!(
        "UPDATE nestrs_migrations SET environment = 'development'; \
         ALTER TABLE nestrs_migrations OWNER TO \"{}\"",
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
async fn a_signal_undoes_the_seeder_that_runs_and_closes_the_app() {
    let mut lab = Lab::holding(shop()).await;
    let seed = Seed::on(&lab);
    let printed = seed.run("stopped", 143);
    assert_eq!(seeded(&printed), told(&[("france", 1)]), "{printed}");
    let end = last_event(&printed);
    assert_eq!(end["message"], "seed stopped", "{printed}");
    assert_eq!(
        (&end["signal"], &end["seeder"]),
        (&"SIGTERM".into(), &"stopped".into())
    );
    assert_eq!((&end["done"], &end["left"]), (&1.into(), &2.into()));
    assert_eq!(events(&printed, "port closed").len(), 1, "{printed}");
    assert_eq!(lab.codes().await, ["fr"]);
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
    let running = seed.start("shop");
    lab.until_true(
        "EXISTS (SELECT FROM pg_stat_activity WHERE datname = current_database() \
         AND application_name = 'nestrs seed' AND wait_event_type = 'Lock')",
    )
    .await;
    running.signal("INT");
    let printed = running.exits(130);
    unbegun(&printed, "SIGINT");
    assert_eq!(printed.lines().count(), 1, "it booted: {printed}");
    run(&mut holder, "ROLLBACK").await;
    assert!(lab.codes().await.is_empty());
}
