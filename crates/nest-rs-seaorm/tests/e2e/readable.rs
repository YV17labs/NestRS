//! Covers `src/readable.rs` against Postgres: a row reached by another action than `Read` is
//! shown to a caller who may read it and to no other, where a rule its own columns do not decide
//! says so, and a rule they decide costs no statement.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs_authz::{Ability, AbilityBuilder, AbilityFactory, AbilityGuard, Action, Predicate};
use nest_rs_core::{injectable, module};
use nest_rs_database::atomic;
use nest_rs_http::{controller, crud};
use nest_rs_seaorm::{
    Access, CrudService, Repo, RepoError, SeaOrmDatabaseModule, Updatable, expose,
};
use nest_rs_testing::{EphemeralDatabase, TestApp};
use sea_orm::prelude::Uuid;
use sea_orm::sea_query::Condition;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, Set};
use serde_json::json;

use crate::Anyone;
use crate::always_authenticated::AlwaysAuthenticated;
use crate::harness::{ProbeMigrator, ProbeTables, granting, under};

mod folder {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "folders")]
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

    #[expose(name = "Paper")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "papers")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        pub folder_id: Uuid,
        #[expose(input(update))]
        pub title: String,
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

/// A paper by the folder it is in and its place there: two columns name one.
mod place {
    use super::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Place")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "places")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub folder_id: Uuid,
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub position: i32,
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

struct Papers;

impl ProbeTables for Papers {
    fn ddl() -> String {
        "CREATE TABLE folders (id uuid PRIMARY KEY, open bool NOT NULL);
         CREATE TABLE papers (id uuid PRIMARY KEY, folder_id uuid NOT NULL, title text NOT NULL);
         CREATE TABLE places (
             folder_id uuid NOT NULL, position int NOT NULL, PRIMARY KEY (folder_id, position)
         );"
        .to_owned()
    }
}

fn in_a_folder(
    open: bool,
) -> impl Fn(nest_rs_authz::PredicateBuilder<paper::Entity>) -> Predicate<paper::Entity> {
    move |p| {
        p.related::<folder::Entity, _>(paper::Relation::Folder, |f| {
            f.eq(folder::Column::Open, open)
        })
    }
}

/// Their caller writes every paper and reads those of an open folder: what a grant says, or a
/// denial beside a grant of them all.
fn by_folder() -> [Arc<Ability>; 2] {
    let grant = granting(|ab| {
        ab.can(Action::Update, paper::Entity);
        ab.can(Action::Delete, paper::Entity);
        ab.can(Action::Read, paper::Entity).when(in_a_folder(true));
    });
    let denial = granting(|ab| {
        ab.can(Action::Manage, paper::Entity);
        ab.cannot(Action::Read, paper::Entity)
            .when(in_a_folder(false));
    });
    [grant, denial].map(Arc::new)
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

/// A folder, and `count` papers in it.
async fn seed(conn: &DatabaseConnection, open: bool, count: usize) -> (Uuid, Vec<Uuid>) {
    let folder = folder::ActiveModel {
        id: Set(Uuid::now_v7()),
        open: Set(open),
    };
    let folder = folder.insert(conn).await.expect("a folder").id;
    let ids: Vec<_> = (0..count).map(|_| Uuid::now_v7()).collect();
    let papers = ids.iter().map(|&id| paper::ActiveModel {
        id: Set(id),
        folder_id: Set(folder),
        title: Set("first".into()),
    });
    let papers = paper::Entity::insert_many(papers).exec(conn).await;
    papers.expect("papers");
    (folder, ids)
}

async fn move_to(conn: &DatabaseConnection, folder: Uuid, open: bool) {
    let folder = folder::ActiveModel {
        id: Set(folder),
        open: Set(open),
    };
    folder.update(conn).await.expect("the folder");
}

async fn database() -> (EphemeralDatabase, DatabaseConnection) {
    let own = EphemeralDatabase::create::<ProbeMigrator<Papers>>()
        .await
        .expect("a database");
    let conn = DatabaseConnection::clone(&own.connection());
    (own, conn)
}

/// Whether a reply shows `row`.
fn shown(row: &paper::Model) -> bool {
    serde_json::to_string(&paper::Paper::from(row)).is_ok()
}

/// The paper `id`, by each `way` of reaching it but a read.
async fn reached(way: usize, id: Uuid) -> Result<Option<paper::Model>, RepoError> {
    let updatable = || {
        let papers = Repo::<paper::Entity>::scoped(Action::Update);
        papers.filter(paper::Column::Id.eq(id))
    };
    Ok(match way {
        0 => updatable().one().await?,
        1 => updatable().all().await?.pop(),
        2 => {
            let deletable = Repo::<paper::Entity>::with_tombstones(Action::Delete);
            deletable.filter(paper::Column::Id.eq(id)).one().await?
        }
        3 => match PapersService.access(Action::Update, id).await? {
            Access::Found(row) => Some(row),
            _ => None,
        },
        _ => {
            let renamed = paper::ActiveModel {
                id: Set(id),
                title: Set("second".into()),
                ..Default::default()
            };
            Some(Repo::<paper::Entity>::update(renamed).await?)
        }
    })
}

#[tokio::test]
async fn a_row_another_action_reached_is_shown_to_who_may_read_it_and_to_no_other() {
    let (_own, conn) = database().await;
    for ability in by_folder() {
        for open in [true, false] {
            let (_, papers) = seed(&conn, open, 1).await;
            for way in 0..5 {
                let shows = under(&conn, ability.clone(), async {
                    let row = reached(way, papers[0]).await.expect("a statement");
                    shown(&row.expect("the paper"))
                });
                assert_eq!(shows.await, open, "{way}");
            }
        }
    }
}

#[tokio::test]
async fn a_row_is_shown_as_the_last_statement_reaching_it_found_it() {
    let (_own, conn) = database().await;
    let [ability, _] = by_folder();
    let (folder, papers) = seed(&conn, false, 1).await;
    let updatable = || Repo::<paper::Entity>::scoped(Action::Update).one();
    let read = async |way: usize| -> Result<Option<paper::Model>, RepoError> {
        Ok(match way {
            0 => Repo::<paper::Entity>::find_by_id(papers[0]).await?,
            1 => Repo::<paper::Entity>::all().await?.pop(),
            2 => Repo::<paper::Entity>::page(5, None, Condition::all())
                .await?
                .items
                .pop(),
            _ => {
                let (of, every) = (paper::Column::FolderId, Condition::all());
                Repo::<paper::Entity>::relation_pages(of, &[folder], 5, None, every)
                    .await?
                    .remove(&folder)
                    .and_then(|mut page| page.items.pop())
            }
        })
    };
    for way in 0..4 {
        move_to(&conn, folder, false).await;
        under(&conn, ability.clone(), async {
            // Asked inside a block, and known past it.
            let row = atomic(updatable())
                .await
                .expect("a read")
                .expect("the paper");
            assert!(!shown(&row));
            assert!(read(way).await.expect("a read").is_none());
            assert!(
                !shown(&row),
                "a read that does not find it says nothing of it"
            );
            move_to(&conn, folder, true).await;
            let row = read(way).await.expect("a read").expect("the paper");
            assert!(shown(&row));
            move_to(&conn, folder, false).await;
            let row = updatable().await.expect("a read").expect("the paper");
            assert!(!shown(&row));
        })
        .await;
    }
}

#[tokio::test]
async fn a_statement_more_is_sent_only_where_the_row_does_not_say_who_reads_it() {
    let (_own, mut conn) = database().await;
    let statements = Arc::new(AtomicUsize::new(0));
    let sent = Arc::clone(&statements);
    conn.set_metric_callback(move |_| {
        sent.fetch_add(1, Ordering::Relaxed);
    });
    let (folder, _) = seed(&conn, true, 1).await;
    let whole = granting(|ab| {
        ab.can(Action::Manage, paper::Entity);
    });
    let own = granting(|ab| {
        ab.can(Action::Update, paper::Entity);
        ab.can(Action::Read, paper::Entity)
            .when(move |p| p.eq(paper::Column::FolderId, folder));
    });
    let [whole, own] = [whole, own].map(Arc::new);
    let [grant, denial] = by_folder();
    for (ability, sent) in [(whole, 1), (own, 1), (grant, 2), (denial, 2)] {
        under(&conn, ability, async {
            for (action, sent) in [(Action::Update, sent), (Action::Read, 1)] {
                statements.store(0, Ordering::Relaxed);
                let rows = Repo::<paper::Entity>::scoped(action)
                    .all()
                    .await
                    .expect("a read");
                let all = statements.load(Ordering::Relaxed);
                assert_eq!((rows.len(), all), (1, sent), "{action:?}");
            }
        })
        .await;
    }
}

#[tokio::test]
async fn each_row_of_a_long_answer_is_asked() {
    let (_own, conn) = database().await;
    let [ability, _] = by_folder();
    seed(&conn, true, 500).await;
    let (_, closed) = seed(&conn, false, 2).await;
    under(&conn, ability, async {
        let rows = Repo::<paper::Entity>::scoped(Action::Update).order_by_asc(paper::Column::Id);
        let rows = rows.all().await.expect("a read");
        let hidden = rows.iter().filter(|row| !shown(row)).map(|row| row.id);
        assert_eq!((rows.len(), hidden.collect::<Vec<_>>()), (502, closed));
    })
    .await;
}

#[tokio::test]
async fn a_row_two_columns_name_is_asked_by_both() {
    let (_own, conn) = database().await;
    let ability = granting(|ab| {
        ab.can(Action::Update, place::Entity);
        ab.can(Action::Read, place::Entity).when(|p| {
            p.related::<folder::Entity, _>(place::Relation::Folder, |f| {
                f.eq(folder::Column::Open, true)
            })
        });
    });
    for open in [true, false] {
        let (folder, _) = seed(&conn, open, 1).await;
        for position in [1, 2] {
            let place = place::ActiveModel {
                folder_id: Set(folder),
                position: Set(position),
            };
            place.insert(&conn).await.expect("a place");
        }
    }
    under(&conn, ability, async {
        let rows = Repo::<place::Entity>::scoped(Action::Update);
        let rows = rows
            .order_by_asc(place::Column::FolderId)
            .all()
            .await
            .expect("a read");
        let shows = |row| serde_json::to_string(&place::Place::from(row)).is_ok();
        assert_eq!(
            rows.iter().map(shows).collect::<Vec<_>>(),
            [true, true, false, false]
        );
    })
    .await;
}

#[injectable]
#[derive(Default)]
struct PapersPolicy;

impl AbilityFactory for PapersPolicy {
    type Actor = Anyone;

    fn define(&self, _: &Anyone, ab: &mut AbilityBuilder) {
        ab.can(Action::Update, paper::Entity);
        ab.can(Action::Read, paper::Entity).when(in_a_folder(true));
    }
}

#[controller(path = "/papers")]
#[use_guards(AlwaysAuthenticated, AbilityGuard<PapersPolicy>)]
struct PapersController {
    #[inject]
    svc: Arc<PapersService>,
}

#[crud(service = PapersService, ops = [update])]
impl PapersController {}

#[module(
    imports = [SeaOrmDatabaseModule],
    providers = [
        PapersService,
        PapersPolicy,
        AbilityGuard<PapersPolicy>,
        AlwaysAuthenticated,
        PapersController,
    ],
)]
struct PapersModule;

#[tokio::test]
async fn an_update_answers_who_may_read_the_row_and_refuses_any_other_leaving_it_as_it_stood() {
    let app = TestApp::builder().module::<PapersModule>();
    let app = app.ephemeral_database::<ProbeMigrator<Papers>>();
    let app = app.build().await.expect("boots");
    let conn = app.container().get::<DatabaseConnection>().expect("a pool");
    for (open, status, title) in [(true, 200, "second"), (false, 403, "first")] {
        let (_, papers) = seed(&conn, open, 1).await;
        let sent = app.http().put(format!("/papers/{}", papers[0]));
        let answer = sent.body_json(&json!({ "title": "second" })).send().await.0;
        assert_eq!(answer.status().as_u16(), status);
        let kept = paper::Entity::find_by_id(papers[0]).one(&*conn).await;
        assert_eq!(kept.expect("a read").expect("the paper").title, title);
    }
}
