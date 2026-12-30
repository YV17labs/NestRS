//! A write that waited for its row: a rule through a relation is asked of the row as the
//! transaction it waited for left it, never of the one it stood under before.

use std::sync::Arc;
use std::time::Duration;

use nest_rs_authz::__private::install_ability;
use nest_rs_authz::{Ability, AbilityBuilder, Action, Predicate, PredicateBuilder};
use nest_rs_database::__private::with_request_executor;
use nest_rs_seaorm::__private::SeaOrmExecutor;
use nest_rs_seaorm::{Repo, RepoError};
use nest_rs_testing::{EphemeralDatabase, wait_for};
use sea_orm::sea_query::{Condition, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, IntoActiveModel, Set,
    TransactionTrait,
};

use crate::harness::{ProbeMigrator, ProbeTables, waiting_on_a_lock};

mod folder {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "folders")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i32,
        pub org_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// Its folder's, whose pages it all seals.
mod seal {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "seals")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i32,
        pub folder_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {
        #[sea_orm(
            belongs_to = "super::page::Entity",
            from = "Column::FolderId",
            to = "super::page::Column::FolderId"
        )]
        Page,
    }

    impl Related<super::page::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::Page.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

mod page {
    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Page", soft_delete)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "pages")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: i32,
        pub folder_id: i32,
        pub title: String,
        pub deleted_at: Option<DateTimeWithTimeZone>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {
        #[sea_orm(
            belongs_to = "super::folder::Entity",
            from = "Column::FolderId",
            to = "super::folder::Column::Id"
        )]
        Folder,
        #[sea_orm(has_many = "super::seal::Entity")]
        Seals,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

struct Archive;

/// Two folders of org 1, then one of org 2, which is sealed.
impl ProbeTables for Archive {
    fn ddl() -> String {
        "CREATE TABLE folders (id INT PRIMARY KEY, org_id INT NOT NULL);
         CREATE TABLE seals (id INT PRIMARY KEY, folder_id INT NOT NULL);
         CREATE TABLE pages (
             id INT PRIMARY KEY,
             folder_id INT NOT NULL,
             title TEXT NOT NULL,
             deleted_at TIMESTAMPTZ
         );
         INSERT INTO folders VALUES (1, 1), (2, 1), (3, 2);
         INSERT INTO seals VALUES (1, 3);"
            .to_owned()
    }
}

const PAGE: i32 = 7;

#[derive(Clone, Copy, Debug)]
enum Write {
    Update,
    /// Of the page, where its caller asks this too.
    UpdateMany(fn() -> Condition),
    SoftDelete,
    Delete,
}

const WRITES: [Write; 4] = [
    Write::Update,
    Write::UpdateMany(Condition::all),
    Write::SoftDelete,
    Write::Delete,
];

impl Write {
    /// Whether it found its row.
    async fn run(self, row: page::Model) -> Result<bool, RepoError> {
        match self {
            Self::Update => {
                let mut row = row.into_active_model();
                row.title = Set("written".to_owned());
                Repo::<page::Entity>::update(row).await.map(drop)?;
            }
            Self::UpdateMany(asked) => {
                let patch = page::ActiveModel {
                    title: Set("written".to_owned()),
                    ..Default::default()
                };
                let these = asked().add(page::Column::Id.eq(row.id));
                return Ok(Repo::<page::Entity>::update_many(patch, these).await? == 1);
            }
            Self::SoftDelete => Repo::<page::Entity>::soft_delete(row).await?,
            Self::Delete => {
                let deleted = Repo::<page::Entity>::delete(row).await?;
                return Ok(deleted.rows_affected == 1);
            }
        }
        Ok(true)
    }
}

/// The page as it stands: the folder it is in, its title, and whether it is stamped deleted.
type Stands = Option<(i32, String, bool)>;

/// Whether `write` finds the page for a caller of `ability`, where it stood in folder 1 and
/// another transaction it waits for moves it to `folder`, and the page that stands then.
async fn moved_meanwhile(write: Write, folder: i32, ability: Ability) -> (bool, Stands) {
    let own = EphemeralDatabase::create::<ProbeMigrator<Archive>>().await;
    let own = own.expect("a database of the test's own");
    let conn = DatabaseConnection::clone(&own.connection());
    let row = page::Model {
        id: PAGE,
        folder_id: 1,
        title: "read".to_owned(),
        deleted_at: None,
    };
    let seeded = page::Entity::insert(row.clone().into_active_model());
    seeded.exec(&conn).await.expect("seed the page");

    let other = conn.begin().await.expect("the other's transaction");
    let moved = format!("UPDATE pages SET folder_id = {folder} WHERE id = {PAGE}");
    other.execute_unprepared(&moved).await.expect("the move");
    let written = with_request_executor(
        SeaOrmExecutor::Pool(conn.clone()).into(),
        install_ability(Arc::new(ability), write.run(row)),
    );
    let committed = async {
        wait_for(Duration::from_secs(10), async || {
            waiting_on_a_lock(&conn).await == 1
        })
        .await;
        other.commit().await.expect("the move commits");
    };
    let (written, ()) = tokio::join!(written, committed);
    let found = match written {
        Ok(found) => found,
        // The statement stored a row the rules refuse, and the update undid it.
        Err(RepoError::Forbidden { .. }) => true,
        Err(RepoError::NotFound) => false,
        Err(failed) => panic!("{write:?}: {failed}"),
    };
    let stands = page::Entity::find_by_id(PAGE).one(&conn).await;
    let stands = stands.expect("the page is read");
    (
        found,
        stands.map(|page| (page.folder_id, page.title, page.deleted_at.is_some())),
    )
}

/// The pages in a folder of `org`.
fn of_org(org: i32) -> impl Fn(PredicateBuilder<page::Entity>) -> Predicate<page::Entity> {
    move |p| {
        p.related::<folder::Entity, _>(page::Relation::Folder, |f| f.eq(folder::Column::OrgId, org))
    }
}

/// The pages of a folder holding a seal.
fn sealed(p: PredicateBuilder<page::Entity>) -> Predicate<page::Entity> {
    p.related::<seal::Entity, _>(page::Relation::Seals, |s| s.is_not_null(seal::Column::Id))
}

/// Every action on a page, but for the pages `denied` names.
fn all_but(denied: impl Fn(PredicateBuilder<page::Entity>) -> Predicate<page::Entity>) -> Ability {
    let mut b = AbilityBuilder::new();
    b.can(Action::Manage, page::Entity);
    b.cannot(Action::Manage, page::Entity).when(denied);
    b.build().expect("valid test ability")
}

/// Every action on a page, but for an update starting on the pages `barred` names.
fn starting_on_none(
    barred: impl Fn(PredicateBuilder<page::Entity>) -> Predicate<page::Entity>,
) -> Ability {
    let mut b = AbilityBuilder::new();
    b.can(Action::Manage, page::Entity);
    b.cannot(Action::Update, page::Entity).from(barred);
    b.build().expect("valid test ability")
}

/// Asked of the folder it stood in, a denial lets the write go: Postgres asks again of a row that
/// changed beside the rows it was joined to, and a `NOT EXISTS` is a join to it, as a `NOT IN` is
/// from Postgres 19.
#[tokio::test]
async fn a_page_moved_where_a_denial_bars_it_is_not_written() {
    let mut answers = Vec::new();
    for write in WRITES {
        let mut rules = vec![
            ("has_many", all_but(sealed)),
            ("belongs_to", all_but(of_org(2))),
        ];
        if matches!(write, Write::Update | Write::UpdateMany(_)) {
            // Which the row written is asked nothing of.
            rules.push(("from a has_many", starting_on_none(sealed)));
            rules.push(("from a belongs_to", starting_on_none(of_org(2))));
        }
        for (rule, ability) in rules {
            answers.push((write, rule, moved_meanwhile(write, 3, ability).await));
        }
    }
    let untouched = (false, Some((3, "read".to_owned(), false)));
    let written: Vec<_> = answers
        .iter()
        .filter(|(.., answer)| *answer != untouched)
        .collect();
    assert!(written.is_empty(), "{written:#?}");
}

/// The folder it stood in is not the one it is in, which its caller may write to as well.
#[tokio::test]
async fn a_page_moved_between_two_folders_of_its_callers_is_written() {
    let mut answers = Vec::new();
    for write in WRITES {
        let mut b = AbilityBuilder::new();
        b.can(Action::Manage, page::Entity).when(of_org(1));
        let ability = b.build().expect("valid test ability");
        answers.push(moved_meanwhile(write, 2, ability).await);
    }
    let written = [
        (true, Some((2, "written".to_owned(), false))),
        (true, Some((2, "written".to_owned(), false))),
        (true, Some((2, "read".to_owned(), true))),
        (true, None),
    ];
    assert_eq!(answers, written, "{WRITES:?}");
}

/// The folders of `org`, in a subquery of the app's own.
fn folders_of(org: i32) -> SelectStatement {
    Query::select()
        .column(folder::Column::Id)
        .from(folder::Entity)
        .and_where(folder::Column::OrgId.eq(org))
        .take()
}

/// What the caller of a bulk update asks of another table is no rule, and as much a condition of
/// the row as it is.
#[tokio::test]
async fn what_a_bulk_update_asks_in_a_subquery_is_asked_of_the_row_as_it_is() {
    let not_sealed = || {
        let seals = Query::select()
            .expr(Expr::val(1))
            .from(seal::Entity)
            .and_where(
                Expr::col((seal::Entity, seal::Column::FolderId))
                    .equals((page::Entity, page::Column::FolderId)),
            )
            .take();
        Condition::all().add(Expr::exists(seals).not())
    };
    let outside = || Condition::all().add(page::Column::FolderId.not_in_subquery(folders_of(2)));
    let within = || Condition::all().add(page::Column::FolderId.in_subquery(folders_of(1)));
    let mut answers = Vec::new();
    for (write, folder) in [
        (Write::UpdateMany(not_sealed), 3),
        (Write::UpdateMany(outside), 3),
        (Write::UpdateMany(within), 2),
    ] {
        let mut b = AbilityBuilder::new();
        b.can(Action::Manage, page::Entity);
        let ability = b.build().expect("valid test ability");
        let (found, _) = moved_meanwhile(write, folder, ability).await;
        answers.push(found);
    }
    assert_eq!(answers, [false, false, true]);
}
