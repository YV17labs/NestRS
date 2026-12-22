use nest_rs::core::module;

use super::controller::ChirpsController;
use crate::authz::AuthzModule;
use crate::chirps::ChirpsModule;

#[module(
    imports = [ChirpsModule, AuthzModule],
    providers = [ChirpsController],
)]
pub struct ChirpsHttpModule;
