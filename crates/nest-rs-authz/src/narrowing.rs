//! What an ability is narrowed to under each further policy a unit's guards name, and under each
//! ability [`with_ability`](crate::with_ability) is given.

use std::any::{Any, TypeId};
use std::collections::VecDeque;
use std::sync::{Arc, MutexGuard, PoisonError};

use nest_rs_guards::GrantedScopes;

use crate::context::AmbientAbility;
use crate::{Ability, MalformedRuleError};

/// How many abilities given a unit keeps its narrowing to: past it the first kept goes, so a
/// long subscription giving each item its own holds no more.
const GIVEN_KEPT: usize = 64;

/// What one ability was narrowed to so far.
#[derive(Default)]
pub(crate) struct Narrowings {
    by_policy: Vec<ByPolicy>,
    by_given: VecDeque<ByGiven>,
}

struct ByGiven {
    given: Arc<Ability>,
    ability: Arc<AmbientAbility>,
}

/// What a policy defines its rules from: right for one caller alone.
#[derive(Clone)]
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

/// A policy whose rules an ability holds, for `caller`, or for whoever asks where none was named.
#[derive(Clone)]
pub(crate) struct HeldPolicy {
    pub(crate) policy: TypeId,
    pub(crate) caller: Option<Caller>,
}

impl HeldPolicy {
    /// Whether it is `policy`'s rules for `caller`.
    fn is(&self, policy: TypeId, caller: &Caller) -> bool {
        self.policy == policy && self.caller.as_ref().is_none_or(|held| held.is(caller))
    }
}

struct ByPolicy {
    policy: TypeId,
    caller: Caller,
    ability: Arc<AmbientAbility>,
}

impl AmbientAbility {
    /// Whether `policy`'s rules are among those it holds, whomever they were defined for, or
    /// none said whose they are.
    pub(crate) fn holds(&self, policy: TypeId) -> bool {
        self.policies.is_empty() || self.policies.iter().any(|held| held.policy == policy)
    }

    /// Whether it holds the rules `policy` defines for `caller`, or none said whose they are.
    /// A unit naming no principal runs under those its policy gave already.
    pub(crate) fn holds_for(&self, policy: TypeId, caller: &Caller) -> bool {
        if caller.actor.is_none() {
            return self.holds(policy);
        }
        self.policies.is_empty() || self.policies.iter().any(|held| held.is(policy, caller))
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
        let mut narrowings = self.narrowings();
        let narrowings = &mut narrowings.by_policy;
        let kept = narrowings.iter().position(|kept| kept.policy == policy);
        if let Some(kept) = kept.and_then(|at| narrowings.get(at))
            && kept.caller.is(&caller)
        {
            return Ok(Arc::clone(&kept.ability));
        }
        let mut policies = self.policies.clone();
        policies.push(HeldPolicy {
            policy,
            caller: Some(caller.clone()),
        });
        let ability = Arc::new(Self::holding(
            held.narrowed_to(&Arc::new(rules()?)),
            policies,
        ));
        if let Some(stale) = kept {
            narrowings.swap_remove(stale);
        }
        narrowings.push(ByPolicy {
            policy,
            caller,
            ability: Arc::clone(&ability),
        });
        Ok(ability)
    }

    /// `held`, its own ability, narrowed to what `given` allows too: itself where it holds those
    /// rules already, and one ability however many units are given them, built anew or not.
    pub(crate) fn narrowed_to(
        self: Arc<Self>,
        held: &Arc<Ability>,
        given: Arc<Ability>,
    ) -> Arc<Self> {
        if held.keeps_to(&given) {
            return self;
        }
        let mut narrowings = self.narrowings();
        let narrowings = &mut narrowings.by_given;
        if let Some(kept) = narrowings.iter().find(|kept| kept.given.rules_as(&given)) {
            return Arc::clone(&kept.ability);
        }
        let ability = Arc::new(Self::holding(
            held.narrowed_to(&given),
            self.policies.clone(),
        ));
        if narrowings.len() == GIVEN_KEPT {
            narrowings.pop_front();
        }
        narrowings.push_back(ByGiven {
            given,
            ability: Arc::clone(&ability),
        });
        ability
    }

    fn narrowings(&self) -> MutexGuard<'_, Narrowings> {
        self.narrowings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_guards::Scope;

    use super::*;
    use crate::Action;
    use crate::ability::RuleSet;

    /// `held` given what lacks `scope`, as a unit it runs is.
    fn given(held: &Arc<AmbientAbility>, scope: &'static str) -> Arc<AmbientAbility> {
        let own = held.ability().expect("an ability is held");
        Arc::clone(held).narrowed_to(&own, lacking(scope))
    }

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

    /// An ability allowing nothing, whoever builds it, but naming the scope it lacks.
    fn lacking(scope: &'static str) -> Arc<Ability> {
        let mut rules = RuleSet::default();
        rules.withhold(Action::Read, TypeId::of::<()>(), vec![Scope::new(scope)]);
        Arc::new(Ability::of(rules))
    }

    #[test]
    fn an_ability_given_again_narrows_to_the_one_kept_and_one_already_held_to_itself() {
        let held = Arc::new(AmbientAbility::new(lacking("held")));

        let first = given(&held, "first");
        assert!(Arc::ptr_eq(&first, &given(&held, "first")));
        assert!(!Arc::ptr_eq(&first, &given(&held, "second")));
        for part in ["held", "first"] {
            assert!(Arc::ptr_eq(&first, &given(&first, part)), "{part}");
        }
    }

    #[test]
    fn a_unit_given_an_ability_an_item_keeps_the_last_ones_alone() {
        let held = Arc::new(AmbientAbility::new(lacking("held")));

        let first = given(&held, "first");
        for item in 0..GIVEN_KEPT {
            given(&held, Box::leak(format!("item:{item}").into_boxed_str()));
        }

        assert_eq!(held.narrowings().by_given.len(), GIVEN_KEPT);
        assert!(!Arc::ptr_eq(&first, &given(&held, "first")));
    }
}
