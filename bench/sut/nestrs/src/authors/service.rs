use std::collections::{HashMap, HashSet};

use nest_rs::authz::Action;
use nest_rs::core::injectable;
use nest_rs::seaorm::{CrudService, Repo, ServiceError};
use sea_orm::ColumnTrait;
use sea_orm::prelude::Uuid;

use super::entity::{Author, Column, Entity as Authors};

#[injectable]
pub struct AuthorsService;

impl CrudService for AuthorsService {
    type Entity = Authors;
}

impl AuthorsService {
    pub async fn by_id(&self, id: Uuid) -> Result<Option<Author>, ServiceError> {
        Ok(Repo::<Authors>::find_by_id(id)
            .await?
            .as_ref()
            .map(Author::from))
    }

    pub async fn by_ids(&self, ids: HashSet<Uuid>) -> Result<HashMap<Uuid, Author>, ServiceError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = Repo::<Authors>::scoped(Action::Read)
            .filter(Column::Id.is_in(ids))
            .all()
            .await?;
        Ok(rows.iter().map(|row| (row.id, Author::from(row))).collect())
    }
}
