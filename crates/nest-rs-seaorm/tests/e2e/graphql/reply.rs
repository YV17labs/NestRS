//! What a `#[crud]` update's reply shows of its row, over live Postgres: the row passed its
//! write's condition, not a read's, so the grants judge it as they judge a read's row, and where
//! no pair of two policies' grants is one the row decides, it shows what every grant shares.

use std::sync::Arc;

use nest_rs_authz::{AbilityBuilder, AbilityFactory, AbilityGuard, Action, PredicateBuilder};
use nest_rs_core::{AmbientValue, Layer, UnitContext, async_trait, code, injectable, module};
use nest_rs_graphql::{GraphqlConfig, GraphqlModule, GraphqlView, crud, resolver};
use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase};
use nest_rs_http::{EndpointGuards, HttpView};
use nest_rs_seaorm::{
    CrudService, SeaOrmConfig, SeaOrmDatabaseModule, SeaOrmModule, Updatable, expose,
};
use nest_rs_testing::TestApp;
use sea_orm::prelude::Uuid;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

mod folder {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "reply_probe_folders")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub open: bool,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

mod paper {
    use super::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Paper", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "reply_probe_papers")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        pub folder_id: Uuid,
        pub draft: bool,
        #[expose(input(update))]
        pub title: String,
        #[expose(nullable)]
        pub memo: String,
        #[expose(nullable)]
        pub source: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {
        #[sea_orm(
            belongs_to = "super::folder::Entity",
            from = "Column::FolderId",
            to = "super::folder::Column::Id"
        )]
        Folder,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

/// The policies holding the caller, by the `x-role` a test sends.
#[derive(Clone)]
struct Caller(String);

impl AmbientValue for Caller {}

#[injectable]
#[derive(Default, Layer)]
struct IdentifiesCaller;

#[async_trait]
impl Guard for IdentifiesCaller {
    fn phase(&self) -> GuardPhase {
        GuardPhase::Authentication
    }

    async fn check_http(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        let role = HttpView::of(cx)?.request().header("x-role");
        let caller = Caller(role.unwrap_or_default().to_owned());
        cx.attach(caller);
        Ok(())
    }

    async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<HttpView> for IdentifiesCaller {}

/// Papers in an open folder, which no row of theirs tells.
fn in_an_open_folder(
    p: PredicateBuilder<paper::Entity>,
) -> nest_rs_authz::Predicate<paper::Entity> {
    p.related::<folder::Entity, _>(paper::Relation::Folder, |f| {
        f.eq(folder::Column::Open, true)
    })
}

/// Reads a draft whole, and the title of any paper in an open folder.
#[injectable]
#[derive(Default)]
struct Drafts;

impl AbilityFactory for Drafts {
    type Actor = Caller;

    fn define(&self, caller: &Caller, ab: &mut AbilityBuilder) {
        if caller.0 == "folders" {
            ab.can(Action::Manage, paper::Entity);
            return;
        }
        ab.can(Action::Update, paper::Entity);
        ab.can(Action::Read, paper::Entity)
            .when(|p| p.eq(paper::Column::Draft, true));
        ab.can(Action::Read, paper::Entity)
            .fields([paper::Column::Id, paper::Column::Title])
            .when(in_an_open_folder);
    }
}

/// Reads any paper in an open folder, but its source.
#[injectable]
#[derive(Default)]
struct Folders;

impl AbilityFactory for Folders {
    type Actor = Caller;

    fn define(&self, caller: &Caller, ab: &mut AbilityBuilder) {
        if caller.0 == "drafts" {
            ab.can(Action::Manage, paper::Entity);
            return;
        }
        ab.can(Action::Update, paper::Entity);
        ab.can(Action::Read, paper::Entity)
            .fields([paper::Column::Id, paper::Column::Title, paper::Column::Memo])
            .when(in_an_open_folder);
    }
}

#[injectable]
#[derive(Default)]
struct PapersService;

impl CrudService for PapersService {
    type Entity = paper::Entity;
}

impl Updatable for PapersService {
    type Update = paper::UpdatePaper;
}

#[resolver]
#[use_guards(AbilityGuard<Folders>)]
struct PapersResolver {
    #[inject]
    svc: Arc<PapersService>,
}

#[crud(service = PapersService, ops = [get, update])]
impl PapersResolver {}

#[module(
    imports = [
        SeaOrmModule::for_root(SeaOrmConfig {
            url: crate::harness::url().into(),
            ..Default::default()
        }),
        SeaOrmDatabaseModule,
        GraphqlModule::for_root(GraphqlConfig::default()),
    ],
    providers = [
        PapersService,
        Drafts,
        Folders,
        AbilityGuard<Drafts>,
        AbilityGuard<Folders>,
        IdentifiesCaller,
        EndpointGuards<GraphqlView, (IdentifiesCaller, AbilityGuard<Drafts>)>,
        PapersResolver,
    ],
)]
struct PapersModule;

/// A draft in a folder, open or not.
async fn seed(open: bool) -> Uuid {
    let conn = crate::harness::connect().await;
    crate::harness::setup_shared_table(
        &conn,
        "reply_probe_papers",
        "CREATE TABLE IF NOT EXISTS reply_probe_folders (id UUID PRIMARY KEY, open BOOL NOT NULL);
         CREATE TABLE IF NOT EXISTS reply_probe_papers (
            id UUID PRIMARY KEY,
            folder_id UUID NOT NULL,
            draft BOOL NOT NULL,
            title TEXT NOT NULL,
            memo TEXT NOT NULL,
            source TEXT NOT NULL
         );",
    )
    .await;
    let folder = folder::ActiveModel {
        id: Set(Uuid::now_v7()),
        open: Set(open),
    };
    let folder = folder.insert(&conn).await.expect("seed a folder");
    let paper = paper::ActiveModel {
        id: Set(Uuid::now_v7()),
        folder_id: Set(folder.id),
        draft: Set(true),
        title: Set("first".to_owned()),
        memo: Set("a memo".to_owned()),
        source: Set("a source".to_owned()),
    };
    paper.insert(&conn).await.expect("seed a paper").id
}

async fn answer(app: &TestApp, role: &str, query: String) -> Value {
    app.http()
        .post("/graphql")
        .header("x-role", role)
        .body_json(&json!({ "query": query }))
        .send()
        .await
        .json()
        .await
        .value()
        .deserialize()
}

/// What `updatePaper` answers `role` of the paper `id`.
async fn updated(app: &TestApp, role: &str, id: Uuid) -> Value {
    let query = format!(
        r#"mutation {{ updatePaper(id: "{id}", input: {{ title: "second" }}) {{ title memo source }} }}"#
    );
    let body = answer(app, role, query).await;
    assert!(body.get("errors").is_none(), "{role}: {body}");
    body["data"]["updatePaper"].clone()
}

#[tokio::test]
async fn an_update_s_reply_under_two_policies_shows_what_a_read_under_both_shows() {
    let app = TestApp::for_module::<PapersModule>()
        .await
        .expect("a resolver naming a further policy boots");

    for open in [true, false] {
        let id = seed(open).await;
        let drafts = json!({ "title": "second", "memo": "a memo", "source": "a source" });
        let folders = json!({ "title": "second", "memo": "a memo", "source": null });
        assert_eq!(updated(&app, "drafts", id).await, drafts, "open: {open}");
        assert_eq!(updated(&app, "folders", id).await, folders, "open: {open}");
        let both = json!({ "title": "second", "memo": null, "source": null });
        assert_eq!(updated(&app, "both", id).await, both, "open: {open}");

        let read = format!(r#"{{ paper(id: "{id}") {{ title memo source }} }}"#);
        let read = answer(&app, "both", read).await;
        if open {
            assert_eq!(read["data"]["paper"], both);
        } else {
            let refused = &read["errors"][0]["extensions"]["code"];
            assert_eq!(*refused, code::FORBIDDEN.as_str(), "a read asks the folder");
        }
    }
}
