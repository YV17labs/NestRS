//! Covers `src/seed/`: the rows a factory makes, in a test.

use std::net::IpAddr;

use nest_rs_config::Config as _;
use nest_rs_core::Secret;
use nest_rs_database::__private::{
    DatabaseConfig, DatabasePool, Date, Decimal, Json, LocalDateTime, Time, Timestamp,
};
use nest_rs_orm::__private::{Fake, Repo, RepoError, factory};
use nest_rs_orm_macros::{column_enum, column_group, entity};
use uuid::Uuid;

use crate::blog::{Failed, For, unit};
use crate::child::{Folder, MARKER, given_words};
use crate::lab::Lab;
use crate::press::{Label, LabelFactory, NewOrg, Org, OrgFactory, press};

/// What `body` answers in a unit of system work on `pool`, kept where it is `Ok`.
async fn on<T: Send>(
    pool: DatabasePool,
    body: impl Future<Output = Result<T, RepoError>> + Send,
) -> Result<T, RepoError> {
    unit(pool, For::Job, body).await.map_err(|met| match met {
        Failed::Repo(met) => met,
        Failed::Unit(met) => panic!("{met}"),
    })
}

impl Lab {
    /// What `body` makes in a unit of system work, kept.
    pub(crate) async fn made<T: Send>(
        &self,
        body: impl Future<Output = Result<T, RepoError>> + Send,
    ) -> Result<T, RepoError> {
        on(self.pool(), body).await
    }
}

#[tokio::test]
async fn a_factory_makes_the_rows_its_definition_says() {
    let mut lab = Lab::holding(press()).await;
    let labels = LabelFactory::new()
        .each(|label, n| match n {
            1 => label.set(Label::slug, "second").set(Label::color, None),
            _ => label.set_if_some(Label::color, (n == 2).then_some("blue".to_owned())),
        })
        .red()
        .insert_many(4);
    let labels = lab.made(labels).await.expect("four labels");
    let colors: Vec<_> = labels.iter().map(|label| label.color.as_deref()).collect();
    assert_eq!(colors, [Some("red"), None, Some("blue"), Some("red")]);
    assert_eq!(labels[1].slug, "second");
    assert!(labels[0].slug.ends_with("-0") && labels[3].slug.ends_with("-3"));

    // Another call on the table, whose names are none of the first's.
    let one = lab.made(LabelFactory::new().insert()).await;
    let one = one.expect("a label");
    assert_eq!(one.color, None);
    assert!(one.slug.ends_with("-1000000"), "{}", one.slug);
    let held = lab
        .rows::<(i64,)>("SELECT id FROM press.label ORDER BY id")
        .await;
    let made = labels.iter().chain([&one]).map(|label| (label.id,));
    assert_eq!(held, made.collect::<Vec<_>>());
}

#[tokio::test]
async fn a_row_refused_is_told_by_its_place_and_none_is_kept() {
    let mut lab = Lab::holding(press()).await;
    let long = LabelFactory::new().each(|label, n| {
        let long = (n == 2).then(|| Some("a color no column of twenty holds".to_owned()));
        label.set_if_some(Label::color, long)
    });
    let refused = lab.made(long.insert_many(4)).await.expect_err("it is cut");
    let RepoError::Rejected(met) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(met.row(), Some(2));
    let twice = LabelFactory::new().set(Label::slug, "same").insert_many(2);
    let refused = lab.made(twice).await.expect_err("one slug");
    assert!(
        matches!(refused, RepoError::UniqueViolation(_)),
        "{refused:?}"
    );
    assert!(lab.is("NOT EXISTS (SELECT FROM press.label)").await);

    let none = lab.made(LabelFactory::new().insert_many(0)).await;
    assert!(none.expect("nothing to make").is_empty());
    let many = lab.made(LabelFactory::new().insert_many(1_000_001)).await;
    let many = many.expect_err("more than a call makes").to_string();
    assert_eq!(many, "`LabelFactory` makes a million rows a call at most");
}

/// Makes an org's name up otherwise than [`OrgFactory`].
#[factory(Org)]
struct RenamedOrgFactory;

impl RenamedOrgFactory {
    fn definition(fake: &mut Fake) -> NewOrg {
        let (first, second) = (fake.word(), fake.city());
        NewOrg {
            name: format!("{first} {second}"),
        }
    }
}

/// The test whose rows another reads, where it starts it: how many, by which factory.
#[tokio::test]
async fn a_press() {
    let words = given_words();
    let [factory, count] = &words[..] else {
        return;
    };
    println!("\n{MARKER}");
    let pool = DatabasePool::new(&DatabaseConfig::load().expect("its URL")).expect("it takes it");
    let count = count.parse().expect("a count");
    let made = on(pool, async {
        let first = match factory.as_str() {
            "org" => OrgFactory::new().insert_many(count).await?,
            _ => RenamedOrgFactory::new().insert_many(count).await?,
        };
        for org in first.iter().chain(&OrgFactory::new().insert_many(1).await?) {
            println!("{} {}", org.id, org.name);
        }
        // Nothing of it stays, for the next to make them again.
        Err::<(), _>(RepoError::NotFound)
    });
    assert!(made.await.is_err());
}

#[tokio::test]
async fn the_same_test_makes_the_same_rows() {
    let lab = Lab::holding(press()).await;
    let run = |words: &str| {
        let test = Folder::new(&[]).on(lab.url()).words(words);
        let printed = test.start_test("factory::a_press").exits(0);
        let lines = printed.lines().filter(|line| line.contains('-'));
        let lines = lines.map(|line| line.split_once(' ').expect("a key and a name"));
        let rows = lines.map(|(id, name)| (id.parse().expect("a key"), name.to_owned()));
        rows.collect::<Vec<(Uuid, String)>>()
    };
    let three = run("org 3");
    assert_eq!(three.len(), 4, "{three:?}");
    assert!(three[..3].is_sorted(), "the keys go by the rows: {three:?}");
    assert!(three.iter().all(|(id, _)| id.get_version_num() == 7));
    assert_eq!(run("org 3"), three);

    let five = run("org 5");
    assert_eq!(five[..3], three[..3], "a count raised moves no row");
    assert_eq!(five[5], three[3], "nor one of the next call");

    let keys = |rows: &[(Uuid, String)]| rows.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    let renamed = run("renamed 3");
    assert_eq!(keys(&renamed), keys(&three));
    assert_ne!(renamed[0].1, three[0].1);
}

#[column_enum]
enum Mood {
    Calm,
    Cross,
}

#[column_group]
struct Address {
    street: String,
    city: String,
    postcode: Option<String>,
}

/// A value of each type a column holds.
#[entity]
struct Person {
    id: i32,
    name: String,
    password: Secret<String>,
    age: i16,
    votes: i64,
    score: f64,
    ratio: f32,
    mood: Mood,
    active: bool,
    balance: Decimal,
    born_on: Date,
    wakes_at: Time,
    starts_at: LocalDateTime,
    seen_at: Timestamp,
    from_ip: IpAddr,
    avatar: Vec<u8>,
    token: Uuid,
    words: Vec<String>,
    settings: Json<Vec<String>>,
    home: Address,
    work: Option<Address>,
}

#[factory(Person)]
struct PersonFactory;

impl PersonFactory {
    fn definition(fake: &mut Fake) -> NewPerson {
        NewPerson {
            name: fake.name(),
            password: fake.word().into(),
            age: fake.number(18..=99),
            votes: fake.serial(),
            score: fake.fraction(),
            ratio: fake.fraction() as f32,
            mood: fake.pick([Mood::Calm, Mood::Cross]),
            active: fake.boolean(80),
            balance: fake.amount(-500..=500),
            born_on: fake.date(1950..=2005),
            wakes_at: fake.time(),
            starts_at: fake.local_date_time(2026..=2027),
            seen_at: fake.past_days(30),
            from_ip: fake.ip(),
            avatar: fake.bytes(16),
            token: fake.uuid(),
            words: vec![fake.word(), fake.word()],
            settings: Json(vec![fake.word()]),
            home: Address {
                street: fake.street(),
                city: fake.city(),
                postcode: Some(fake.postcode()),
            },
            work: None,
        }
    }
}

#[tokio::test]
async fn a_definition_fills_a_column_of_each_type() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE person (id int GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
         name text NOT NULL, password text NOT NULL, age int2 NOT NULL, votes int8 NOT NULL, \
         score float8 NOT NULL, ratio float4 NOT NULL, mood text NOT NULL, active bool NOT NULL, \
         balance numeric NOT NULL, born_on date NOT NULL, wakes_at time NOT NULL, \
         starts_at timestamp NOT NULL, seen_at timestamptz NOT NULL, from_ip inet NOT NULL, \
         avatar bytea NOT NULL, token uuid NOT NULL, words text[] NOT NULL, \
         settings jsonb NOT NULL, home_street text NOT NULL, home_city text NOT NULL, \
         home_postcode text, work_street text, work_city text, work_postcode text)",
    )
    .await;
    let made = lab.made(async {
        let made = PersonFactory::new()
            .set(Person::home.city, "Lyon")
            .insert_many(30)
            .await?;
        Ok((
            made,
            Repo::<Person>::unscoped()
                .order_by(Person::id.asc())
                .all()
                .await?,
        ))
    });
    let (made, held) = made.await.expect("thirty people");
    assert!(made.iter().zip(1..).all(|(person, id)| person.id == id));
    assert_eq!(format!("{made:?}"), format!("{held:?}"));
    assert!(
        made.iter()
            .all(|person| person.home.city == "Lyon" && !person.home.street.is_empty())
    );
    assert!(made.iter().any(|person| person.mood == Mood::Cross));
}
