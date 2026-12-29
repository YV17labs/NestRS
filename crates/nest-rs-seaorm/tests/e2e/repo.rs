//! `src/repo.rs`'s on-conflict insert against Postgres: a key no live row
//! holds inserts the row, one a live row holds returns that row, and neither
//! aborts the unit's transaction — the writes beside it commit, with no
//! savepoint around it. A soft-deletable entity's partial index over its live
//! rows is inferred, and a key only a tombstone holds meets its violation
//! inside a savepoint. An update setting nothing, for which sea-orm sends no
//! `UPDATE`, hands back only what its scope admits. A grant's `.fields` on an update
//! is decided in the statement's own `WHERE`: the columns it permits and the hook's
//! stamp land, and a row whose grants do not permit each column stays as it was. The
//! same statement answers whether the grants keep the row as stored, and a refusal is
//! undone with what its transaction wrote, or with its atomic block alone. A read gated on `Manage` holds each row to every concrete action, in its SQL.

use std::sync::Arc;

use nest_rs_authz::__private::install_ability;
use nest_rs_authz::{Ability, AbilityBuilder, Action, with_ability};
use nest_rs_database::__private::with_request_executor;
use nest_rs_database::{
    AtomicError, ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec, atomic, run_unit,
};
use nest_rs_seaorm::__private::SeaOrmExecutor;
use nest_rs_seaorm::{Insertion, Repo, RepoError, SeaOrmConfig, SeaOrmUnitOfWork, Upsertion};
use sea_orm::prelude::Uuid;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, IdenStatic,
    IntoActiveModel, PaginatorTrait, QueryFilter, Set,
};

mod account {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "repo_probe_accounts")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub email: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

mod normalised {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "repo_probe_normalised")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub email: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    #[async_trait::async_trait]
    impl ActiveModelBehavior for ActiveModel {
        async fn before_save<C: ConnectionTrait>(mut self, _: &C, _: bool) -> Result<Self, DbErr> {
            if let sea_orm::ActiveValue::Set(email) = &self.email {
                self.email = sea_orm::ActiveValue::Set(email.to_lowercase());
            }
            Ok(self)
        }
    }
}

mod member {
    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Member", soft_delete)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "repo_probe_members")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose]
        pub email: String,
        pub deleted_at: Option<DateTimeWithTimeZone>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

mod legacy {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    /// How many saves reached the entity's `before_save`.
    pub(super) static SAVES: AtomicUsize = AtomicUsize::new(0);

    #[expose(name = "Legacy", soft_delete)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "repo_probe_legacy")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose]
        pub email: String,
        pub deleted_at: Option<DateTimeWithTimeZone>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    #[async_trait::async_trait]
    impl ActiveModelBehavior for ActiveModel {
        async fn before_save<C: ConnectionTrait>(self, _: &C, _: bool) -> Result<Self, DbErr> {
            SAVES.fetch_add(1, Ordering::SeqCst);
            Ok(self)
        }
    }
}

mod article {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "repo_probe_articles")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub org_id: Uuid,
        pub title: String,
        pub body: String,
        pub note: Option<String>,
        pub touched: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    #[async_trait::async_trait]
    impl ActiveModelBehavior for ActiveModel {
        async fn before_save<C: ConnectionTrait>(mut self, _: &C, _: bool) -> Result<Self, DbErr> {
            self.touched = sea_orm::Set(1);
            Ok(self)
        }
    }
}

/// A filing whose table computes both its tenants from its code.
mod filing {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "repo_probe_filings")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub code: String,
        pub generated_tenant: String,
        pub triggered_tenant: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// The five tables: a plain unique key, one a hook normalises, a unique key over
/// live rows alone, a unique key counting tombstones, and a row a hook stamps.
async fn db() -> DatabaseConnection {
    let conn = crate::harness::connect().await;
    crate::harness::setup_shared_table(
        &conn,
        "repo_probe_accounts",
        "CREATE TABLE IF NOT EXISTS repo_probe_accounts (
            id UUID PRIMARY KEY,
            email TEXT NOT NULL CONSTRAINT repo_probe_accounts_email_key UNIQUE
        );
        CREATE TABLE IF NOT EXISTS repo_probe_normalised (
            id UUID PRIMARY KEY,
            email TEXT NOT NULL CONSTRAINT repo_probe_normalised_email_key UNIQUE
        );
        CREATE TABLE IF NOT EXISTS repo_probe_members (
            id UUID PRIMARY KEY,
            email TEXT NOT NULL,
            deleted_at TIMESTAMPTZ
        );
        CREATE UNIQUE INDEX IF NOT EXISTS repo_probe_members_email_live
            ON repo_probe_members (email) WHERE deleted_at IS NULL;
        CREATE TABLE IF NOT EXISTS repo_probe_legacy (
            id UUID PRIMARY KEY,
            email TEXT NOT NULL CONSTRAINT repo_probe_legacy_email_key UNIQUE,
            deleted_at TIMESTAMPTZ
        );
        CREATE TABLE IF NOT EXISTS repo_probe_articles (
            id UUID PRIMARY KEY,
            org_id UUID NOT NULL,
            title TEXT NOT NULL,
            body TEXT NOT NULL,
            note TEXT,
            touched INTEGER NOT NULL DEFAULT 0
        );",
    )
    .await;
    conn
}

/// `body` as one system unit of the binding, in a transaction of its own,
/// committed on `Ok`.
async fn in_a_unit<T: Send>(
    conn: &DatabaseConnection,
    body: impl Future<Output = Result<T, RepoError>> + Send,
) -> Result<T, RepoError> {
    let binding: Arc<dyn UnitOfWork> = Arc::new(SeaOrmUnitOfWork::new(
        Arc::new(conn.clone()),
        &SeaOrmConfig::default(),
    ));
    run_unit(
        Some(&binding),
        UnitSpec::new(
            nest_rs_core::unit::HOOK,
            ExecutorScope::Job,
            TransactionPolicy::PerUnit,
        ),
        body,
        Result::is_ok,
        |why| Err(DbErr::Custom(nest_rs_core::error_message(&why)).into()),
    )
    .await
}

fn account(email: &str) -> account::ActiveModel {
    account::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(email.to_owned()),
    }
}

async fn accounts_with(conn: &DatabaseConnection, email: &str) -> u64 {
    account::Entity::find()
        .filter(account::Column::Email.eq(email))
        .count(conn)
        .await
        .expect("the probe rows are counted")
}

fn address(what: &str) -> String {
    format!("{what}-{}@probe.test", Uuid::now_v7())
}

#[tokio::test]
async fn a_key_no_live_row_holds_inserts_the_row() {
    let conn = db().await;
    let email = address("fresh");

    let inserted = in_a_unit(&conn, async {
        Repo::<account::Entity>::insert_unscoped_or_existing(
            account(&email),
            [account::Column::Email],
        )
        .await
    })
    .await
    .expect("the unit commits");

    let Insertion::New(row) = inserted else {
        panic!("no row held the key: {inserted:?}");
    };
    assert_eq!(row.email, email);
    assert_eq!(accounts_with(&conn, &email).await, 1);
}

/// The conflict is absorbed by the statement: the writes on either side of it
/// commit with the unit, which a raised violation would have aborted.
#[tokio::test]
async fn a_key_a_live_row_holds_returns_that_row_and_aborts_nothing() {
    let conn = db().await;
    let taken = address("taken");
    let held = account(&taken)
        .insert(&conn)
        .await
        .expect("a row holds the key");
    let (before, after) = (address("before"), address("after"));

    let met = in_a_unit(&conn, async {
        Repo::<account::Entity>::insert_unscoped(account(&before)).await?;
        let met = Repo::<account::Entity>::insert_unscoped_or_existing(
            account(&taken),
            [account::Column::Email],
        )
        .await?;
        Repo::<account::Entity>::insert_unscoped(account(&after)).await?;
        Ok(met)
    })
    .await
    .expect("the unit commits: no statement in it failed");

    assert_eq!(met, Insertion::Existing(held));
    for email in [&taken, &before, &after] {
        assert_eq!(accounts_with(&conn, email).await, 1, "{email}");
    }
}

/// The insert sends what the entity's `before_save` returned, so the row holding
/// the key is read by that spelling, never the one the caller wrote.
#[tokio::test]
async fn a_key_a_hook_normalises_returns_the_row_holding_what_it_wrote() {
    let conn = db().await;
    let email = address("mixed");
    let written = |email: String| normalised::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(email),
    };

    let (first, second) = in_a_unit(&conn, async {
        let key = [normalised::Column::Email];
        let first =
            Repo::<normalised::Entity>::insert_unscoped_or_existing(written(email.clone()), key)
                .await?;
        let second = Repo::<normalised::Entity>::insert_unscoped_or_existing(
            written(email.to_uppercase()),
            key,
        )
        .await?;
        Ok((first, second))
    })
    .await
    .expect("the unit commits: no statement in it failed");

    let Insertion::New(row) = first else {
        panic!("no row held the key: {first:?}");
    };
    assert_eq!(second, Insertion::Existing(row));
}

/// A partial index over live rows is inferred, so a tombstone holding the key
/// is no conflict, and the live row the insert made is the one met next.
#[tokio::test]
async fn a_soft_deletable_entitys_live_key_is_inferred_and_a_tombstone_never_met() {
    let conn = db().await;
    let email = address("member");
    member::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(email.clone()),
        deleted_at: Set(Some(nest_rs_seaorm::now())),
    }
    .insert(&conn)
    .await
    .expect("a tombstone holds the address");
    let fresh = || member::ActiveModel {
        email: Set(email.clone()),
        ..Default::default()
    };

    let (first, second) = in_a_unit(&conn, async {
        let first =
            Repo::<member::Entity>::insert_unscoped_or_existing(fresh(), [member::Column::Email])
                .await?;
        let second =
            Repo::<member::Entity>::insert_unscoped_or_existing(fresh(), [member::Column::Email])
                .await?;
        Ok((first, second))
    })
    .await
    .expect("the unit commits");

    let Insertion::New(live) = first else {
        panic!("a tombstone holds no live key: {first:?}");
    };
    assert_eq!(live.deleted_at, None);
    assert_eq!(second, Insertion::Existing(live));
}

/// A unique key counting tombstones meets one the read does not return: the
/// insert is sent again inside a savepoint, and its violation answers while
/// the unit's other writes still commit.
#[tokio::test]
async fn a_key_only_a_tombstone_holds_meets_its_violation_and_aborts_nothing() {
    let conn = db().await;
    let email = address("legacy");
    legacy::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(email.clone()),
        deleted_at: Set(Some(nest_rs_seaorm::now())),
    }
    .insert(&conn)
    .await
    .expect("a tombstone holds the address");
    let after = address("after");

    let met = in_a_unit(&conn, async {
        let met = Repo::<legacy::Entity>::insert_unscoped_or_existing(
            legacy::ActiveModel {
                email: Set(email.clone()),
                ..Default::default()
            },
            [legacy::Column::Email],
        )
        .await;
        Repo::<account::Entity>::insert_unscoped(account(&after)).await?;
        Ok(met)
    })
    .await
    .expect("the unit commits: the violation stayed in its savepoint");

    let Err(violation) = met else {
        panic!("a tombstone is never returned: {met:?}");
    };
    assert!(
        matches!(&violation, RepoError::UniqueViolation(key) if key.table() == Some("repo_probe_legacy")),
        "{violation:?}"
    );
    let printed = nest_rs_testing::printed(&violation);
    assert!(printed.contains("23505"), "{printed}");
    assert!(
        !printed.contains(&email),
        "the server's detail quotes the row: {printed}"
    );
    assert_eq!(accounts_with(&conn, &after).await, 1);
}

#[tokio::test]
async fn an_update_setting_nothing_hands_back_only_a_row_its_scope_admits() {
    let conn = db().await;
    let own = account(&address("own"))
        .insert(&conn)
        .await
        .expect("the caller's row");
    let other = account(&address("other"))
        .insert(&conn)
        .await
        .expect("another caller's row");
    let email = own.email.clone();
    let mut grants = AbilityBuilder::new();
    grants
        .can(Action::Update, account::Entity)
        .when(move |p| p.eq(account::Column::Email, email));
    let ability = grants.build().expect("valid test ability");
    let by_key = |id| account::ActiveModel {
        id: Set(id),
        ..Default::default()
    };

    let (admitted, outside, absent) = under(&conn, ability, async {
        (
            Repo::<account::Entity>::update(by_key(own.id)).await,
            Repo::<account::Entity>::update(by_key(other.id)).await,
            Repo::<account::Entity>::update(by_key(Uuid::now_v7())).await,
        )
    })
    .await;

    assert_eq!(admitted.expect("its scope admits the row"), own);
    assert!(matches!(outside, Err(RepoError::NotFound)), "{outside:?}");
    assert!(matches!(absent, Err(RepoError::NotFound)), "{absent:?}");
}

#[tokio::test]
async fn an_update_setting_nothing_hides_a_tombstone_from_a_job_too() {
    let conn = db().await;
    let tombstone = member::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(address("tombstone")),
        deleted_at: Set(Some(nest_rs_seaorm::now())),
    }
    .insert(&conn)
    .await
    .expect("a tombstone");

    let met = in_a_unit(&conn, async {
        Ok(Repo::<member::Entity>::update(member::ActiveModel {
            id: Set(tombstone.id),
            ..Default::default()
        })
        .await)
    })
    .await
    .expect("the unit commits");

    assert!(matches!(met, Err(RepoError::NotFound)), "{met:?}");
}

/// `work`, in a request unit on the pool under `ability`.
async fn under<T>(conn: &DatabaseConnection, ability: Ability, work: impl Future<Output = T>) -> T {
    with_request_executor(
        SeaOrmExecutor::Pool(conn.clone()).into(),
        install_ability(Arc::new(ability), work),
    )
    .await
}

fn granting(grants: impl FnOnce(&mut AbilityBuilder)) -> Ability {
    let mut b = AbilityBuilder::new();
    grants(&mut b);
    b.build().expect("valid test ability")
}

async fn an_article(conn: &DatabaseConnection, org_id: Uuid) -> article::Model {
    article::Entity::insert(article::ActiveModel {
        id: Set(Uuid::now_v7()),
        org_id: Set(org_id),
        title: Set("first".to_owned()),
        body: Set("as it stands".to_owned()),
        note: Set(None),
        touched: Set(0),
    })
    .exec_with_returning(conn)
    .await
    .expect("seed an article")
}

#[tokio::test]
async fn a_narrowed_update_writes_what_its_grant_permits_and_the_hooks_stamp() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let row = an_article(&conn, org).await;
    let ability = granting(|b| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.eq(article::Column::OrgId, org))
            .fields([article::Column::Title]);
    });
    let mut active = row.clone().into_active_model();
    active.title = Set("second".to_owned());

    let updated = under(&conn, ability, Repo::<article::Entity>::update(active))
        .await
        .expect("the grant permits the title");

    assert_eq!(updated.title, "second");
    assert_eq!(updated.touched, 1, "the hook's stamp needs no grant");
    assert_eq!(updated.body, row.body);
}

/// As a read's columns are the union of the grants its row meets, so a write's: a
/// row meeting one grant takes what that one permits, and only a row meeting both
/// takes both columns, in one statement, atomically.
#[tokio::test]
async fn a_row_is_written_only_where_its_grants_permit_each_column() {
    let conn = db().await;
    let (titles, bodies) = (Uuid::now_v7(), Uuid::now_v7());
    let in_titles = an_article(&conn, titles).await;
    let in_bodies = an_article(&conn, bodies).await;
    let two_grants = || {
        granting(|b| {
            b.can(Action::Update, article::Entity)
                .when(|p| p.eq(article::Column::OrgId, titles))
                .fields([article::Column::Title]);
            b.can(Action::Update, article::Entity)
                .when(|p| p.eq(article::Column::OrgId, bodies))
                .fields([article::Column::Body]);
        })
    };
    let title_of = |row: &article::Model| {
        let mut active = row.clone().into_active_model();
        active.title = Set("second".to_owned());
        active
    };

    let written = under(
        &conn,
        two_grants(),
        Repo::<article::Entity>::update(title_of(&in_titles)),
    )
    .await
    .expect("the row's grant permits it");
    assert_eq!(written.title, "second");

    let outside = under(
        &conn,
        two_grants(),
        Repo::<article::Entity>::update(title_of(&in_bodies)),
    )
    .await;
    assert!(matches!(outside, Err(RepoError::NotFound)), "{outside:?}");
    let stands = article::Entity::find_by_id(in_bodies.id)
        .one(&conn)
        .await
        .expect("read an article");
    assert_eq!(stands.as_ref(), Some(&in_bodies));

    let mut both = title_of(&in_titles);
    both.body = Set("rewritten".to_owned());
    let no_row_meets_both = under(&conn, two_grants(), Repo::<article::Entity>::update(both)).await;
    assert!(
        matches!(no_row_meets_both, Err(RepoError::NotFound)),
        "{no_row_meets_both:?}",
    );
}

#[tokio::test]
async fn an_update_under_no_field_list_writes_every_column_it_sets() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let row = an_article(&conn, org).await;
    let ability = granting(|b| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.eq(article::Column::OrgId, org));
    });
    let mut active = row.clone().into_active_model();
    active.body = Set("rewritten".to_owned());
    active.note = Set(Some("added".to_owned()));

    let updated = under(&conn, ability, Repo::<article::Entity>::update(active))
        .await
        .expect("no list, no limit");

    assert_eq!(updated.body, "rewritten");
    assert_eq!(updated.note.as_deref(), Some("added"));
}

/// Read every row of the org, change only one's: the rows a `Manage` read admits are
/// the ones every concrete action admits, decided by the database.
fn managing_one(org: Uuid, mine: Uuid) -> Ability {
    granting(|b| {
        for action in [Action::Read, Action::Create] {
            b.can(action, article::Entity)
                .when(move |p| p.eq(article::Column::OrgId, org));
        }
        for action in [Action::Update, Action::Delete] {
            b.can(action, article::Entity)
                .when(move |p| p.eq(article::Column::Id, mine));
        }
    })
}

#[tokio::test]
async fn a_read_gated_on_manage_admits_the_rows_every_action_admits() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let mine = an_article(&conn, org).await;
    let theirs = an_article(&conn, org).await;

    let (managed, read) = under(&conn, managing_one(org, mine.id), async {
        let in_org = || article::Column::OrgId.eq(org);
        let managed = Repo::<article::Entity>::scoped(Action::Manage)
            .filter(in_org())
            .all()
            .await
            .expect("the managed rows are read");
        let read = Repo::<article::Entity>::scoped(Action::Read)
            .filter(in_org())
            .count()
            .await
            .expect("the readable rows are counted");
        (managed, read)
    })
    .await;

    assert_eq!(read, 2, "`Read` admits both: {theirs:?}");
    assert_eq!(managed, [mine], "`Update` and `Delete` admit one row");
}

#[tokio::test]
async fn an_instance_check_on_manage_answers_per_row_in_sql() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let mine = an_article(&conn, org).await;
    let theirs = an_article(&conn, org).await;

    let (on_mine, on_theirs) = under(&conn, managing_one(org, mine.id), async {
        (
            Repo::<article::Entity>::can(Action::Manage, &mine).await,
            Repo::<article::Entity>::can(Action::Manage, &theirs).await,
        )
    })
    .await;

    assert!(on_mine.expect("the check runs"));
    assert!(!on_theirs.expect("the check runs"));
}

mod balance {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use sea_orm::entity::prelude::*;

    /// How many saves reached the entity's `before_save`.
    pub(super) static SAVES: AtomicUsize = AtomicUsize::new(0);

    /// The `insert` flag each `after_save` was handed, in order.
    pub(super) static SAVED: Mutex<Vec<bool>> = Mutex::new(Vec::new());

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "repo_probe_balances")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub account: String,
        pub amount: i64,
        pub note: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    #[async_trait::async_trait]
    impl ActiveModelBehavior for ActiveModel {
        async fn before_save<C: ConnectionTrait>(self, _: &C, _: bool) -> Result<Self, DbErr> {
            SAVES.fetch_add(1, Ordering::SeqCst);
            Ok(self)
        }

        async fn after_save<C: ConnectionTrait>(
            model: Model,
            _: &C,
            insert: bool,
        ) -> Result<Model, DbErr> {
            SAVED
                .lock()
                .expect("no test panicked holding it")
                .push(insert);
            Ok(model)
        }
    }
}

/// A projection keyed by a natural key, its amount refused below zero.
async fn balances() -> DatabaseConnection {
    let conn = crate::harness::connect().await;
    crate::harness::setup_shared_table(
        &conn,
        "repo_probe_balances",
        "CREATE TABLE IF NOT EXISTS repo_probe_balances (
            id UUID PRIMARY KEY,
            account TEXT NOT NULL CONSTRAINT repo_probe_balances_account_key UNIQUE,
            amount BIGINT NOT NULL CHECK (amount >= 0),
            note TEXT
        );",
    )
    .await;
    conn
}

fn balance(account: &str, amount: i64) -> balance::ActiveModel {
    balance::ActiveModel {
        id: Set(Uuid::now_v7()),
        account: Set(account.to_owned()),
        amount: Set(amount),
        ..Default::default()
    }
}

async fn balance_of(conn: &DatabaseConnection, account: &str) -> Vec<balance::Model> {
    balance::Entity::find()
        .filter(balance::Column::Account.eq(account))
        .all(conn)
        .await
        .expect("the probe rows are read")
}

/// A key no row holds inserts; the same key written again updates the row it
/// met, keeping its primary key and every column the second write left unset, and
/// the writes beside it commit with the unit. Each answer says which it was, and so
/// does the flag `after_save` is handed.
#[tokio::test]
async fn an_upsert_inserts_then_overwrites_the_row_holding_its_key() {
    let conn = balances().await;
    let account = address("upsert");
    let logs = nest_rs_testing::LogCapture::install();

    let (first, second) = in_a_unit(&conn, async {
        let noted = balance::ActiveModel {
            note: Set(Some("kept".to_owned())),
            ..balance(&account, 100)
        };
        let first =
            Repo::<balance::Entity>::upsert_unscoped(noted, [balance::Column::Account]).await?;
        let second = Repo::<balance::Entity>::upsert_unscoped(
            balance(&account, 250),
            [balance::Column::Account],
        )
        .await?;
        Ok((first, second))
    })
    .await
    .expect("the unit commits: no statement in it failed");

    let Upsertion::New(first) = first else {
        panic!("no row held the key: {first:?}");
    };
    let Upsertion::Updated(second) = second else {
        panic!("the first row held the key: {second:?}");
    };
    assert_eq!(
        second.id, first.id,
        "a conflicting row keeps its primary key"
    );
    assert_eq!(second.amount, 250);
    assert_eq!(
        second.note.as_deref(),
        Some("kept"),
        "a column the second write left unset stands"
    );
    assert_eq!(balance_of(&conn, &account).await, vec![second]);
    assert_eq!(
        *balance::SAVED.lock().expect("no test panicked holding it"),
        [true, false]
    );
    assert_eq!(
        balance::SAVES.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "before_save runs once per upsert, on an insert and on an update"
    );
    let said = logs.find(nest_rs_seaorm::target::ORM, "upsert unscoped");
    assert_eq!(
        said.iter()
            .map(|event| (
                event.level.as_str(),
                event.field("entity"),
                event.field("inserted")
            ))
            .collect::<Vec<_>>(),
        [true, false].map(|inserted| (
            "trace",
            Some("repo_probe_balances".to_owned()),
            Some(inserted.to_string())
        )),
        "{said:#?}"
    );
}

/// A partial index over live rows is inferred, so a tombstone holding the key is
/// neither met nor written: the upsert inserts a live row, and the next one
/// updates that row.
#[tokio::test]
async fn an_upsert_over_a_live_key_never_meets_a_tombstone() {
    let conn = db().await;
    let email = address("member-upsert");
    let tombstone = member::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(email.clone()),
        deleted_at: Set(Some(nest_rs_seaorm::now())),
    }
    .insert(&conn)
    .await
    .expect("a tombstone holds the address");
    let fresh = || member::ActiveModel {
        email: Set(email.clone()),
        ..Default::default()
    };

    let (first, second) = in_a_unit(&conn, async {
        let first =
            Repo::<member::Entity>::upsert_unscoped(fresh(), [member::Column::Email]).await?;
        let second =
            Repo::<member::Entity>::upsert_unscoped(fresh(), [member::Column::Email]).await?;
        Ok((first, second))
    })
    .await
    .expect("the unit commits");

    let Upsertion::New(live) = first else {
        panic!("a tombstone holds no live key: {first:?}");
    };
    assert_eq!(live.deleted_at, None);
    let Upsertion::Updated(updated) = second else {
        panic!("the live row held the key: {second:?}");
    };
    assert_eq!(updated.id, live.id);
    let stored = member::Entity::find_by_id(tombstone.id)
        .one(&conn)
        .await
        .expect("the tombstone is read")
        .expect("the tombstone stands");
    assert_eq!(stored, tombstone, "the tombstone was not written");
}

/// A unique key counting tombstones meets one the update may not land on: the
/// statement writes nothing, the insert is sent again inside a savepoint, and its
/// violation answers while the unit's other writes still commit.
#[tokio::test]
async fn an_upsert_meeting_a_tombstone_its_index_counts_answers_the_violation_and_aborts_nothing() {
    let conn = db().await;
    let email = address("legacy-upsert");
    let tombstone = legacy::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(email.clone()),
        deleted_at: Set(Some(nest_rs_seaorm::now())),
    }
    .insert(&conn)
    .await
    .expect("a tombstone holds the address");
    let after = address("after-upsert");
    let hooked = legacy::SAVES.load(std::sync::atomic::Ordering::SeqCst);

    let met = in_a_unit(&conn, async {
        let met = Repo::<legacy::Entity>::upsert_unscoped(
            legacy::ActiveModel {
                email: Set(email.clone()),
                deleted_at: Set(None),
                ..Default::default()
            },
            [legacy::Column::Email],
        )
        .await;
        Repo::<account::Entity>::insert_unscoped(account(&after)).await?;
        Ok(met)
    })
    .await
    .expect("the unit commits: the violation stayed in its savepoint");

    let Err(violation) = met else {
        panic!("a tombstone is never updated: {met:?}");
    };
    assert!(
        matches!(&violation, RepoError::UniqueViolation(key) if key.table() == Some("repo_probe_legacy")),
        "{violation:?}"
    );
    let stored = legacy::Entity::find_by_id(tombstone.id)
        .one(&conn)
        .await
        .expect("the tombstone is read")
        .expect("the tombstone stands");
    assert_eq!(stored, tombstone, "never un-deleted");
    assert_eq!(accounts_with(&conn, &after).await, 1);
    assert_eq!(
        legacy::SAVES.load(std::sync::atomic::Ordering::SeqCst) - hooked,
        1,
        "the insert sent again carries the row the hook made once"
    );
}

/// A value the table refuses is classified as such, never as a failure that
/// may clear.
#[tokio::test]
async fn an_upsert_the_table_refuses_is_rejected() {
    let conn = balances().await;
    let account = address("refused");

    let refused = in_a_unit(&conn, async {
        Repo::<balance::Entity>::upsert_unscoped(balance(&account, -1), [balance::Column::Account])
            .await
    })
    .await
    .expect_err("a negative amount breaks the CHECK");

    assert!(
        matches!(&refused, RepoError::Rejected(d) if d.sqlstate() == "23514"),
        "{refused:?}"
    );
    assert!(balance_of(&conn, &account).await.is_empty());
}

/// One statement patches the rows both the caller's scope and the condition admit:
/// a row the condition names outside the scope, and one inside it the condition
/// leaves out, both stand.
#[tokio::test]
async fn update_many_patches_only_the_rows_its_scope_and_its_condition_admit() {
    let conn = db().await;
    let (org, other) = (Uuid::now_v7(), Uuid::now_v7());
    let mine = an_article(&conn, org).await;
    let beside = an_article(&conn, org).await;
    let theirs = an_article(&conn, other).await;
    let ability = granting(|b| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.eq(article::Column::OrgId, org));
    });

    let touched = under(
        &conn,
        ability,
        Repo::<article::Entity>::update_many(
            article::ActiveModel {
                note: Set(Some("audited".to_owned())),
                ..Default::default()
            },
            article::Column::Id.is_in([mine.id, theirs.id]),
        ),
    )
    .await
    .expect("the patch is sent");

    assert_eq!(touched, 1);
    for (row, note) in [(&mine, Some("audited")), (&theirs, None), (&beside, None)] {
        let stored = article::Entity::find_by_id(row.id)
            .one(&conn)
            .await
            .expect("the article is read")
            .expect("the article stands");
        assert_eq!(stored.note.as_deref(), note, "{}", row.id);
    }
}

/// `Update` on the articles of `org` that are not sealed, whatever column it sets.
fn updating_in(org: Uuid) -> Ability {
    granting(|b| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.ne(article::Column::Body, "sealed"))
            .when(|p| p.eq(article::Column::OrgId, org));
    })
}

/// What `updating_in` refuses, and the column it names: a patch refused before it is sent, and one
/// only the database refuses.
fn refused_by_updating_in(other: Uuid) -> [(article::ActiveModel, &'static str); 2] {
    let handed = article::ActiveModel {
        org_id: Set(other),
        ..Default::default()
    };
    let sealed = article::ActiveModel {
        body: Set("sealed".to_owned()),
        ..Default::default()
    };
    [(handed, "org_id"), (sealed, "body")]
}

fn update_of(
    row: &article::Model,
    patch: article::ActiveModel,
) -> impl Future<Output = Result<article::Model, RepoError>> {
    Repo::<article::Entity>::update(article::ActiveModel {
        id: Set(row.id),
        ..patch
    })
}

fn retitled(row: &article::Model, title: &str) -> article::ActiveModel {
    article::ActiveModel {
        title: Set(title.to_owned()),
        ..row.clone().into_active_model()
    }
}

async fn stored(conn: &DatabaseConnection, row: &article::Model) -> article::Model {
    article::Entity::find_by_id(row.id)
        .one(conn)
        .await
        .expect("the article is read")
        .expect("the article stands")
}

const OUTSIDE_AS_WRITTEN: &str = "access denied — the row as written is outside the caller's scope";

/// The answer refuses the row as written, naming `column` alone.
#[track_caller]
fn assert_refused<T: std::fmt::Debug>(answer: &Result<T, RepoError>, column: &str) {
    assert!(
        matches!(answer, Err(RepoError::Forbidden { columns, .. }) if columns == &[column]),
        "{answer:?}",
    );
}

#[tokio::test]
async fn a_refused_update_is_said_once_and_its_row_stands() {
    let conn = db().await;
    let (org, other) = (Uuid::now_v7(), Uuid::now_v7());
    let row = an_article(&conn, org).await;

    for (patch, column) in refused_by_updating_in(other) {
        let logs = nest_rs_testing::LogCapture::install();

        let refused = under(&conn, updating_in(org), update_of(&row, patch)).await;

        assert_refused(&refused, column);
        assert_eq!(stored(&conn, &row).await, row);
        let line = logs.expect_one(nest_rs_seaorm::target::ORM, OUTSIDE_AS_WRITTEN);
        assert_eq!(line.level, "warn");
        assert_eq!(line.field("entity").as_deref(), Some("repo_probe_articles"));
        assert_eq!(line.field("columns").as_deref(), Some("org_id,body"));
        assert!(!line.quotes(&other.to_string()), "{line:?}");
        assert!(!line.quotes("sealed"), "{line:?}");
    }
}

/// The update sets the code alone, and the table moves the row to another tenant, in the
/// column the caller's grant reads.
async fn the_tenant_a_table_computes_is_held(tenant: filing::Column) {
    let conn = crate::harness::connect().await;
    crate::harness::setup_shared_table(
        &conn,
        "repo_probe_filings",
        "CREATE TABLE IF NOT EXISTS repo_probe_filings (
            id UUID PRIMARY KEY,
            code TEXT NOT NULL,
            generated_tenant TEXT GENERATED ALWAYS AS (lower(code)) STORED,
            triggered_tenant TEXT NOT NULL DEFAULT 'acme'
        );
        CREATE OR REPLACE FUNCTION repo_probe_filed() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN NEW.triggered_tenant := lower(NEW.code); RETURN NEW; END $$;
        CREATE OR REPLACE TRIGGER repo_probe_filed BEFORE UPDATE ON repo_probe_filings
            FOR EACH ROW EXECUTE FUNCTION repo_probe_filed();",
    )
    .await;
    let id = Uuid::now_v7();
    let coded = |code: &str| filing::ActiveModel {
        code: Set(code.to_owned()),
        ..Default::default()
    };
    filing::Entity::insert(filing::ActiveModel {
        id: Set(id),
        ..coded("acme")
    })
    .exec_without_returning(&conn)
    .await
    .expect("seed a filing");
    let of_acme = || {
        granting(|b| {
            b.can(Action::Update, filing::Entity)
                .when(|p| p.eq(tenant, "acme"));
        })
    };
    let update = |code: &str| {
        let filing = filing::ActiveModel {
            id: Set(id),
            ..coded(code)
        };
        under(&conn, of_acme(), Repo::<filing::Entity>::update(filing))
    };

    let logs = nest_rs_testing::LogCapture::install();
    let one = update("other").await.map(|_| 1);
    let patch = Repo::<filing::Entity>::update_many(coded("other"), filing::Column::Id.eq(id));
    for refused in [one, under(&conn, of_acme(), patch).await] {
        assert!(
            matches!(&refused, Err(RepoError::Forbidden { columns, .. }) if columns.is_empty()),
            "its caller never sent the tenant: {refused:?}",
        );
    }
    let lines = logs.find(nest_rs_seaorm::target::ORM, OUTSIDE_AS_WRITTEN);
    assert_eq!(lines.len(), 2, "one per refusal");
    for line in lines {
        assert_eq!(line.field("columns").as_deref(), Some(tenant.as_str()));
    }
    let kept = update("ACME")
        .await
        .expect("neither moved it, nor does this");
    assert_eq!(kept.code, "ACME");
}

#[tokio::test]
async fn a_generated_column_moving_a_row_to_another_tenant_is_refused() {
    the_tenant_a_table_computes_is_held(filing::Column::GeneratedTenant).await;
}

#[tokio::test]
async fn a_trigger_moving_a_row_to_another_tenant_is_refused() {
    the_tenant_a_table_computes_is_held(filing::Column::TriggeredTenant).await;
}

/// `NULL <> 'sealed'` is neither true nor false: no grant admits the row.
#[tokio::test]
async fn a_condition_sql_leaves_unknown_admits_no_row_written() {
    let conn = db().await;
    let open = article::ActiveModel {
        note: Set(Some("open".to_owned())),
        ..an_article(&conn, Uuid::now_v7()).await.into_active_model()
    };
    let row = open.update(&conn).await.expect("open the article");
    let unsealed = granting(|b| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.ne(article::Column::Note, "sealed"));
    });

    let cleared = Repo::<article::Entity>::update(article::ActiveModel {
        note: Set(None),
        ..row.clone().into_active_model()
    });

    assert_refused(&under(&conn, unsealed, cleared).await, "note");
    assert_eq!(stored(&conn, &row).await, row);
}

/// The patch keeps the second row inside its grant and takes the first out of every one: a
/// count of the rows kept would read as success.
#[tokio::test]
async fn one_row_leaving_its_grants_refuses_a_whole_bulk_patch() {
    let conn = db().await;
    let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
    let leaves = an_article(&conn, a).await;
    let stays = retitled(&an_article(&conn, b).await, "second");
    let stays = stays.update(&conn).await.expect("retitle B's article");
    let ability = granting(|rules| {
        for (org, title) in [(a, "first"), (b, "second")] {
            rules.can(Action::Update, article::Entity).when(|p| {
                p.all([
                    p.eq(article::Column::OrgId, org),
                    p.eq(article::Column::Title, title),
                ])
            });
        }
    });

    let handed = Repo::<article::Entity>::update_many(
        article::ActiveModel {
            org_id: Set(b),
            ..Default::default()
        },
        article::Column::Id.is_in([leaves.id, stays.id]),
    );

    assert_refused(&under(&conn, ability, handed).await, "org_id");
    assert_eq!(stored(&conn, &leaves).await, leaves);
    assert_eq!(stored(&conn, &stays).await, stays);
}

/// Its key addresses a row and is written nowhere: one the caller's grants do not hold is a row
/// out of reach, and its unit goes on.
#[tokio::test]
async fn an_update_of_a_row_its_grants_hold_by_key_finds_no_other() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let (mine, other) = (an_article(&conn, org).await, an_article(&conn, org).await);
    let retitled = |row: &article::Model| {
        Repo::<article::Entity>::update(article::ActiveModel {
            id: Set(row.id),
            title: Set("second".to_owned()),
            ..Default::default()
        })
    };

    let unit = with_ability(Arc::new(managing_one(org, mine.id)), async {
        let refused = retitled(&other).await;
        assert!(matches!(refused, Err(RepoError::NotFound)), "{refused:?}");
        retitled(&mine).await
    });

    let kept = in_a_unit(&conn, unit).await.expect("the unit commits");
    assert_eq!(stored(&conn, &mine).await, kept);
    assert_eq!(stored(&conn, &other).await, other);
}

#[tokio::test]
async fn a_refused_update_its_body_swallows_is_undone_with_its_whole_unit() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let (row, beside) = (an_article(&conn, org).await, an_article(&conn, org).await);

    for (patch, column) in refused_by_updating_in(Uuid::now_v7()) {
        for bulk in [false, true] {
            let patch = patch.clone();
            let unit = with_ability(Arc::new(updating_in(org)), async {
                Repo::<article::Entity>::update(retitled(&beside, "second")).await?;
                if bulk {
                    let only = article::Column::Id.eq(row.id);
                    let refused = Repo::<article::Entity>::update_many(patch, only).await;
                    assert_refused(&refused, column);
                } else {
                    assert_refused(&update_of(&row, patch).await, column);
                }
                Ok(())
            });
            assert!(in_a_unit(&conn, unit).await.is_err(), "nothing is kept");
            for row in [&row, &beside] {
                assert_eq!(stored(&conn, row).await, *row);
            }
        }
    }
}

#[tokio::test]
async fn an_update_refused_in_an_atomic_block_is_undone_alone() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let (row, beside) = (an_article(&conn, org).await, an_article(&conn, org).await);

    for (patch, column) in refused_by_updating_in(Uuid::now_v7()) {
        let title = format!("beside {column}");
        let unit = with_ability(Arc::new(updating_in(org)), async {
            assert_refused(&atomic(update_of(&row, patch)).await, column);
            Repo::<article::Entity>::update(retitled(&beside, &title)).await
        });

        let kept = in_a_unit(&conn, unit).await.expect("the unit commits");
        assert_eq!(kept.title, title);
        assert_eq!(stored(&conn, &beside).await, kept);
        assert_eq!(stored(&conn, &row).await, row);
    }
}

#[tokio::test]
async fn an_atomic_block_swallowing_a_refusal_is_undone_and_says_so() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let row = an_article(&conn, org).await;

    for (patch, column) in refused_by_updating_in(Uuid::now_v7()) {
        let unit = with_ability(Arc::new(updating_in(org)), async {
            let block = atomic(async {
                assert_refused(&update_of(&row, patch).await, column);
                Ok::<_, AtomicError>(())
            });
            assert!(matches!(block.await, Err(AtomicError::Poisoned { .. })));
            Ok(())
        });

        in_a_unit(&conn, unit).await.expect("the unit commits");
        assert_eq!(stored(&conn, &row).await, row);
    }
}

#[tokio::test]
async fn an_update_leaves_a_state_its_rule_says_in_from() {
    let conn = db().await;
    let org = Uuid::now_v7();
    let row = an_article(&conn, org).await;
    let publishing = |title| {
        let ability = granting(|b| {
            b.can(Action::Update, article::Entity)
                .when(|p| p.eq(article::Column::OrgId, org))
                .from(|p| p.eq(article::Column::Title, "first"));
        });
        under(
            &conn,
            ability,
            Repo::<article::Entity>::update(retitled(&row, title)),
        )
    };

    let left = publishing("second").await.expect("it starts where it may");
    assert_eq!(left.title, "second");
    let again = publishing("third").await;
    assert!(matches!(again, Err(RepoError::NotFound)), "{again:?}");
}

/// The other grant starts from a state this row is not in: it must not admit the row written,
/// or a caller gives away a row that was only ever theirs.
#[tokio::test]
async fn a_from_grant_admits_no_row_that_started_outside_it() {
    let conn = db().await;
    let (org, other) = (Uuid::now_v7(), Uuid::now_v7());
    let mine = article::ActiveModel {
        note: Set(Some("mine".to_owned())),
        ..an_article(&conn, org).await.into_active_model()
    };
    let row = mine.update(&conn).await.expect("sign the article");
    let org_or_unclaimed = |b: &mut AbilityBuilder| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.eq(article::Column::OrgId, org));
        b.can(Action::Update, article::Entity)
            .from(|p| p.is_null(article::Column::Note));
    };
    let author_or_draft = |b: &mut AbilityBuilder| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.eq(article::Column::Note, "mine"));
        b.can(Action::Update, article::Entity)
            .when(|p| p.eq(article::Column::OrgId, org))
            .from(|p| p.eq(article::Column::Title, "draft"));
    };
    let handed = article::ActiveModel {
        org_id: Set(other),
        ..Default::default()
    };
    let signed_away = article::ActiveModel {
        note: Set(Some("theirs".to_owned())),
        ..Default::default()
    };

    for (ability, patch, column) in [
        (granting(org_or_unclaimed), handed, "org_id"),
        (granting(author_or_draft), signed_away, "note"),
    ] {
        let one = article::ActiveModel {
            id: Set(row.id),
            ..patch.clone()
        };
        let only = article::Column::Id.eq(row.id);
        under(&conn, ability, async {
            assert_refused(&Repo::<article::Entity>::update(one).await, column);
            assert_refused(
                &Repo::<article::Entity>::update_many(patch, only).await,
                column,
            );
        })
        .await;
        assert_eq!(stored(&conn, &row).await, row);
    }
}

#[tokio::test]
async fn an_update_is_judged_in_its_one_statement_and_no_savepoint() {
    db().await;
    let (_app, pool) = crate::statements::pool().await;
    let org = Uuid::now_v7();
    let (one, two) = (an_article(&pool, org).await, an_article(&pool, org).await);
    let sent = ["BEGIN", "UPDATE repo_probe_articles", "COMMIT"];

    crate::statements::record_operations();
    let update = Repo::<article::Entity>::update(retitled(&one, "second"));
    let unit = with_ability(Arc::new(updating_in(org)), update);
    in_a_unit(&pool, unit).await.expect("the unit commits");
    assert_eq!(crate::statements::recorded(), sent);

    crate::statements::record_operations();
    let patch = Repo::<article::Entity>::update_many(
        article::ActiveModel {
            title: Set("third".to_owned()),
            ..Default::default()
        },
        article::Column::Id.is_in([one.id, two.id]),
    );
    let touched = under(&pool, updating_in(org), patch).await;
    assert!(matches!(touched, Ok(2)), "{touched:?}");
    assert_eq!(crate::statements::recorded(), sent, "on the pool, its own");
}
