//! A soft-deleted row is hidden from every `Repo` read and update, and from
//! `CrudService::access`; `Repo::with_tombstones` reads it, `Repo::delete`
//! purges it, and a create may insert one. The entity names no service: the
//! declaration alone registers it.

use std::sync::Arc;

use nest_rs_authz::__private::install_ability;
use nest_rs_authz::{Ability, AbilityBuilder, Action};
use nest_rs_database::__private::with_request_executor;
use nest_rs_seaorm::__private::SeaOrmExecutor;
use nest_rs_seaorm::{Access, Creatable, CrudService, Deletable, Repo, RepoError};
use sea_orm::prelude::Uuid;
use sea_orm::sea_query::Condition;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, IntoActiveModel, QueryFilter,
    Set,
};

mod gravestone {
    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Gravestone", soft_delete, timestamps)]
    #[sea_orm::model]
    #[derive(Clone, Debug, DeriveEntityModel)]
    #[sea_orm(table_name = "soft_delete_gravestone")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose(input(create, update))]
        pub name: String,
        #[expose]
        pub created_at: DateTimeWithTimeZone,
        #[expose]
        pub updated_at: DateTimeWithTimeZone,
        pub deleted_at: Option<DateTimeWithTimeZone>,
    }
}

mod wreath {
    use std::sync::Mutex;

    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    /// The `insert` flag each `after_save` was handed, and whether its row was
    /// stamped, in order.
    pub(super) static SAVED: Mutex<Vec<(bool, bool)>> = Mutex::new(Vec::new());

    #[expose(name = "Wreath", soft_delete)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "soft_delete_wreath")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose]
        pub name: String,
        pub deleted_at: Option<DateTimeWithTimeZone>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    #[async_trait::async_trait]
    impl ActiveModelBehavior for ActiveModel {
        async fn after_save<C: ConnectionTrait>(
            model: Model,
            _: &C,
            insert: bool,
        ) -> Result<Model, DbErr> {
            SAVED
                .lock()
                .expect("no test panicked holding it")
                .push((insert, model.deleted_at.is_some()));
            Ok(model)
        }
    }
}

struct WreathsService;

impl CrudService for WreathsService {
    type Entity = wreath::Entity;
}

impl Deletable for WreathsService {}

struct GravestonesService;

impl CrudService for GravestonesService {
    type Entity = gravestone::Entity;
}

impl Creatable for GravestonesService {
    type Create = gravestone::CreateGravestone;
}

impl Deletable for GravestonesService {}

async fn seed(conn: &DatabaseConnection) -> gravestone::Model {
    crate::harness::setup_shared_table(
        conn,
        "soft_delete_gravestone",
        "CREATE TABLE IF NOT EXISTS soft_delete_gravestone ( \
             id uuid PRIMARY KEY, \
             name text NOT NULL, \
             created_at timestamptz NOT NULL, \
             updated_at timestamptz NOT NULL, \
             deleted_at timestamptz \
         );",
    )
    .await;
    gravestone::ActiveModel {
        id: Set(Uuid::now_v7()),
        name: Set("kept".to_owned()),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed a live row")
}

fn manage() -> Arc<Ability> {
    let mut b = AbilityBuilder::new();
    b.can(Action::Manage, gravestone::Entity);
    Arc::new(b.build().expect("valid test ability"))
}

fn this(id: Uuid) -> Condition {
    Condition::all().add(gravestone::Column::Id.eq(id))
}

#[tokio::test]
async fn a_soft_deleted_row_is_hidden_from_every_read_and_update_but_with_tombstones() {
    let conn = crate::harness::connect().await;
    let row = seed(&conn).await;
    let id = row.id;
    let logs = nest_rs_testing::LogCapture::install();

    with_request_executor(SeaOrmExecutor::Pool(conn.clone()).into(), async {
        install_ability(manage(), async {
            GravestonesService
                .delete(row.clone())
                .await
                .expect("the entity's declaration makes the delete a soft one");
            let line = logs.expect_one(nest_rs_seaorm::target::ORM, "row soft-deleted");
            assert_eq!(line.field("id"), Some(id.to_string()));
            assert!(
                Repo::<gravestone::Entity>::find_by_id(id)
                    .await
                    .unwrap()
                    .is_none()
            );
            assert!(
                !Repo::<gravestone::Entity>::all()
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.id == id)
            );
            assert!(
                Repo::<gravestone::Entity>::scoped(Action::Read)
                    .filter(this(id))
                    .one()
                    .await
                    .unwrap()
                    .is_none()
            );
            assert!(
                Repo::<gravestone::Entity>::unscoped_by_id(id)
                    .one()
                    .await
                    .unwrap()
                    .is_none()
            );
            let page = Repo::<gravestone::Entity>::page(100, None, this(id))
                .await
                .unwrap();
            assert!(page.items.is_empty(), "a page leaves it out");
            assert!(matches!(
                GravestonesService.access(Action::Read, id).await.unwrap(),
                Access::Missing
            ));

            let tombstone = Repo::<gravestone::Entity>::with_tombstones(Action::Read)
                .filter(this(id))
                .one()
                .await
                .unwrap()
                .expect("the escape reads the tombstone");
            assert!(tombstone.deleted_at.is_some(), "stamped, not erased");
            assert_eq!(
                tombstone.deleted_at,
                Some(tombstone.updated_at),
                "one instant per save",
            );

            let mut renamed = tombstone.clone().into_active_model();
            renamed.name = Set("revived".to_owned());
            assert!(matches!(
                Repo::<gravestone::Entity>::update(renamed).await,
                Err(RepoError::NotFound)
            ));

            assert!(
                !Repo::<gravestone::Entity>::can(Action::Read, &tombstone)
                    .await
                    .unwrap()
            );
            assert!(
                !Repo::<gravestone::Entity>::can(Action::Update, &tombstone)
                    .await
                    .unwrap()
            );
            assert!(
                Repo::<gravestone::Entity>::can(Action::Delete, &tombstone)
                    .await
                    .unwrap(),
                "the hard purge reaches a tombstone",
            );

            Repo::<gravestone::Entity>::soft_delete(tombstone.clone())
                .await
                .expect("a second soft delete is idempotent");
            GravestonesService
                .delete(tombstone.clone())
                .await
                .expect("and so is the service's");
            let again = Repo::<gravestone::Entity>::with_tombstones(Action::Read)
                .filter(this(id))
                .one()
                .await
                .unwrap()
                .expect("the tombstone stands");
            assert_eq!(
                again.deleted_at, tombstone.deleted_at,
                "the first stamp stands"
            );
            assert_eq!(
                again.updated_at, tombstone.updated_at,
                "a repeat writes nothing"
            );
            assert_eq!(
                logs.find(nest_rs_seaorm::target::ORM, "row soft-deleted")
                    .len(),
                1,
                "one delete, one line",
            );

            let purged = Repo::<gravestone::Entity>::delete(tombstone).await.unwrap();
            assert_eq!(purged.rows_affected, 1, "the hard purge erases it");
            assert!(
                Repo::<gravestone::Entity>::with_tombstones(Action::Read)
                    .filter(this(id))
                    .one()
                    .await
                    .unwrap()
                    .is_none()
            );
        })
        .await;
    })
    .await;
}

#[tokio::test]
async fn a_soft_delete_outside_the_callers_delete_scope_is_not_found_and_stamps_nothing() {
    let conn = crate::harness::connect().await;
    let row = seed(&conn).await;
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, gravestone::Entity);
    b.can(Action::Delete, gravestone::Entity)
        .when(|p| p.eq(gravestone::Column::Id, Uuid::now_v7()));
    let ability = Arc::new(b.build().expect("valid test ability"));

    with_request_executor(SeaOrmExecutor::Pool(conn.clone()).into(), async {
        install_ability(ability, async {
            assert!(matches!(
                Repo::<gravestone::Entity>::soft_delete(row.clone()).await,
                Err(RepoError::NotFound)
            ));
            let kept = Repo::<gravestone::Entity>::find_by_id(row.id)
                .await
                .unwrap()
                .expect("the row is still live");
            assert_eq!(kept.deleted_at, None);
        })
        .await;
    })
    .await;
}

#[tokio::test]
async fn a_row_inserted_already_deleted_passes_the_create_check_and_reads_as_absent() {
    let conn = crate::harness::connect().await;
    seed(&conn).await;
    let id = Uuid::now_v7();

    with_request_executor(SeaOrmExecutor::Pool(conn.clone()).into(), async {
        install_ability(manage(), async {
            let archived = gravestone::ActiveModel {
                id: Set(id),
                name: Set("archived".to_owned()),
                deleted_at: Set(Some(chrono::Utc::now().fixed_offset())),
                ..Default::default()
            };
            let row = GravestonesService
                .create_from_active(archived)
                .await
                .expect("the create check tests the ability alone, not the live condition");
            assert!(row.deleted_at.is_some(), "inserted as deleted");
            assert!(
                Repo::<gravestone::Entity>::find_by_id(id)
                    .await
                    .unwrap()
                    .is_none(),
                "an imported tombstone reads as absent",
            );
        })
        .await;
    })
    .await;
}

/// A soft delete writes back no column of the row as loaded and hands `after_save`
/// the row it stamped; a repeat on the tombstone writes nothing and runs no
/// `after_save`, through `Repo::soft_delete` and `Deletable::delete` alike.
#[tokio::test]
async fn a_soft_delete_runs_after_save_only_when_it_stamps_and_writes_back_no_loaded_column() {
    let conn = crate::harness::connect().await;
    crate::harness::setup_shared_table(
        &conn,
        "soft_delete_wreath",
        "CREATE TABLE IF NOT EXISTS soft_delete_wreath ( \
             id uuid PRIMARY KEY, \
             name text NOT NULL, \
             deleted_at timestamptz \
         );",
    )
    .await;
    let mut laid = Vec::new();
    for _ in 0..2 {
        let row = wreath::Entity::insert(wreath::ActiveModel {
            id: Set(Uuid::now_v7()),
            name: Set("loaded".to_owned()),
            deleted_at: Set(None),
        })
        .exec_with_returning(&conn)
        .await
        .expect("seed a live row, no hook run");
        laid.push(row);
    }
    let ids: Vec<Uuid> = laid.iter().map(|row| row.id).collect();
    // Renamed after it was loaded: a soft delete writing the loaded row back undoes it.
    wreath::Entity::update_many()
        .col_expr(wreath::Column::Name, Expr::value("renamed meanwhile"))
        .filter(wreath::Column::Id.is_in(ids.clone()))
        .exec(&conn)
        .await
        .expect("rename the rows behind the loaded models");
    let mut b = AbilityBuilder::new();
    b.can(Action::Manage, wreath::Entity);
    let ability = Arc::new(b.build().expect("valid test ability"));
    let (by_repo, by_service) = (laid[0].clone(), laid[1].clone());

    with_request_executor(SeaOrmExecutor::Pool(conn.clone()).into(), async {
        install_ability(ability, async {
            Repo::<wreath::Entity>::soft_delete(by_repo.clone())
                .await
                .expect("stamps a live row");
            WreathsService
                .delete(by_service.clone())
                .await
                .expect("stamps a live row");
            Repo::<wreath::Entity>::soft_delete(by_repo)
                .await
                .expect("a repeat is idempotent");
            WreathsService
                .delete(by_service)
                .await
                .expect("and so is the service's");
        })
        .await;
    })
    .await;

    assert_eq!(
        *wreath::SAVED.lock().expect("no test panicked holding it"),
        [(false, true), (false, true)],
        "after_save runs once per stamp, on the row stamped, and never on a repeat",
    );
    let tombstones = wreath::Entity::find()
        .filter(wreath::Column::Id.is_in(ids))
        .all(&conn)
        .await
        .expect("read the tombstones");
    assert_eq!(tombstones.len(), 2);
    for tombstone in tombstones {
        assert!(tombstone.deleted_at.is_some(), "{tombstone:?}");
        assert_eq!(
            tombstone.name, "renamed meanwhile",
            "no column of the row as loaded is written back",
        );
    }
}
