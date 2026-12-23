use nest_rs::core::module;
use nest_rs::events::EventsModule;

use super::guard::PostAuthorGuard;
use super::publication_store::PublicationStore;
use super::service::PostsService;
use crate::users::UsersModule;

#[module(
    imports = [EventsModule, UsersModule],
    providers = [PostsService, PublicationStore, PostAuthorGuard],
)]
pub struct PostsModule;
