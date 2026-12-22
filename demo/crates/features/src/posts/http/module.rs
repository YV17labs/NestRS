use nest_rs::core::module;

use super::controller::PostsController;
use super::interceptor::PostAuditHttpInterceptor;
use crate::authz::AuthzModule;
use crate::posts::PostsModule;

#[module(
    imports = [PostsModule, AuthzModule],
    providers = [PostsController, PostAuditHttpInterceptor],
)]
pub struct PostsHttpModule;
