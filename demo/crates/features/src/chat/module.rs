use nest_rs::core::module;

use super::service::ChatService;

#[module(providers = [ChatService])]
pub struct ChatModule;
