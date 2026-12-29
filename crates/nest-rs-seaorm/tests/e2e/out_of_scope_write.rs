//! A write whose values put its row out of its caller's scope, over a unique key the row's
//! tenant shares: what it answers is the same whether another tenant holds the key's value or
//! not, through `Creatable`, `Repo` and `#[crud]` on HTTP and GraphQL, under one policy and
//! under two.

use std::sync::Arc;

use nest_rs_authz::__private::install_ability;
use nest_rs_authz::{Ability, AbilityBuilder, AbilityFactory, AbilityGuard, Action, with_ability};
use nest_rs_core::{injectable, module};
use nest_rs_database::__private::with_request_executor;
use nest_rs_graphql::{GraphqlConfig, GraphqlModule, GraphqlView, resolver};
use nest_rs_http::{EndpointGuards, Method, controller};
use nest_rs_seaorm::__private::SeaOrmExecutor;
use nest_rs_seaorm::{Creatable, CrudService, Repo, RepoError, SeaOrmDatabaseModule, Updatable};
use nest_rs_testing::{EphemeralDatabase, TestApp};
use sea_orm::{DatabaseConnection, EntityTrait, IntoActiveModel, Set};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::always_authenticated::AlwaysAuthenticated;
use crate::harness::{ProbeMigrator, ProbeTables};

mod page {
    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Page", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "pages")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose(input(create, update))]
        pub org_id: i32,
        #[expose(input(create, update))]
        pub slug: String,
        pub deleted_at: Option<DateTimeWithTimeZone>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

struct Pages;

impl ProbeTables for Pages {
    fn ddl() -> String {
        "CREATE TABLE pages (
            id UUID PRIMARY KEY,
            org_id INT NOT NULL,
            slug TEXT NOT NULL,
            deleted_at TIMESTAMPTZ,
            UNIQUE (org_id, slug)
        );"
        .to_owned()
    }
}

/// The slug org 2 holds, and one nobody does.
const SLUGS: [&str; 2] = ["theirs", "free"];

fn page(org_id: i32, slug: &str) -> page::ActiveModel {
    page::ActiveModel {
        id: Set(Uuid::now_v7()),
        org_id: Set(org_id),
        slug: Set(slug.to_owned()),
        deleted_at: Set(None),
    }
}

/// A page of org 1's, beside the one org 2 holds.
async fn seeded(conn: &DatabaseConnection) -> page::Model {
    let theirs = page::Entity::insert(page(2, SLUGS[0])).exec(conn);
    theirs.await.expect("seed a page of org 2");
    let mine = page::Entity::insert(page(1, "mine")).exec_with_returning(conn);
    mine.await.expect("seed a page of org 1")
}

#[injectable]
#[derive(Default)]
struct PagesService;

impl CrudService for PagesService {
    type Entity = page::Entity;
}

impl Creatable for PagesService {
    type Create = page::CreatePage;
}

impl Updatable for PagesService {
    type Update = page::UpdatePage;
}

/// What org 1 may do: every action on its own pages.
fn of_org_one(ab: &mut AbilityBuilder) {
    ab.can(Action::Manage, page::Entity)
        .when(|p| p.eq(page::Column::OrgId, 1));
}

#[injectable]
#[derive(Default)]
struct OrgOne;

impl AbilityFactory for OrgOne {
    type Actor = crate::Anyone;

    fn define(&self, _actor: &crate::Anyone, ab: &mut AbilityBuilder) {
        of_org_one(ab);
    }
}

/// A policy with nothing to say of whose page it is.
#[injectable]
#[derive(Default)]
struct EveryPage;

impl AbilityFactory for EveryPage {
    type Actor = crate::Anyone;

    fn define(&self, _actor: &crate::Anyone, ab: &mut AbilityBuilder) {
        ab.can(Action::Manage, page::Entity);
    }
}

#[controller(path = "/pages")]
#[use_guards(AlwaysAuthenticated, AbilityGuard<OrgOne>)]
struct PagesController {
    #[inject]
    svc: Arc<PagesService>,
}

#[nest_rs_http::crud(service = PagesService, ops = [create, update])]
impl PagesController {}

/// The same routes under two policies.
#[controller(path = "/twice/pages")]
#[use_guards(AlwaysAuthenticated, AbilityGuard<EveryPage>, AbilityGuard<OrgOne>)]
struct TwicePagesController {
    #[inject]
    svc: Arc<PagesService>,
}

#[nest_rs_http::crud(service = PagesService, ops = [create, update])]
impl TwicePagesController {}

#[resolver]
struct PagesResolver {
    #[inject]
    svc: Arc<PagesService>,
}

#[nest_rs_graphql::crud(service = PagesService, ops = [get, create, update])]
impl PagesResolver {}

#[module(
    imports = [SeaOrmDatabaseModule, GraphqlModule::for_root(GraphqlConfig::default())],
    providers = [
        PagesService,
        OrgOne,
        EveryPage,
        AbilityGuard<OrgOne>,
        AbilityGuard<EveryPage>,
        AlwaysAuthenticated,
        EndpointGuards<GraphqlView, (AlwaysAuthenticated, AbilityGuard<OrgOne>)>,
        PagesController,
        TwicePagesController,
        PagesResolver,
    ],
)]
struct OnePolicyModule;

#[module(
    imports = [SeaOrmDatabaseModule, GraphqlModule::for_root(GraphqlConfig::default())],
    providers = [
        PagesService,
        OrgOne,
        EveryPage,
        AbilityGuard<OrgOne>,
        AbilityGuard<EveryPage>,
        AlwaysAuthenticated,
        EndpointGuards<
            GraphqlView,
            (AlwaysAuthenticated, AbilityGuard<EveryPage>, AbilityGuard<OrgOne>),
        >,
        PagesResolver,
    ],
)]
struct TwoPoliciesModule;

/// A response's status and the document it carries.
async fn answered(app: &TestApp, method: Method, path: &str, body: &Value) -> String {
    let sent = app.http().request(method, path).body_json(body).send();
    let response = sent.await.0;
    let status = response.status();
    let body = response.into_body().into_string().await.expect("a body");
    format!("{status} {body}")
}

#[tokio::test]
async fn a_crud_write_out_of_its_callers_scope_tells_no_key_held_there() {
    let create = "mutation($input: CreatePage!) { createPage(input: $input) { id } }";
    let update =
        "mutation($id: ID!, $input: UpdatePage!) { updatePage(id: $id, input: $input) { id } }";
    let one = TestApp::builder().module::<OnePolicyModule>();
    let one = one.ephemeral_database::<ProbeMigrator<Pages>>().build();
    let two = TestApp::builder().module::<TwoPoliciesModule>();
    let two = two.ephemeral_database::<ProbeMigrator<Pages>>().build();
    for (app, prefixes) in [
        (one.await.expect("boots"), &["/pages", "/twice/pages"][..]),
        (two.await.expect("boots"), &[][..]),
    ] {
        let conn = app.container().get::<DatabaseConnection>().expect("a pool");
        let id = seeded(&conn).await.id;
        let mut answers = Vec::new();
        for slug in SLUGS {
            let mut of_slug = Vec::new();
            let input = json!({ "org_id": 2, "slug": slug });
            for prefix in prefixes {
                of_slug.push(answered(&app, Method::POST, prefix, &input).await);
                let row = format!("{prefix}/{id}");
                of_slug.push(answered(&app, Method::PUT, &row, &input).await);
            }
            let input = json!({ "orgId": 2, "slug": slug });
            for query in [create, update] {
                let sent =
                    json!({ "query": query, "variables": { "id": id, "input": input.clone() } });
                of_slug.push(answered(&app, Method::POST, "/graphql", &sent).await);
            }
            answers.push(of_slug);
        }
        assert_eq!(answers[0], answers[1], "org 2's slug, then a free one");
        for answer in &answers[0] {
            assert!(answer.to_lowercase().contains("forbidden"), "{answer}");
        }
    }
}

/// The ability org 1's caller holds, alone or beside another policy's.
fn caller(rules: impl FnOnce(&mut AbilityBuilder)) -> Arc<Ability> {
    let mut ab = AbilityBuilder::new();
    rules(&mut ab);
    Arc::new(ab.build().expect("valid rules"))
}

/// `work` in a request on the pool, under `policy` alone or beside one that asks nothing.
async fn under<T>(
    conn: &DatabaseConnection,
    policy: Arc<Ability>,
    beside: bool,
    work: impl Future<Output = T>,
) -> T {
    let every = caller(|ab| drop(ab.can(Action::Manage, page::Entity)));
    let held = async {
        if beside {
            install_ability(every, with_ability(policy, work)).await
        } else {
            install_ability(policy, work).await
        }
    };
    with_request_executor(SeaOrmExecutor::Pool(conn.clone()).into(), held).await
}

/// Each write of `mine`, or of a page beside it, that puts it in org 2 by `slug`.
async fn moved(write: &str, mine: page::Model, slug: &str) -> Result<(), RepoError> {
    let mut changed = mine.clone().into_active_model();
    changed.org_id = Set(2);
    changed.slug = Set(slug.to_owned());
    match write {
        "create" => {
            let created = PagesService.create_from_active(page(2, slug));
            created.await.map(drop)
        }
        "copy" => {
            let copy = page::Model {
                id: Uuid::now_v7(),
                org_id: 2,
                slug: slug.to_owned(),
                ..mine
            };
            let created = PagesService.create_from_active(copy.into_active_model());
            created.await.map(drop)
        }
        "update" => Repo::<page::Entity>::update(changed).await.map(drop),
        "soft delete" => Repo::<page::Entity>::soft_delete(changed, page::Column::DeletedAt).await,
        write => unreachable!("{write}"),
    }
}

/// Nor whether the row an update names is there.
#[tokio::test]
async fn a_write_out_of_its_callers_scope_tells_no_key_held_there() {
    let own = EphemeralDatabase::create::<ProbeMigrator<Pages>>().await;
    let own = own.expect("a database of the test's own");
    let conn = DatabaseConnection::clone(&own.connection());
    let mine = seeded(&conn).await;
    let absent = page::Model {
        id: Uuid::now_v7(),
        ..mine.clone()
    };
    let equal = || caller(of_org_one);
    let listed = || {
        caller(|ab| {
            ab.can(Action::Manage, page::Entity)
                .when(|p| p.eq(page::Column::OrgId, 1));
            ab.can(Action::Manage, page::Entity)
                .when(|p| p.is_in(page::Column::OrgId, [1, 3]))
                .when(|p| p.ne(page::Column::Slug, ""));
        })
    };

    let mut told = Vec::new();
    for write in ["create", "copy", "update", "soft delete"] {
        for (rules, policy) in [("eq", equal as fn() -> Arc<Ability>), ("in", listed)] {
            for beside in [false, true] {
                let mut answers = Vec::new();
                for (row, slug) in [(&mine, SLUGS[0]), (&mine, SLUGS[1]), (&absent, SLUGS[1])] {
                    let moving = moved(write, row.clone(), slug);
                    let answer = under(&conn, policy(), beside, moving).await;
                    answers.push(format!("{answer:?}"));
                }
                let alike = answers.iter().all(|answer| *answer == answers[0]);
                if !alike || !answers[0].contains("Forbidden") {
                    told.push(format!("{write} {rules} beside={beside}: {answers:?}"));
                }
            }
        }
    }
    assert!(told.is_empty(), "{told:#?}");
}

/// An office in the state of its tenant, sent as a text in one column and as a label in the other.
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "the shape under test: `rs_type = \"Enum\"` expands to a type name"
)]
mod office {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Copy, Debug, PartialEq, EnumIter, DeriveActiveEnum)]
    #[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "us_state")]
    pub(super) enum AsText {
        #[sea_orm(string_value = "WA")]
        Wa,
        #[sea_orm(string_value = "VA")]
        Va,
    }

    #[derive(Clone, Copy, Debug, PartialEq, EnumIter, DeriveActiveEnum)]
    #[sea_orm(rs_type = "Enum", db_type = "Enum", enum_name = "us_state")]
    pub(super) enum AsLabel {
        #[sea_orm(string_value = "WA")]
        Wa,
        #[sea_orm(string_value = "VA")]
        Va,
    }

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "offices")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub as_text: AsText,
        pub as_label: AsLabel,
        pub slug: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

struct Offices;

impl ProbeTables for Offices {
    fn ddl() -> String {
        "CREATE TYPE us_state AS ENUM ('VA', 'WA');
        CREATE TABLE offices (
            id UUID PRIMARY KEY,
            as_text us_state NOT NULL,
            as_label us_state NOT NULL,
            slug TEXT NOT NULL,
            UNIQUE (as_text, slug),
            UNIQUE (as_label, slug)
        );"
        .to_owned()
    }
}

struct OfficesService;

impl CrudService for OfficesService {
    type Entity = office::Entity;
}

struct CreateOffice;

impl nest_rs_seaorm::CreateModel<office::Entity> for CreateOffice {
    fn into_active_model(self) -> office::ActiveModel {
        unreachable!("the suite hands an active model")
    }
}

impl Creatable for OfficesService {
    type Create = CreateOffice;
}

/// A collation may read `WA` as `VA`; an enum never does.
#[tokio::test]
async fn a_tenant_kept_as_an_enum_tells_no_key_held_there() {
    use office::{AsLabel, AsText, Column};
    let own = EphemeralDatabase::create::<ProbeMigrator<Offices>>().await;
    let own = own.expect("a database of the test's own");
    let conn = DatabaseConnection::clone(&own.connection());
    let office = |as_text, as_label, slug: &str| office::ActiveModel {
        id: Set(Uuid::now_v7()),
        as_text: Set(as_text),
        as_label: Set(as_label),
        slug: Set(slug.to_owned()),
    };
    let theirs = office(AsText::Wa, AsLabel::Wa, SLUGS[0]);
    let theirs = office::Entity::insert(theirs).exec(&conn);
    theirs.await.expect("seed an office of Washington");
    let mine = office(AsText::Va, AsLabel::Va, "mine");
    let mine = office::Entity::insert(mine).exec_with_returning(&conn);
    let mine = mine.await.expect("seed an office of Virginia");

    for (column, as_text, as_label) in [
        (Column::AsText, AsText::Wa, AsLabel::Va),
        (Column::AsLabel, AsText::Va, AsLabel::Wa),
    ] {
        let of_virginia = || {
            caller(|ab| {
                let mine = ab.can(Action::Manage, office::Entity);
                match column {
                    Column::AsText => mine.when(|p| p.eq(column, AsText::Va)),
                    _ => mine.when(|p| p.eq(column, AsLabel::Va)),
                };
            })
        };
        for slug in SLUGS {
            let created = OfficesService.create_from_active(office(as_text, as_label, slug));
            let created = under(&conn, of_virginia(), false, created).await;
            let mut moved = office(as_text, as_label, slug);
            moved.id = Set(mine.id);
            let updated = Repo::<office::Entity>::update(moved);
            let updated = under(&conn, of_virginia(), false, updated).await;
            for answer in [created, updated] {
                assert!(
                    matches!(answer, Err(RepoError::Forbidden { .. })),
                    "{column:?} {slug}: {answer:?}"
                );
            }
        }
    }
}

/// A row whose database and hook hold equal what Rust reads as two texts.
#[expect(
    clippy::disallowed_methods,
    reason = "the column under test: `save_as` expands to a cast"
)]
mod desk {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "desks")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub org: Option<String>,
        #[sea_orm(select_as = "text", save_as = "inet")]
        pub address: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    #[async_trait::async_trait]
    impl ActiveModelBehavior for ActiveModel {
        async fn before_save<C: ConnectionTrait>(mut self, _: &C, _: bool) -> Result<Self, DbErr> {
            if self.org == sea_orm::Set(Some("own".to_owned())) {
                self.org = sea_orm::Set(Some("acme1".to_owned()));
            }
            Ok(self)
        }
    }
}

struct Desks;

impl ProbeTables for Desks {
    fn ddl() -> String {
        "CREATE COLLATION caseless (provider = icu, locale = 'und-u-kn-ks-level2', deterministic = false);
        CREATE TABLE desks (
            id UUID PRIMARY KEY,
            org TEXT COLLATE caseless NOT NULL,
            address INET NOT NULL
        );
        CREATE FUNCTION desks_fill_org() RETURNS trigger AS $$
        BEGIN
            NEW.org := coalesce(NEW.org, 'acme1');
            RETURN NEW;
        END;
        $$ LANGUAGE plpgsql;
        CREATE TRIGGER fill_org BEFORE INSERT ON desks
            FOR EACH ROW EXECUTE FUNCTION desks_fill_org();"
            .to_owned()
    }
}

struct DesksService;

impl CrudService for DesksService {
    type Entity = desk::Entity;
}

struct CreateDesk;

impl nest_rs_seaorm::CreateModel<desk::Entity> for CreateDesk {
    fn into_active_model(self) -> desk::ActiveModel {
        unreachable!("the suite hands an active model")
    }
}

impl Creatable for DesksService {
    type Create = CreateDesk;
}

/// Judged before it is sent, a write is refused only where the database would refuse it too: its
/// collation, its type, its hook and its trigger have their say.
#[tokio::test]
async fn a_write_its_database_holds_in_scope_lands() {
    let own = EphemeralDatabase::create::<ProbeMigrator<Desks>>().await;
    let own = own.expect("a database of the test's own");
    let conn = DatabaseConnection::clone(&own.connection());
    let of_acme = || {
        caller(|ab| {
            ab.can(Action::Manage, desk::Entity).when(|p| {
                p.all([
                    p.eq(desk::Column::Org, "acme1"),
                    p.is_in(desk::Column::Address, ["10.0.0.1", "10.0.0.2"]),
                ])
            });
        })
    };
    let desk = |id: Uuid, org: Option<&str>, address: &str| desk::ActiveModel {
        id: Set(id),
        org: Set(org.map(str::to_owned)),
        address: Set(address.to_owned()),
    };

    for (org, address) in [
        (Some("acme1"), "10.0.0.2"),
        (Some("ACME1"), "10.0.0.1"),
        (Some("acme01"), "10.0.0.1"),
        (Some("own"), "10.0.0.1"),
        (Some("acme1"), "10.0.0.1/32"),
        (None, "10.0.0.1"),
    ] {
        let id = Uuid::now_v7();
        let created = DesksService.create_from_active(desk(id, org, address));
        let created = under(&conn, of_acme(), false, created).await;
        created.unwrap_or_else(|refused| panic!("create {org:?} {address}: {refused}"));
        if org.is_some() {
            let updated = Repo::<desk::Entity>::update(desk(id, org, address));
            let updated = under(&conn, of_acme(), false, updated).await;
            updated.unwrap_or_else(|refused| panic!("update {org:?} {address}: {refused}"));
        }
    }
    let elsewhere = desk(Uuid::now_v7(), Some("globex"), "10.0.0.1");
    let elsewhere = DesksService.create_from_active(elsewhere);
    let refused = under(&conn, of_acme(), false, elsewhere).await;
    assert!(
        matches!(refused, Err(RepoError::Forbidden { .. })),
        "{refused:?}"
    );
}
