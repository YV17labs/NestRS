//! [`RowRule`] — one rule on the rows of an entity the framework's own ORM reads, and
//! [`RowRuleSet`], what those of an ability answer of a row.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};

use nest_rs_database::__private::{EntityInfo, ErasedCondition};

use crate::ability::Ability;
use crate::action::Action;

/// One grant or denial on the rows of the entity its set keeps it under.
#[derive(Clone)]
pub(crate) struct RowRule {
    pub(crate) inverted: bool,
    /// What a row meets.
    pub(crate) when: ErasedCondition,
}

impl RowRule {
    /// Whether some row does not meet it.
    pub(crate) fn narrowed(&self) -> bool {
        !self.when.is_always()
    }

    /// The grant a row meets by meeting both.
    fn and(&self, other: &Self) -> Self {
        Self {
            inverted: false,
            when: ErasedCondition::all(vec![self.when.clone(), other.when.clone()]),
        }
    }
}

/// The rules of one ability on the rows of the entities the framework's own ORM reads.
#[derive(Default)]
pub(crate) struct RowRuleSet {
    rules: HashMap<(Action, TypeId), Vec<RowRule>>,
}

impl RowRuleSet {
    pub(crate) fn add(&mut self, action: Action, entity: TypeId, rule: RowRule) {
        self.rules.entry((action, entity)).or_default().push(rule);
    }

    /// Whether some rule names `action` itself on `entity`.
    pub(crate) fn names(&self, action: Action, entity: TypeId) -> bool {
        self.rules.contains_key(&(action, entity))
    }

    /// The rules a concrete `action` reads on `entity`: its own, then the wildcard's.
    pub(crate) fn of(&self, action: Action, entity: TypeId) -> impl Iterator<Item = &RowRule> {
        let keys = [(action, entity), (Action::Manage, entity)];
        keys.into_iter()
            .filter_map(|key| self.rules.get(&key))
            .flatten()
    }

    /// What a row meets for a concrete `action` to reach it: one of its grants and none of its
    /// denials. `None` where no grant opens it.
    fn reached(&self, action: Action, entity: TypeId) -> Option<ErasedCondition> {
        let (denials, grants): (Vec<_>, Vec<_>) =
            self.of(action, entity).partition(|rule| rule.inverted);
        if grants.is_empty() {
            return None;
        }
        let any = |rules: Vec<&RowRule>| {
            ErasedCondition::any(rules.into_iter().map(|rule| rule.when.clone()).collect())
        };
        Some(ErasedCondition::all(vec![
            any(grants),
            any(denials).negated(),
        ]))
    }

    /// The rules both sets allow: a row where a grant of each admits it, and either's denial.
    pub(crate) fn intersection(&self, other: &Self) -> Self {
        let mut both = Self::default();
        let keys: HashSet<_> = self.rules.keys().chain(other.rules.keys()).collect();
        for &(action, entity) in keys {
            let of = |set: &Self, under, inverted| -> Vec<RowRule> {
                let rules = set.rules.get(&(under, entity)).into_iter().flatten();
                rules
                    .filter(|rule| rule.inverted == inverted)
                    .cloned()
                    .collect()
            };
            for denial in [of(self, action, true), of(other, action, true)].concat() {
                both.add(action, entity, denial);
            }
            // A read meets its action's rules and the wildcard's, so each pair of grants it
            // would meet lands under one key.
            let pairs: &[_] = match action {
                Action::Manage => &[(action, action)],
                _ => &[
                    (action, action),
                    (action, Action::Manage),
                    (Action::Manage, action),
                ],
            };
            for &(mine, theirs) in pairs {
                for grant in of(self, mine, false) {
                    for their in of(other, theirs, false) {
                        both.add(action, entity, grant.and(&their));
                    }
                }
            }
        }
        both
    }
}

/// What a row of `entity` meets for the caller of `ability` to reach it by `action`, each of the
/// four for [`Action::Manage`]: `None` where no grant opens it, and no row is then reached.
pub fn row_condition(
    ability: &Ability,
    action: Action,
    entity: &'static EntityInfo,
) -> Option<ErasedCondition> {
    let actions = ability.actions_at_site(action, entity.id).iter();
    let each = actions.map(|&action| ability.rows.reached(action, entity.id));
    each.collect::<Option<_>>().map(ErasedCondition::all)
}
