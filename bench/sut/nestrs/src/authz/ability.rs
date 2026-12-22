use nest_rs::authz::{AbilityBuilder, AbilityFactory, Action};
use nest_rs::core::injectable;

use super::no_account::NoAccount;
use crate::{authors, chirps};

#[injectable]
pub struct AuthzAbility;

impl AbilityFactory for AuthzAbility {
    type Actor = NoAccount;

    fn define(&self, actor: &NoAccount, _ab: &mut AbilityBuilder) {
        match *actor {}
    }

    fn define_visitor(&self, ab: &mut AbilityBuilder) {
        ab.can(Action::Read, authors::Entity);
        ab.can(Action::Read, chirps::Entity);
    }
}
