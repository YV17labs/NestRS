use nest_rs::seaorm::RepoError;
use sea_orm_migration::prelude::*;

use super::{
    m20260526_000000_create_org, m20260526_000001_create_user, m20260609_000000_create_post,
    m20260610_000000_add_post_org_author, m20260714_000000_create_user_identity,
    m20260718_000000_add_post_status, m20260718_000001_create_notification,
    m20260721_000000_create_post_publication, m20261015_000000_unique_among_live_rows,
    m20261030_000000_internal_keys_default_to_uuidv7, m20261229_000000_add_user_locale,
};

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20260526_000000_create_org::Migration),
            Box::new(m20260526_000001_create_user::Migration),
            Box::new(m20260609_000000_create_post::Migration),
            Box::new(m20260610_000000_add_post_org_author::Migration),
            Box::new(m20260714_000000_create_user_identity::Migration),
            Box::new(m20260718_000000_add_post_status::Migration),
            Box::new(m20260718_000001_create_notification::Migration),
            Box::new(m20260721_000000_create_post_publication::Migration),
            Box::new(nest_rs::seaorm::queue::OutboxMigration),
            Box::new(m20261015_000000_unique_among_live_rows::Migration),
            Box::new(m20261030_000000_internal_keys_default_to_uuidv7::Migration),
            Box::new(m20261229_000000_add_user_locale::Migration),
        ]
    }
}

pub async fn migrate(conn: &sea_orm::DatabaseConnection) -> Result<(), RepoError> {
    Migrator::up(conn, None).await.map_err(RepoError::from)
}
