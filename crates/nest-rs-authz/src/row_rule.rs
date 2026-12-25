//! [`RowRule`] — one rule on the rows of an entity the framework's own ORM reads, and
//! [`RowRuleSet`], what those of an ability answer of a row.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};

use nest_rs_database::__private::{
    ColumnName, EntityInfo, ErasedCondition, Reaches, RowFilter, Value,
};

use crate::ability::Ability;
use crate::action::Action;

/// One grant or denial on the rows of the entity its set keeps it under.
#[derive(Clone)]
pub(crate) struct RowRule {
    pub(crate) inverted: bool,
    /// What a row meets, the one an update leaves as the one it found.
    pub(crate) when: ErasedCondition,
    /// What the row an update starts from also meets, asked of no row it leaves.
    pub(crate) from: ErasedCondition,
    /// The columns a grant permits, every one where it names none.
    pub(crate) columns: Option<Vec<ColumnName>>,
}

impl RowRule {
    pub(crate) fn new(inverted: bool, when: ErasedCondition) -> Self {
        Self {
            inverted,
            when,
            from: ErasedCondition::always(),
            columns: None,
        }
    }

    /// Whether some row does not meet it.
    pub(crate) fn narrowed(&self) -> bool {
        !(self.when.is_always() && self.from.is_always())
    }

    /// What it asks of a row as it stands.
    fn standing(&self) -> ErasedCondition {
        ErasedCondition::all(vec![self.when.clone(), self.from.clone()])
    }

    /// What it asks of the row an update leaves, `from` being asked of the one it found: a
    /// denial saying `from` was decided there, and bars no row left.
    fn written(&self) -> ErasedCondition {
        if self.from.is_always() {
            return self.when.clone();
        }
        if self.inverted {
            return ErasedCondition::never();
        }
        ErasedCondition::all(vec![self.when.clone(), self.from.clone().of_old()])
    }

    fn permits(&self, column: &ColumnName) -> bool {
        let named = |columns: &Vec<ColumnName>| columns.contains(column);
        self.columns.as_ref().is_none_or(named)
    }

    /// Permit `columns` alone, of those it permits already.
    pub(crate) fn keep(&mut self, mut columns: Vec<ColumnName>) {
        columns.retain(|column| self.permits(column));
        self.columns = Some(columns);
    }

    /// The grant a row meets by meeting both, of the columns both permit.
    fn and(&self, other: &Self) -> Self {
        let mut both = Self {
            when: ErasedCondition::all(vec![self.when.clone(), other.when.clone()]),
            from: ErasedCondition::all(vec![self.from.clone(), other.from.clone()]),
            ..self.clone()
        };
        if let Some(columns) = &other.columns {
            both.keep(columns.clone());
        }
        both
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

    /// What a row meets for a concrete `action` to reach it, setting `columns` where it writes:
    /// for each of them one of the grants permitting it, and none of the denials, each asked as
    /// `said` says it. `None` where no grant opens the entity, and refused naming the columns
    /// none permits.
    fn held(
        &self,
        action: Action,
        entity: TypeId,
        columns: &[ColumnName],
        said: fn(&RowRule) -> ErasedCondition,
    ) -> Result<Option<ErasedCondition>, Vec<ColumnName>> {
        let (denials, grants): (Vec<_>, Vec<_>) =
            self.of(action, entity).partition(|rule| rule.inverted);
        if grants.is_empty() {
            return Ok(None);
        }
        // Each distinct set of grants once: most columns share one, that of every grant.
        let mut sets: Vec<Vec<&RowRule>> = Vec::new();
        let mut refused = Vec::new();
        for column in columns {
            let permitting = grants.iter().filter(|grant| grant.permits(column));
            let permitting: Vec<&RowRule> = permitting.copied().collect();
            if permitting.is_empty() {
                refused.push(*column);
            } else if !sets.iter().any(|set| same(set, &permitting)) {
                sets.push(permitting);
            }
        }
        if !refused.is_empty() {
            return Err(refused);
        }
        if sets.is_empty() {
            sets.push(grants);
        }
        let any =
            |rules: Vec<&RowRule>| ErasedCondition::any(rules.into_iter().map(said).collect());
        let mut held: Vec<ErasedCondition> = sets.into_iter().map(any).collect();
        held.push(any(denials).negated());
        Ok(Some(ErasedCondition::all(held)))
    }

    /// The columns every grant of a fresh row constraining them holds to one same value, which
    /// is what it holds to meet one. Two values, or anything else a grant asks of a column, leave
    /// it out: nothing says which row its caller meant.
    fn pinned(&self, entity: TypeId) -> Vec<(ColumnName, Value)> {
        let mut agreed: Vec<(ColumnName, Value)> = Vec::new();
        let (mut pinned, mut contested) = (Vec::new(), Vec::new());
        for grant in self
            .of(Action::Create, entity)
            .filter(|rule| !rule.inverted)
        {
            grant.when.pins(&mut pinned, &mut contested);
            for (column, value) in pinned.drain(..) {
                match agreed.iter().find(|(held, _)| *held == column) {
                    Some((_, held)) if *held == value => {}
                    Some(_) => contested.push(column),
                    None => agreed.push((column, value)),
                }
            }
        }
        agreed.retain(|(column, _)| !contested.contains(column));
        agreed
    }

    /// The rules both sets allow: a row where a grant of each admits it, a column where both
    /// permit it, and either's denial.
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

/// Whether two sets hold the same rules, each in the order it was written.
fn same(one: &[&RowRule], other: &[&RowRule]) -> bool {
    let pairs = one.iter().zip(other);
    one.len() == other.len()
        && pairs
            .into_iter()
            .all(|(one, other)| std::ptr::eq(*one, *other))
}

/// What a row of `entity` meets for the caller of `ability` to reach it by `action`, each of the
/// four for [`Action::Manage`]: `None` where no grant opens it, and no row is then reached.
pub fn row_condition(
    ability: &Ability,
    action: Action,
    entity: &'static EntityInfo,
) -> Option<ErasedCondition> {
    let actions = ability.actions_at_site(action, entity.id).iter();
    let standing = |&action: &Action| ability.rows.held(action, entity.id, &[], RowRule::standing);
    let each = actions.map(|action| standing(action).ok().flatten());
    each.collect::<Option<_>>().map(ErasedCondition::all)
}

/// The rows of `entity` the caller of `ability` may write `columns` of by `action`, and what one
/// so written meets, a relation of what is asked of them reaching what `reaches` says: `None`
/// where no grant opens the entity, and refused naming the columns no grant permits.
///
/// A row's columns are the union of the grants it meets, on a write as on a reply: it takes one
/// where, for each column, it meets a grant permitting it.
pub fn written_rows(
    ability: &Ability,
    action: Action,
    entity: &'static EntityInfo,
    columns: &[ColumnName],
    reaches: Reaches,
) -> Result<Option<RowFilter>, Vec<ColumnName>> {
    let held = |said| ability.rows.held(action, entity.id, columns, said);
    let both = held(RowRule::standing)?.zip(held(RowRule::written)?);
    Ok(both.map(|(found, left)| RowFilter::scoped(found, reaches).leaving(left)))
}

/// What the `Create` grants of `ability` hold a fresh row of `entity` to, column by column.
pub fn pinned_columns(ability: &Ability, entity: &'static EntityInfo) -> Vec<(ColumnName, Value)> {
    ability.rows.pinned(entity.id)
}
