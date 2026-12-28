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

struct ByPolicy {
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
        held: &Ability,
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
        let mut ability = self.with_part(held, Arc::new(rules()?));
        ability.policies.push(policy);
        let ability = Arc::new(ability);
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
    pub(crate) fn narrowed_to(self: Arc<Self>, held: &Ability, given: Arc<Ability>) -> Arc<Self> {
        if self.parts.iter().any(|part| part.rules_as(&given)) {
            return self;
        }
        let mut narrowings = self.narrowings();
        let narrowings = &mut narrowings.by_given;
        if let Some(kept) = narrowings.iter().find(|kept| kept.given.rules_as(&given)) {
            return Arc::clone(&kept.ability);
        }
        let ability = Arc::new(self.with_part(held, Arc::clone(&given)));
        if narrowings.len() == GIVEN_KEPT {
            narrowings.pop_front();
        }
        narrowings.push_back(ByGiven {
            given,
            ability: Arc::clone(&ability),
        });
        ability
    }

    /// What `held`, its own ability, and `part` both allow, under the policies it holds.
    fn with_part(&self, held: &Ability, part: Arc<Ability>) -> Self {
        let both = Arc::new(held.intersection(&part));
        Self {
            parts: self.parts.iter().cloned().chain([part]).collect(),
            ..Self::under(both, self.policies.clone())
        }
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

    struct Policy;

    fn caller(actor: &Arc<u8>) -> Caller {
        Caller {
            actor: Some(Arc::clone(actor) as _),
            scopes: None,
        }
    }

    #[test]
    fn a_policy_s_narrowing_is_kept_for_its_caller_and_built_again_for_another() {
        let held = AmbientAbility::under(Arc::default(), vec![TypeId::of::<()>()]);
        let (ada, bob) = (Arc::new(1), Arc::new(1));
        let narrowed = |actor| {
            held.narrowed_by(
                &Ability::default(),
                TypeId::of::<Policy>(),
                caller(actor),
                || Ok(Ability::default()),
            )
            .expect("no rule to refuse")
        };

        let first = narrowed(&ada);
        assert!(Arc::ptr_eq(&first, &narrowed(&ada)));
        assert!(!Arc::ptr_eq(&first, &narrowed(&bob)));
    }

    /// An ability allowing nothing, whoever builds it, but naming the scope it lacks.
    fn lacking(scope: &'static str) -> Arc<Ability> {
        let mut ability = Ability::default();
        ability.withhold(Action::Read, TypeId::of::<()>(), vec![Scope::new(scope)]);
        Arc::new(ability)
    }

    #[test]
    fn an_ability_given_again_narrows_to_the_one_kept_and_one_already_held_to_itself() {
        let held = Arc::new(AmbientAbility::new(lacking("held")));
        let given = |held: &Arc<AmbientAbility>, scope| {
            Arc::clone(held).narrowed_to(&Ability::default(), lacking(scope))
        };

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
        let given = |scope: &'static str| {
            Arc::clone(&held).narrowed_to(&Ability::default(), lacking(scope))
        };

        let first = given("first");
        for item in 0..GIVEN_KEPT {
            given(Box::leak(format!("item:{item}").into_boxed_str()));
        }

        assert_eq!(held.narrowings().by_given.len(), GIVEN_KEPT);
        assert!(!Arc::ptr_eq(&first, &given("first")));
    }
}
