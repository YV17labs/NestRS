use nest_rs::core::module;
use nest_rs::events::EventsModule;

use super::guard::PostAuthorGuard;
use super::publication_store::PublicationStore;
use super::service::PostsService;

#[module(
    imports = [EventsModule],
    providers = [PostsService, PublicationStore, PostAuthorGuard],
)]
pub struct PostsModule;
