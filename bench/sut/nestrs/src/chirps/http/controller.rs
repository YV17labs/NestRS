use std::sync::Arc;

use nest_rs::authz::Read;
use nest_rs::http::{Json, Result, controller, routes};
use nest_rs::seaorm::Authorized;

use crate::authz::AuthzGuard;
use crate::chirps::{ChirpDto, ChirpsService, Entity as ChirpEntity};

#[controller(path = "/chirps")]
#[use_guards(AuthzGuard)]
pub struct ChirpsController {
    #[inject]
    svc: Arc<ChirpsService>,
}

#[routes]
impl ChirpsController {
    #[get("/")]
    #[public(Read, ChirpEntity)]
    async fn list(&self) -> Result<Json<Vec<ChirpDto>>> {
        Ok(Json(self.svc.feed().await?))
    }

    #[get("/{id}")]
    #[public(Read, bind = ChirpsService)]
    async fn show(&self, chirp: Authorized<Read, ChirpEntity>) -> Result<Json<ChirpDto>> {
        Ok(Json(self.svc.with_author(&chirp).await?))
    }
}
