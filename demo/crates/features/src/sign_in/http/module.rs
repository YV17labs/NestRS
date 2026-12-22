use nest_rs::core::module;
use nest_rs::social::SocialStrategy;
use nest_rs::throttler::ThrottlerModule;

use super::controller::SignInController;
use super::guard::SignInHttpGuard;
use crate::sign_in::{SignInModule, SignInService};

#[module(
    imports = [SignInModule, ThrottlerModule],
    providers = [SocialStrategy<SignInService>, SignInHttpGuard, SignInController],
)]
pub struct SignInHttpModule;
