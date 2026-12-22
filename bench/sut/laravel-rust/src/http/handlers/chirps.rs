use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::Chirp;
use crate::services::ChirpsService;

pub async fn index(chirps: Inject<ChirpsService>) -> laravel::Result<Json<Vec<Chirp>>> {
    Ok(Json(chirps.latest().await?))
}

pub async fn show(chirps: Inject<ChirpsService>, Params(id): Params<Uuid>) -> laravel::Result<Json<Chirp>> {
    Ok(Json(chirps.find(id).await?))
}
