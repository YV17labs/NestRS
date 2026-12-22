use nest_rs::core::module;

use super::service::ChirpsService;
use crate::authors::AuthorsModule;

#[module(imports = [AuthorsModule], providers = [ChirpsService])]
pub struct ChirpsModule;
