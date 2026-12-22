use laravel::container::singleton;
use laravel::str::Uuid;

use crate::models::Chirp;

#[singleton]
pub struct ChirpsService;

impl ChirpsService {
    pub async fn latest(&self) -> laravel::Result<Vec<Chirp>> {
        Chirp::query()
            .with(Chirp::author)
            .order_by(Chirp::id.desc())
            .limit(50)
            .get()
            .await
    }

    pub async fn find(&self, id: Uuid) -> laravel::Result<Chirp> {
        Chirp::query().with(Chirp::author).find_or_fail(id).await
    }
}
