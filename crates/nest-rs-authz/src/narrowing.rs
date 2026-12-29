//! What an ability is narrowed to under each further policy a unit's guards name.

use std::any::{Any, TypeId};
use std::sync::{Arc, PoisonError};

use nest_rs_guards::GrantedScopes;

use crate::context::AmbientAbility;
use crate::{Ability, MalformedRuleError};

/// What a policy defines its rules from: right for one caller alone.
pub(crate) struct Caller {
    pub(crate) actor: Option<Arc<dyn Any + Send + Sync>>,
    pub(crate) scopes: Option<Arc<GrantedScopes>>,
}

impl Caller {
    fn is(&self, other: &Self) -> bool {
        let actor = match (&self.actor, &other.actor) {
            (Some(mine), Some(theirs)) => std::ptr::addr_eq(Arc::as_ptr(mine), Arc::as_ptr(theirs)),
            (None, None) => true,
            _ => false,
        };
        let scopes = match (&self.scopes, &other.scopes) {
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            (None, None) => true,
            _ => false,
        };
        actor && scopes
    }
}

/// What one ability was narrowed to under one further policy.
pub(crate) struct Narrowing {
    policy: TypeId,
    caller: Caller,
    ability: Arc<AmbientAbility>,
}

impl AmbientAbility {
    /// Whether `policy`'s rules are among those it holds, or none said whose they are.
    pub(crate) fn holds(&self, policy: TypeId) -> bool {
        self.policies.is_empty() || self.policies.contains(&policy)
    }

    /// `held`, its own ability, narrowed to what `policy` allows `caller` too: `rules`
    /// defines that once for one caller, and another's takes its place.
    pub(crate) fn narrowed_by(
        &self,
        held: &Arc<Ability>,
        policy: TypeId,
        caller: Caller,
        rules: impl FnOnce() -> Result<Ability, MalformedRuleError>,
    ) -> Result<Arc<Self>, MalformedRuleError> {
        let mut narrowings = self
            .narrowings
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let kept = narrowings.iter().position(|kept| kept.policy == policy);
        if let Some(kept) = kept.and_then(|at| narrowings.get(at))
            && kept.caller.is(&caller)
        {
            return Ok(Arc::clone(&kept.ability));
        }
        let mut policies = self.policies.clone();
        policies.push(policy);
        let ability = Arc::new(Self::under(held.narrowed_to(&Arc::new(rules()?)), policies));
        if let Some(stale) = kept {
            narrowings.swap_remove(stale);
        }
        narrowings.push(Narrowing {
            policy,
            caller,
            ability: Arc::clone(&ability),
        });
        Ok(ability)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Policy;

    fn caller(actor: &Arc<u8>) -> Caller {
        Caller {
            actor: Some(Arc::clone(actor) as _),
            scopes: None,
        }
    }

    #[test]
    fn a_policy_s_narrowing_is_kept_for_its_caller_and_built_again_for_another() {
        let own = Arc::default();
        let held = AmbientAbility::under(Arc::clone(&own), vec![TypeId::of::<()>()]);
        let (ada, bob) = (Arc::new(1), Arc::new(1));
        let narrowed = |actor| {
            held.narrowed_by(&own, TypeId::of::<Policy>(), caller(actor), || {
                Ok(Ability::default())
            })
            .expect("no rule to refuse")
        };

        let first = narrowed(&ada);
        assert!(Arc::ptr_eq(&first, &narrowed(&ada)));
        assert!(!Arc::ptr_eq(&first, &narrowed(&bob)));
    }
}
