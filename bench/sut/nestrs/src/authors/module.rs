use nest_rs::core::module;

use super::service::AuthorsService;

#[module(providers = [AuthorsService])]
pub struct AuthorsModule;
