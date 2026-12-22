use sea_orm_migration::prelude::*;

use super::{m20261222_000000_create_authors, m20261222_000001_create_chirps};

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261222_000000_create_authors::Migration),
            Box::new(m20261222_000001_create_chirps::Migration),
        ]
    }
}
