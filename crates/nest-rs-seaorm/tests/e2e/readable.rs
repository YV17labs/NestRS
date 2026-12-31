//! Covers `src/readable.rs` against Postgres: a row reached by another action than `Read` is
//! shown to a caller who may read it and to no other, where a rule its own columns do not decide
//! says so, and a rule they decide costs no statement.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs_authz::{
    Ability, AbilityBuilder, AbilityFactory, AbilityGuard, Action, Predicate, with_ability,
};
use nest_rs_core::{TaskContext, async_trait, code, injectable, module};
use nest_rs_database::{ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec, atomic, run_unit};
use nest_rs_graphql::{GraphqlConfig, GraphqlModule, GraphqlView, resolver};
use nest_rs_http::{EndpointGuards, controller};
use nest_rs_seaorm::__private::written_for_replies;
use nest_rs_seaorm::{
    Access, CrudService, Repo, RepoError, SeaOrmConfig, SeaOrmDatabaseModule, SeaOrmUnitOfWork,
    Updatable, UpdateModel, expose,
};
use nest_rs_testing::{EphemeralDatabase, TestApp};
use sea_orm::prelude::Uuid;
use sea_orm::sea_query::Condition;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, IntoActiveModel, Set,
};
use serde_json::{Value, json};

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

    #[expose(name = "Paper", graphql)]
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

/// A paper by the folder it is in and its place there: two columns name one, the second read back
/// padded.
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
        pub position: String,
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

/// A shelf by its code, whose type holds the trailing spaces of a code apart.
mod shelf {
    use super::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Shelf")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "shelves")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub code: String,
        pub folder_id: Uuid,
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

/// Written by hand, the type naming its key narrower than the one its rows hold.
mod receipt {
    use nest_rs_authz::__private::judge;
    use sea_orm::entity::prelude::*;

    #[derive(Copy, Clone, Default, Debug, DeriveEntity)]
    pub(super) struct Entity;

    impl EntityName for Entity {
        fn table_name(&self) -> &'static str {
            "receipts"
        }
    }

    #[derive(Clone, Debug, PartialEq, DeriveModel, DeriveActiveModel)]
    pub(super) struct Model {
        pub number: i64,
        pub folder_id: Uuid,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveColumn)]
    pub(super) enum Column {
        Number,
        FolderId,
    }

    impl ColumnTrait for Column {
        type EntityName = Entity;

        fn def(&self) -> ColumnDef {
            match self {
                Self::Number => ColumnType::BigInteger.def(),
                Self::FolderId => ColumnType::Uuid.def(),
            }
        }
    }

    #[derive(Copy, Clone, Debug, EnumIter, DerivePrimaryKey)]
    pub(super) enum PrimaryKey {
        Number,
    }

    impl PrimaryKeyTrait for PrimaryKey {
        type ValueType = i32;

        fn auto_increment() -> bool {
            false
        }
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub(super) enum Relation {
        Folder,
    }

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            Entity::belongs_to(super::folder::Entity)
                .from(Column::FolderId)
                .to(super::folder::Column::Id)
                .into()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}

    pub(super) fn shown(row: &Model) -> bool {
        judge::<Entity>(row).permits(Column::Number)
    }
}

struct Papers;

impl ProbeTables for Papers {
    fn ddl() -> String {
        "CREATE TABLE folders (id uuid PRIMARY KEY, open bool NOT NULL);
         CREATE TABLE papers (id uuid PRIMARY KEY, folder_id uuid NOT NULL, title text NOT NULL);
         CREATE TABLE places (
             folder_id uuid NOT NULL, position char(4) NOT NULL, PRIMARY KEY (folder_id, position)
         );
         CREATE TABLE shelves (code text PRIMARY KEY, folder_id uuid NOT NULL);
         CREATE TABLE receipts (number bigint PRIMARY KEY, folder_id uuid NOT NULL);"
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

/// Opens or closes the folder of the paper it wrote, removes the paper, or answers one it stored
/// nowhere, where the paper is titled so.
#[async_trait]
impl Updatable for PapersService {
    type Update = paper::UpdatePaper;

    async fn update(
        &self,
        model: paper::Model,
        input: Self::Update,
    ) -> Result<paper::Model, RepoError> {
        let paper = input.apply_to(model.into_active_model());
        let paper = Repo::<paper::Entity>::update(paper).await?;
        match &*paper.title {
            title @ ("opening" | "closing") => {
                let folder = folder::ActiveModel {
                    id: Set(paper.folder_id),
                    open: Set(title == "opening"),
                };
                Repo::<folder::Entity>::update(folder).await?;
            }
            "removing" => {
                Repo::<paper::Entity>::delete(paper.clone()).await?;
            }
            "unstored" => {
                return Ok(paper::Model {
                    id: Uuid::now_v7(),
                    ..paper
                });
            }
            _ => {}
        }
        Ok(paper)
    }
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
    for (ability, sent, written) in [(whole, 1, 0), (own, 1, 0), (grant, 2, 1), (denial, 2, 1)] {
        under(&conn, ability, async {
            for (action, sent) in [(Action::Update, sent), (Action::Read, 1)] {
                statements.store(0, Ordering::Relaxed);
                let rows = Repo::<paper::Entity>::scoped(action)
                    .all()
                    .await
                    .expect("a read");
                let all = statements.load(Ordering::Relaxed);
                assert_eq!((rows.len(), all), (1, sent), "{action:?}");
                statements.store(0, Ordering::Relaxed);
                written_for_replies::<paper::Entity>(&rows[0])
                    .await
                    .expect("a read");
                let asked = statements.load(Ordering::Relaxed);
                assert_eq!(asked, written, "a service that wrote it, {action:?}");
            }
        })
        .await;
    }
}

/// Once its service returned: what `Repo` last said of a row stands where the row is stored no
/// more, and one statement more says so of a refusal it had not heard.
#[tokio::test]
async fn a_row_its_service_removed_is_shown_as_it_was_last_found() {
    let (_own, mut conn) = database().await;
    let statements = Arc::new(AtomicUsize::new(0));
    let sent = Arc::clone(&statements);
    conn.set_metric_callback(move |_| {
        sent.fetch_add(1, Ordering::Relaxed);
    });
    for ability in by_folder() {
        for (open, stored, closes, sent, shows) in [
            (true, true, false, 1, true),
            (true, true, true, 2, false),
            (true, false, false, 2, true),
            (false, true, false, 1, false),
            (false, false, false, 1, false),
        ] {
            let (folder, papers) = seed(&conn, open, 1).await;
            under(&conn, Arc::clone(&ability), async {
                let paper = Repo::<paper::Entity>::update(paper::ActiveModel {
                    id: Set(papers[0]),
                    title: Set("second".into()),
                    ..Default::default()
                });
                let paper = paper.await.expect("a write");
                if closes {
                    move_to(&conn, folder, false).await;
                }
                if !stored {
                    let removed = Repo::<paper::Entity>::delete(paper.clone()).await;
                    removed.expect("a removal");
                }
                statements.store(0, Ordering::Relaxed);
                let asked = written_for_replies::<paper::Entity>(&paper).await;
                asked.expect("a read");
                let case = format!("open {open}, stored {stored}, closes {closes}");
                assert_eq!(statements.load(Ordering::Relaxed), sent, "{case}");
                assert_eq!(shown(&paper), shows, "{case}");
            })
            .await;
        }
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
async fn a_row_two_columns_name_is_asked_by_both_and_by_what_the_database_pads() {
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
        for position in ["a", "b"] {
            let place = place::ActiveModel {
                folder_id: Set(folder),
                position: Set(position.to_owned()),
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

/// A key read back is compared as its row holds it: `a` and `a ` are two shelves, and a receipt's
/// number is wider than the type `find_by_id` takes.
#[tokio::test]
async fn a_row_is_asked_by_the_key_it_holds() {
    let (_own, conn) = database().await;
    let ability = Arc::new(granting(|ab| {
        ab.can(Action::Update, shelf::Entity);
        ab.can(Action::Read, shelf::Entity).when(|p| {
            p.related::<folder::Entity, _>(shelf::Relation::Folder, |f| {
                f.eq(folder::Column::Open, true)
            })
        });
        ab.can(Action::Update, receipt::Entity);
        ab.can(Action::Read, receipt::Entity).when(|p| {
            p.related::<folder::Entity, _>(receipt::Relation::Folder, |f| {
                f.eq(folder::Column::Open, true)
            })
        });
    }));
    for (open, code, number) in [(true, "a", 1), (false, "a ", 2)] {
        let (folder_id, _) = seed(&conn, open, 1).await;
        let shelf = shelf::ActiveModel {
            code: Set(code.to_owned()),
            folder_id: Set(folder_id),
        };
        shelf.insert(&conn).await.expect("a shelf");
        let receipt = receipt::ActiveModel {
            number: Set(i64::from(i32::MAX) + number),
            folder_id: Set(folder_id),
        };
        let receipt = receipt::Entity::insert(receipt);
        receipt
            .exec_without_returning(&conn)
            .await
            .expect("a receipt");
    }
    under(&conn, ability, async {
        let shelves = Repo::<shelf::Entity>::scoped(Action::Update);
        let shelves = shelves.order_by_asc(shelf::Column::Code).all().await;
        for row in shelves.expect("a read") {
            let shown = serde_json::to_string(&shelf::Shelf::from(&row)).is_ok();
            assert_eq!(shown, row.code == "a", "{row:?}");
        }
        let receipts = Repo::<receipt::Entity>::scoped(Action::Update);
        let receipts = receipts.order_by_asc(receipt::Column::Number).all().await;
        let receipts = receipts.expect("a read, whatever type names the key");
        let shown: Vec<_> = receipts.iter().map(receipt::shown).collect();
        assert_eq!(shown, [true, false]);
    })
    .await;
}

/// `paper` put in `folder` in a block, kept or undone, and the row as the block wrote it.
async fn moved(paper: Uuid, folder: Uuid, kept: bool) -> paper::Model {
    let mut written = None;
    let block = atomic(async {
        let moved = paper::ActiveModel {
            id: Set(paper),
            folder_id: Set(folder),
            ..Default::default()
        };
        written = Some(Repo::<paper::Entity>::update(moved).await?);
        if kept {
            Ok(())
        } else {
            Err(RepoError::NotFound)
        }
    });
    assert_eq!(block.await.is_ok(), kept);
    written.expect("the block ran")
}

/// A refusal a block heard outlives it, whether it is kept or undone, as a dry run is: the row it
/// wrote can be answered, and so can the copy read before it. A read of the row that stands takes
/// the refusal back.
#[tokio::test]
async fn a_row_a_block_was_refused_stays_so_until_it_is_read_again() {
    let (_own, conn) = database().await;
    let [ability, _] = by_folder();
    let folders = [seed(&conn, true, 0).await.0, seed(&conn, false, 0).await.0];
    for from in [true, false] {
        for to in [true, false] {
            for kept in [true, false] {
                let place = |open: bool| folders[usize::from(!open)];
                let paper = paper::ActiveModel {
                    id: Set(Uuid::now_v7()),
                    folder_id: Set(place(from)),
                    title: Set("first".into()),
                };
                let id = paper.insert(&conn).await.expect("a paper").id;
                under(&conn, ability.clone(), async {
                    let case = format!("from open {from} to open {to}, kept {kept}");
                    let row = reached(0, id).await.expect("a read").expect("the paper");
                    assert_eq!(shown(&row), from, "{case}");
                    let written = moved(id, place(to), kept).await;
                    let known = to && (kept || from);
                    assert_eq!((shown(&row), shown(&written)), (known, known), "{case}");
                    let read = Repo::<paper::Entity>::find_by_id(id).await;
                    let stands = read.expect("a read").is_some();
                    assert_eq!(stands, if kept { to } else { from }, "{case}");
                    assert_eq!(shown(&row), stands, "{case}");
                })
                .await;
            }
        }
    }
}

/// A row read in a block can be answered though the block is undone, and so can one read in a
/// unit be answered by the task that unit spawns.
#[tokio::test]
async fn a_row_is_refused_where_it_goes_once_its_block_or_its_unit_is_left() {
    let (_own, conn) = database().await;
    let [ability, _] = by_folder();
    let (_, papers) = seed(&conn, false, 1).await;
    under(&conn, ability, async {
        let mut row = None;
        let undone: Result<(), RepoError> = atomic(async {
            row = reached(0, papers[0]).await?;
            Err(RepoError::NotFound)
        })
        .await;
        assert!(undone.is_err());
        let row = row.expect("the paper");
        assert!(!shown(&row));
        let task = TaskContext::current().carry(async move { shown(&row) });
        assert!(!tokio::spawn(task).await.expect("the task"));
    })
    .await;
}

/// `work`, in a transaction of its own.
async fn in_a_unit<T: Send>(
    binding: Arc<dyn UnitOfWork>,
    work: impl Future<Output = Result<T, RepoError>> + Send,
) -> T {
    let spec = UnitSpec::new(
        nest_rs_core::unit::HOOK,
        ExecutorScope::Request,
        TransactionPolicy::PerUnit,
    );
    let answered = run_unit(Some(&binding), spec, work, Result::is_ok, |why| {
        panic!("the unit commits: {why}")
    });
    answered.await.expect("the unit's work")
}

/// A unit a task or a listener opens reads no write of the transaction it was opened in, so it
/// takes back no refusal that write is why of. It does where the transaction wrote nothing.
#[tokio::test]
async fn a_row_a_transaction_wrote_out_of_sight_stays_refused_whatever_another_unit_reads() {
    let (_own, conn) = database().await;
    let [ability, _] = by_folder();
    let (closed, hidden) = seed(&conn, false, 1).await;
    let (_, papers) = seed(&conn, true, 2).await;
    let pool = Arc::new(conn.clone());
    let binding: Arc<dyn UnitOfWork> =
        Arc::new(SeaOrmUnitOfWork::new(pool, &SeaOrmConfig::default()));
    let read = |id: Uuid| in_a_unit(Arc::clone(&binding), Repo::<paper::Entity>::find_by_id(id));
    let work = async {
        let row = moved(papers[0], closed, true).await;
        assert!(read(papers[0]).await.is_some());
        assert!(!shown(&row), "read by a unit opened here");
        let row = moved(papers[1], closed, true).await;
        let task = TaskContext::current().carry(read(papers[1]));
        assert!(tokio::spawn(task).await.expect("the task").is_some());
        assert!(!shown(&row), "read by a unit a task opened");
        Ok(())
    };
    under(
        &conn,
        ability.clone(),
        in_a_unit(Arc::clone(&binding), work),
    )
    .await;
    let work = async {
        let row = reached(0, hidden[0]).await?.expect("the paper");
        assert!(!shown(&row));
        move_to(&conn, closed, true).await;
        assert!(read(hidden[0]).await.is_some());
        assert!(shown(&row));
        Ok(())
    };
    under(&conn, ability, in_a_unit(Arc::clone(&binding), work)).await;
}

/// A query holds its rows to the rules it was built under, not to those it runs under.
#[tokio::test]
async fn a_row_a_query_built_under_wider_rules_found_is_asked_under_the_rules_it_runs_under() {
    let (_own, conn) = database().await;
    let [ability, _] = by_folder();
    let (_, papers) = seed(&conn, false, 1).await;
    let every = granting(|ab| {
        ab.can(Action::Manage, paper::Entity);
    });
    under(&conn, every, async {
        for action in [Action::Update, Action::Read] {
            let found = Repo::<paper::Entity>::scoped(action);
            let found = found.filter(paper::Column::Id.eq(papers[0]));
            let shows = with_ability(ability.clone(), async {
                let row = found.one().await.expect("a read").expect("the paper");
                shown(&row)
            });
            assert!(!shows.await, "{action:?}");
        }
    })
    .await;
}

#[injectable]
#[derive(Default)]
struct PapersPolicy;

impl AbilityFactory for PapersPolicy {
    type Actor = Anyone;

    fn define(&self, _: &Anyone, ab: &mut AbilityBuilder) {
        ab.can(Action::Update, folder::Entity);
        ab.can(Action::Create, paper::Entity);
        ab.can(Action::Update, paper::Entity);
        ab.can(Action::Delete, paper::Entity);
        ab.can(Action::Read, paper::Entity).when(in_a_folder(true));
    }
}

#[controller(path = "/papers")]
#[use_guards(AlwaysAuthenticated, AbilityGuard<PapersPolicy>)]
struct PapersController {
    #[inject]
    svc: Arc<PapersService>,
}

#[nest_rs_http::crud(service = PapersService, ops = [update])]
impl PapersController {}

#[resolver]
struct PapersResolver {
    #[inject]
    svc: Arc<PapersService>,
}

#[nest_rs_graphql::crud(service = PapersService, ops = [get, update])]
impl PapersResolver {}

#[module(
    imports = [
        SeaOrmDatabaseModule,
        GraphqlModule::for_root(GraphqlConfig::default()),
    ],
    providers = [
        PapersService,
        PapersPolicy,
        AbilityGuard<PapersPolicy>,
        AlwaysAuthenticated,
        EndpointGuards<GraphqlView, (AlwaysAuthenticated, AbilityGuard<PapersPolicy>)>,
        PapersController,
        PapersResolver,
    ],
)]
struct PapersModule;

/// The reply is asked once the service returned: what it wrote after the row counts.
#[tokio::test]
async fn an_update_answers_who_may_read_the_row_and_refuses_any_other_leaving_it_as_it_stood() {
    let app = TestApp::builder().module::<PapersModule>();
    let app = app.ephemeral_database::<ProbeMigrator<Papers>>();
    let app = app.build().await.expect("boots");
    let conn = app.container().get::<DatabaseConnection>().expect("a pool");
    let standing = async |paper| {
        let kept = paper::Entity::find_by_id(paper).one(&*conn).await;
        kept.expect("a read").map(|paper| paper.title)
    };
    for (open, title, readable) in [
        (true, "second", true),
        (false, "second", false),
        (true, "closing", false),
        (false, "opening", true),
        (true, "removing", true),
        (false, "removing", false),
        (true, "unstored", true),
    ] {
        let written = Some(title).filter(|title| *title != "removing");
        let stands = if readable { written } else { Some("first") };
        let (_, papers) = seed(&conn, open, 1).await;
        let sent = app.http().put(format!("/papers/{}", papers[0]));
        let answer = sent.body_json(&json!({ "title": title })).send().await;
        let status = answer.0.status().as_u16();
        let body: Value = answer.json().await.value().deserialize();
        assert_eq!(status, if readable { 200 } else { 403 }, "{title}: {body}");
        assert_eq!(standing(papers[0]).await.as_deref(), stands);

        let (_, papers) = seed(&conn, open, 1).await;
        let update = format!(
            r#"updatePaper(id: "{}", input: {{ title: "{title}" }})"#,
            papers[0]
        );
        let query = format!("mutation {{ paper: {update} {{ title }} }}");
        let sent = app.http().post("/graphql");
        let answer = sent.body_json(&json!({ "query": query })).send().await;
        let body: Value = answer.json().await.value().deserialize();
        let refused = &body["errors"][0]["extensions"]["code"];
        if readable {
            assert_eq!(body["data"]["paper"]["title"], title, "{body}");
        } else {
            assert_eq!(refused, code::FORBIDDEN.as_str(), "{title}: {body}");
        }
        assert_eq!(standing(papers[0]).await.as_deref(), stands);
    }
}
