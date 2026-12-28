//! `src/service.rs` in process: a `#[crud]` create a grant's `.fields` refuses
//! answers `403` on HTTP and GraphQL, naming the input's field by its client's
//! spelling, on a pool whose every acquire is refused, so an attempt at a statement
//! would answer its `500`; a service's `?` on the same refusal; the id a `#[crud]`
//! operation looks for, whichever system drew it, refused before any load where it is
//! no UUID; and a `#[crud]` resolver's operations served under the nouns its block
//! writes.

use std::sync::Arc;

use nest_rs_authz::{AbilityBuilder, AbilityFactory, Action, AuthzGuard};
use nest_rs_core::{code, injectable, module};
use nest_rs_graphql::{GraphqlConfig, GraphqlModule, GraphqlView, resolver};
use nest_rs_http::{EndpointGuards, StatusCode, controller};
use nest_rs_seaorm::{
    Creatable, CrudService, Deletable, SeaOrmDatabaseModule, ServiceError, Updatable, expose,
};
use nest_rs_testing::{LogCapture, TestApp};
use sea_orm::Set;
use serde_json::{Value, json};

use crate::always_authenticated::AlwaysAuthenticated;

mod note {
    use super::*;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Note", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose(input(create, update))]
        pub title: String,
        #[sea_orm(column_name = "review_state")]
        #[expose(input(create))]
        pub status: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[injectable]
#[derive(Default)]
struct NotesService;

impl CrudService for NotesService {
    type Entity = note::Entity;
}

impl Creatable for NotesService {
    type Create = note::CreateNote;
}

impl Updatable for NotesService {
    type Update = note::UpdateNote;
}

impl Deletable for NotesService {}

impl NotesService {
    /// A body naming a column of its own, past `#[crud]`'s input.
    async fn stamp(&self) -> Result<(), ServiceError> {
        let active = note::ActiveModel {
            id: Set(sea_orm::prelude::Uuid::now_v7()),
            status: Set("reviewed".to_owned()),
            ..Default::default()
        };
        self.create_from_active(active).await?;
        Ok(())
    }
}

/// Writes the title of a note, and nothing else of one.
#[injectable]
#[derive(Default)]
struct TitlesOnly;

impl AbilityFactory for TitlesOnly {
    type Actor = crate::Anyone;

    fn define(&self, _actor: &crate::Anyone, ab: &mut AbilityBuilder) {
        for action in [Action::Read, Action::Update, Action::Delete] {
            ab.can(action, note::Entity);
        }
        ab.can(Action::Create, note::Entity)
            .fields([note::Column::Title]);
    }
}

#[controller(path = "/notes")]
#[use_guards(AlwaysAuthenticated, AuthzGuard<TitlesOnly>)]
struct NotesController {
    #[inject]
    svc: Arc<NotesService>,
}

#[nest_rs_http::crud(service = NotesService, ops = [create, get, update, delete])]
impl NotesController {}

#[controller(path = "/stamps")]
#[use_guards(AlwaysAuthenticated, AuthzGuard<TitlesOnly>)]
struct StampsController {
    #[inject]
    svc: Arc<NotesService>,
}

#[nest_rs_http::routes]
impl StampsController {
    #[post("/")]
    #[authorize(nest_rs_authz::Create, note::Entity)]
    async fn stamp(&self) -> Result<(), ServiceError> {
        self.svc.stamp().await
    }
}

#[resolver]
struct NotesResolver {
    #[inject]
    svc: Arc<NotesService>,
}

#[nest_rs_graphql::crud(service = NotesService, ops = [list, create, get])]
impl NotesResolver {}

#[resolver]
struct StatusResolver {
    #[inject]
    svc: Arc<NotesService>,
}

#[nest_rs_graphql::crud(
    service = NotesService,
    singular = "status",
    plural = "statuses",
    ops = [list, create, get],
)]
impl StatusResolver {}

#[module(
    imports = [
        SeaOrmDatabaseModule,
        GraphqlModule::for_root(GraphqlConfig::default()),
    ],
    providers = [
        NotesService,
        TitlesOnly,
        AuthzGuard<TitlesOnly>,
        AlwaysAuthenticated,
        EndpointGuards<GraphqlView, (AlwaysAuthenticated, AuthzGuard<TitlesOnly>)>,
        NotesController,
        StampsController,
        NotesResolver,
        StatusResolver,
    ],
)]
struct NotesModule;

async fn boot() -> TestApp {
    crate::over_a_pool_refusing_every_acquire()
        .await
        .module::<NotesModule>()
        .build()
        .await
        .expect("the app boots: the server's absence is a runtime fact")
}

async fn graphql(app: &TestApp, query: &str) -> Value {
    app.http()
        .post("/graphql")
        .body_json(&json!({ "query": query }))
        .send()
        .await
        .json()
        .await
        .value()
        .deserialize()
}

#[tokio::test]
async fn a_crud_create_on_http_names_the_field_its_grant_withholds() {
    let logs = LogCapture::install();
    let app = boot().await;

    let res = app
        .http()
        .post("/notes")
        .body_json(&json!({ "title": "minutes", "status": "secret-value" }))
        .send()
        .await;

    res.assert_status(StatusCode::FORBIDDEN);
    let body: Value = res.json().await.value().deserialize();
    assert_eq!(body["code"], code::FORBIDDEN.as_str(), "{body}");
    assert_eq!(
        body["errors"],
        json!({ "status": [{ "code": "forbidden" }] }),
        "the field as the client spells it, never the column's name: {body}",
    );
    let said = body.to_string();
    assert!(!said.contains("review_state"), "{said}");
    assert!(!said.contains("secret-value"), "{said}");

    let event = logs.expect_one(
        nest_rs_seaorm::target::ORM,
        "access denied — a column the caller's grants withhold",
    );
    assert_eq!(event.level, "warn");
    assert!(!event.quotes("secret-value"), "{event:#?}");
}

#[tokio::test]
async fn a_crud_create_on_graphql_names_the_field_its_grant_withholds() {
    let app = boot().await;

    let body: Value = app
        .http()
        .post("/graphql")
        .body_json(&json!({
            "query": r#"mutation { createNote(input: { title: "minutes", status: "secret-value" }) { id } }"#,
        }))
        .send()
        .await
        .json()
        .await
        .value()
        .deserialize();

    let error = &body["errors"][0];
    assert_eq!(error["message"], "forbidden", "{body}");
    assert_eq!(
        error["extensions"]["code"],
        code::FORBIDDEN.as_str(),
        "{body}"
    );
    assert_eq!(
        error["extensions"]["errors"],
        json!({ "status": [{ "code": "forbidden" }] }),
        "{body}",
    );
    assert!(!body.to_string().contains("secret-value"), "{body}");
}

/// A body answering `ServiceError` reads the same class, its `?` the whole
/// conversion, and names the column as the table does: no input names it for it.
#[tokio::test]
async fn a_services_write_answers_forbidden_naming_the_column() {
    let app = boot().await;

    let res = app.http().post("/stamps").send().await;

    res.assert_status(StatusCode::FORBIDDEN);
    let body: Value = res.json().await.value().deserialize();
    assert_eq!(body["code"], code::FORBIDDEN.as_str(), "{body}");
    assert_eq!(
        body["detail"], "the caller may not write review_state",
        "{body}"
    );
}

/// A `#[crud]` route looks for the row, which this pool has no server to answer.
#[tokio::test]
async fn a_crud_route_reads_an_id_of_any_version() {
    let app = boot().await;
    let of_another_system = "67e55044-10b1-426f-9247-bb680e5fe0c8";
    for (id, status) in [
        (of_another_system, StatusCode::INTERNAL_SERVER_ERROR),
        ("not-a-uuid", StatusCode::BAD_REQUEST),
    ] {
        let note = format!("/notes/{id}");
        let title = json!({ "title": "minutes" });
        for asked in [
            app.http().get(&note),
            app.http().put(&note).body_json(&title),
            app.http().delete(&note),
        ] {
            asked.send().await.assert_status(status);
        }
    }
}

/// A `#[crud]` id argument is GraphQL's `ID`, as a reply and a write's input carry
/// it, and one that is no UUID is refused before any load, in the framework's
/// sentence, quoting nothing it was sent.
#[tokio::test]
async fn a_crud_id_argument_is_graphql_s_id_held_to_a_uuid() {
    let app = boot().await;

    let typed = graphql(
        &app,
        r#"{ __type(name: "Query") { fields { name args { name type { kind ofType { name } } } } } }"#,
    )
    .await;
    let field = typed["data"]["__type"]["fields"]
        .as_array()
        .expect("the root's fields")
        .iter()
        .find(|field| field["name"] == "note")
        .expect("the get operation");
    assert_eq!(field["args"][0]["name"], "id", "{typed}");
    assert_eq!(field["args"][0]["type"]["kind"], "NON_NULL", "{typed}");
    assert_eq!(field["args"][0]["type"]["ofType"]["name"], "ID", "{typed}");

    let refused = graphql(&app, r#"{ note(id: "67e55044-not-a-uuid") { id } }"#).await;
    let error = &refused["errors"][0];
    assert_eq!(
        error["extensions"]["code"],
        code::INVALID_ARGUMENT.as_str(),
        "{refused}"
    );
    assert_eq!(error["message"], "id must be a UUID", "{refused}");
    assert!(
        !refused.to_string().contains("67e55044"),
        "quotes the value: {refused}"
    );
}

#[tokio::test]
async fn a_crud_resolver_serves_its_operations_under_the_nouns_its_block_writes() {
    let app = boot().await;

    let served = graphql(
        &app,
        "{ __schema { queryType { fields { name } } mutationType { fields { name } } } }",
    )
    .await;

    let schema = &served["data"]["__schema"];
    let names: Vec<&str> = [&schema["queryType"], &schema["mutationType"]]
        .into_iter()
        .flat_map(|root| root["fields"].as_array().expect("the root's fields"))
        .filter_map(|field| field["name"].as_str())
        .collect();
    for name in ["statuses", "status", "createStatus"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    for read_off_the_host in ["statu", "createStatu"] {
        assert!(!names.contains(&read_off_the_host), "{names:?}");
    }
}
