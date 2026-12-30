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
//! undone with what its transaction wrote, or with its atomic block alone. A read gated
//! on `Manage` holds each row to every concrete action, in its SQL.

use std::sync::Arc;

use nest_rs_authz::__private::install_ability;
use nest_rs_authz::{Ability, AbilityBuilder, Action, with_ability};
use nest_rs_database::__private::with_request_executor;
use nest_rs_database::{ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec, atomic, run_unit};
use nest_rs_seaorm::__private::SeaOrmExecutor;
use nest_rs_seaorm::{Insertion, Repo, RepoError, SeaOrmConfig, SeaOrmUnitOfWork};
use nest_rs_testing::EphemeralDatabase;
use sea_orm::prelude::Uuid;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, IdenStatic,
    IntoActiveModel, PaginatorTrait, QueryFilter, Set, Value,
};

use crate::harness::{ProbeMigrator, ProbeTables};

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
    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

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

    impl ActiveModelBehavior for ActiveModel {}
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

/// A filing whose table computes its tenant from its code.
mod filing {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "filings")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub code: String,
        pub tenant: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

struct Filings;

impl ProbeTables for Filings {
    fn ddl() -> String {
        "CREATE TABLE filings (
            id UUID PRIMARY KEY,
            code TEXT NOT NULL,
            tenant TEXT GENERATED ALWAYS AS (nullif(lower(code), 'other')) STORED
        );"
        .to_owned()
    }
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

/// `Update` on the articles of `org` that are not sealed, whatever column it sets.
fn updating_in(org: Uuid) -> Ability {
    granting(|b| {
        b.can(Action::Update, article::Entity)
            .when(|p| p.ne(article::Column::Body, "sealed"))
            .when(|p| p.eq(article::Column::OrgId, org));
    })
}

/// `row`'s update setting `column` alone.
fn setting(
    row: &article::Model,
    column: article::Column,
    value: impl Into<Value>,
) -> impl Future<Output = Result<article::Model, RepoError>> {
    let mut active = row.clone().into_active_model();
    active.set(column, value.into());
    Repo::<article::Entity>::update(active)
}

async fn stored(conn: &DatabaseConnection, row: &article::Model) -> article::Model {
    let read = article::Entity::find_by_id(row.id).one(conn).await;
    read.expect("the article is read").expect("it stands")
}

/// The answer refuses the row as written, naming `sent` alone.
#[track_caller]
fn assert_refused<T: std::fmt::Debug>(answer: &Result<T, RepoError>, sent: &[&str]) {
    assert!(
        matches!(answer, Err(RepoError::Forbidden { columns, .. }) if columns == sent),
        "{answer:?}",
    );
}

/// The one line `logs` holds of a refused row.
#[track_caller]
fn refusal(logs: &nest_rs_testing::LogCapture) -> nest_rs_testing::CapturedEvent {
    logs.expect_one(
        nest_rs_seaorm::target::ORM,
        "access denied — the row as written is outside the caller's scope",
    )
}

#[tokio::test]
async fn an_update_handing_its_row_to_another_org_is_refused_and_the_row_stands() {
    let conn = db().await;
    let (org, other) = (Uuid::now_v7(), Uuid::now_v7());
    let row = an_article(&conn, org).await;
    let sealed = setting(&row, article::Column::Body, "sealed");
    assert_refused(&under(&conn, updating_in(org), sealed).await, &["body"]);
    let logs = nest_rs_testing::LogCapture::install();

    let handed = setting(&row, article::Column::OrgId, other);
    assert_refused(&under(&conn, updating_in(org), handed).await, &["org_id"]);

    assert_eq!(stored(&conn, &row).await, row);
    let line = refusal(&logs);
    assert_eq!(line.level, "warn");
    assert_eq!(line.field("entity").as_deref(), Some("repo_probe_articles"));
    assert_eq!(line.field("columns").as_deref(), Some("org_id"));
    assert!(!line.quotes(&other.to_string()), "{line:?}");
}

/// The update sets the code alone, and the table takes the row out of its tenant: a rule
/// that holds of a `NULL` neither way does not admit it. Its line names the column its
/// caller never sent.
#[tokio::test]
async fn a_tenant_the_table_computes_is_held_as_stored() {
    let own = EphemeralDatabase::create::<ProbeMigrator<Filings>>().await;
    let own = own.expect("a database of the test's own");
    let conn = DatabaseConnection::clone(&own.connection());
    let id = Uuid::now_v7();
    let coded = |code: &str| filing::ActiveModel {
        id: Set(id),
        code: Set(code.to_owned()),
        ..Default::default()
    };
    let seeded = filing::Entity::insert(coded("acme")).exec_without_returning(&conn);
    seeded.await.expect("seed a filing");
    let update = |code: &str| {
        let of_acme = granting(|b| {
            b.can(Action::Update, filing::Entity)
                .when(|p| p.eq(filing::Column::Tenant, "acme"));
        });
        under(&conn, of_acme, Repo::<filing::Entity>::update(coded(code)))
    };

    let logs = nest_rs_testing::LogCapture::install();
    assert_refused(&update("other").await, &[]);
    assert_eq!(refusal(&logs).field("columns").as_deref(), Some("tenant"));
    assert_eq!(update("ACME").await.expect("it stays").code, "ACME");
}

/// A denial bars the row written too, and what the hook set is the line's to name, not the
/// caller's to hear.
#[tokio::test]
async fn a_denial_bars_the_row_a_hook_writes() {
    let conn = db().await;
    let row = an_article(&conn, Uuid::now_v7()).await;
    let logs = nest_rs_testing::LogCapture::install();
    let untouched = granting(|b| {
        b.can(Action::Update, article::Entity);
        b.cannot(Action::Update, article::Entity)
            .when(|p| p.eq(article::Column::Touched, 1));
    });

    let retitled = setting(&row, article::Column::Title, "second");
    assert_refused(&under(&conn, untouched, retitled).await, &[]);
    let line = refusal(&logs);
    assert_eq!(line.field("columns").as_deref(), Some("touched"));
    let hint = line.field("hint").expect("it says what to do");
    assert!(
        hint.contains("`update` rules") && hint.contains("rewrite the `cannot`"),
        "{hint}"
    );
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

/// Its unit goes on past an atomic block alone, whether the block answers for the refusal
/// or swallows it, and whether the database refused the row or it was never sent.
#[tokio::test]
async fn a_refused_update_is_undone_with_the_transaction_it_ran_in() {
    let conn = db().await;
    let (org, other) = (Uuid::now_v7(), Uuid::now_v7());
    for (column, value) in [
        (article::Column::OrgId, Value::from(other)),
        (article::Column::Body, Value::from("sealed")),
    ] {
        let (row, beside) = (an_article(&conn, org).await, an_article(&conn, org).await);
        let sent = [column.as_str()];
        let refused = || setting(&row, column, value.clone());
        let retitling = || setting(&beside, article::Column::Title, "second");

        let unit = with_ability(Arc::new(updating_in(org)), async {
            retitling().await?;
            assert_refused(&refused().await, &sent);
            Ok(())
        });
        assert!(in_a_unit(&conn, unit).await.is_err(), "nothing is kept");
        assert_eq!(stored(&conn, &beside).await, beside);

        let unit = with_ability(Arc::new(updating_in(org)), async {
            assert_refused(&atomic(refused()).await, &sent);
            let swallowing = atomic(async {
                assert_refused(&refused().await, &sent);
                Ok::<_, RepoError>(())
            });
            assert!(swallowing.await.is_err(), "nothing it wrote stands");
            retitling().await
        });
        let kept = in_a_unit(&conn, unit).await.expect("the unit commits");
        assert_eq!(stored(&conn, &beside).await, kept);
        assert_eq!(stored(&conn, &row).await, row);
    }
}

/// The second grant names the state arrived at, and lets a row already in it change nothing
/// but that state. One naming a state without the column that reaches it admits none there,
/// whether the write's own values decide the second grant's rule or the database alone.
#[tokio::test]
async fn an_update_leaves_a_state_for_one_a_second_grant_names() {
    use article::Column::{Body, Title};
    let conn = db().await;
    for decided in [true, false] {
        let row = an_article(&conn, Uuid::now_v7()).await;
        let publishing = |column, value: &'static str| {
            let ability = granting(|b| {
                b.can(Action::Update, article::Entity)
                    .when(|p| p.eq(Title, "first"));
                b.can(Action::Update, article::Entity)
                    .when(|p| {
                        if decided {
                            p.eq(Title, "published")
                        } else {
                            p.not(p.ne(Title, "published"))
                        }
                    })
                    .fields([Title]);
                b.can(Action::Update, article::Entity)
                    .when(|p| p.eq(Title, "archived"))
                    .fields([Body]);
            });
            under(&conn, ability, setting(&row, column, value))
        };

        assert_refused(&publishing(Title, "archived").await, &["title"]);
        let left = publishing(Title, "published").await;
        assert_eq!(left.expect("a grant names it").title, "published");
        let closed = publishing(Body, "rewritten").await;
        assert!(matches!(closed, Err(RepoError::NotFound)), "{closed:?}");
    }
}

/// What its caller sets beside the stamp is held to the `Delete` grants, whose `.fields`
/// narrow no soft delete, and the stamp alone to none: this one reads it. So it is where only
/// the database decides the grant's rule.
#[tokio::test]
async fn a_soft_delete_hands_its_row_to_no_one() {
    let conn = db().await;
    for decided in [true, false] {
        let mine = address("mine");
        let id = Uuid::now_v7();
        let member = |email: &str| member::ActiveModel {
            id: Set(id),
            email: Set(email.to_owned()),
            deleted_at: Set(None),
        };
        let row = member(&mine).insert(&conn).await.expect("seed a member");
        let deleting = |model: member::ActiveModel, live: bool| {
            let ability = granting(|b| {
                let mine = b
                    .can(Action::Delete, member::Entity)
                    .when(|p| {
                        if decided {
                            p.eq(member::Column::Email, mine.as_str())
                        } else {
                            p.not(p.ne(member::Column::Email, mine.as_str()))
                        }
                    })
                    .fields([member::Column::Id]);
                if live {
                    mine.when(|p| p.is_null(member::Column::DeletedAt));
                }
            });
            let delete = Repo::<member::Entity>::soft_delete(model, member::Column::DeletedAt);
            under(&conn, ability, delete)
        };

        let logs = nest_rs_testing::LogCapture::install();
        assert_refused(&deleting(member("theirs"), true).await, &["email"]);
        let hint = refusal(&logs).field("hint").expect("it says what to do");
        assert!(hint.contains("`delete` rules"), "{hint}");
        let alone = deleting(row.into_active_model(), true).await;
        alone.expect("the stamp alone is held to nothing");
        let again = deleting(member(&mine), false).await;
        again.expect("the grant admits the row it leaves");
    }
}
