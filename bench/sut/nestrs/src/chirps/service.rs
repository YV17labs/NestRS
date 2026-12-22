use std::sync::Arc;

use nest_rs::authz::Action;
use nest_rs::core::injectable;
use nest_rs::seaorm::{CrudService, Repo, ServiceError};

use super::dto::ChirpDto;
use super::entity::{Chirp, Column, Entity as Chirps, Model};
use crate::authors::AuthorsService;

const FEED: u64 = 50;

#[injectable]
pub struct ChirpsService {
    #[inject]
    authors: Arc<AuthorsService>,
}

impl CrudService for ChirpsService {
    type Entity = Chirps;
}

impl ChirpsService {
    pub async fn feed(&self) -> Result<Vec<ChirpDto>, ServiceError> {
        let rows = Repo::<Chirps>::scoped(Action::Read)
            .order_by_desc(Column::Id)
            .limit(FEED)
            .all()
            .await?;
        let authors = self
            .authors
            .by_ids(rows.iter().map(|row| row.author_id).collect())
            .await?;
        Ok(rows
            .iter()
            .map(|row| ChirpDto {
                chirp: Chirp::from(row),
                author: authors.get(&row.author_id).cloned(),
            })
            .collect())
    }

    pub async fn with_author(&self, row: &Model) -> Result<ChirpDto, ServiceError> {
        Ok(ChirpDto {
            chirp: Chirp::from(row),
            author: self.authors.by_id(row.author_id).await?,
        })
    }
}
