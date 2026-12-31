//! [`RowRule`] — one rule on the rows of an entity the framework's own ORM reads, [`RowRuleSet`],
//! those of one factory, and what an ability holding several sets answers of a row.

use std::any::TypeId;
use std::collections::HashMap;
use std::sync::Arc;

use nest_rs_database::__private::{
    ColumnName, EntityInfo, ErasedCondition, Reaches, RowFilter, Value,
};

use crate::ability::{Ability, RuleSet, all_setting};
use crate::action::Action;

/// One grant or denial on the rows of the entity its set keeps it under.
#[derive(Clone, PartialEq)]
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

    /// What it asks of the row an update leaves, `from` being asked of the one it found.
    fn written(&self) -> ErasedCondition {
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
}

/// The rules one factory wrote on the rows of the entities the framework's own ORM reads.
#[derive(Default, PartialEq)]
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
/// four for [`Action::Manage`]: what every rule set of theirs asks of it. `None` where one of them
/// has no grant opening it, and no row is then reached.
pub fn row_condition(
    ability: &Ability,
    action: Action,
    entity: &'static EntityInfo,
) -> Option<ErasedCondition> {
    let each = ability.sets().map(|set| standing(set, action, entity));
    each.collect::<Option<_>>().map(ErasedCondition::all)
}

/// What tells the caller of `ability` from any other, in what a unit knows of the rows it read.
pub fn reader(ability: &Ability) -> u64 {
    ability.id()
}

/// The grants of `action` on `entity`, whichever rule set of `ability` they are of.
fn grants<'a>(
    ability: &'a Ability,
    action: Action,
    entity: &EntityInfo,
) -> impl Iterator<Item = &'a RowRule> + use<'a> {
    let id = entity.id;
    let rules = ability.sets().flat_map(move |set| set.rows.of(action, id));
    rules.filter(|rule| !rule.inverted)
}

/// Of `columns` of `entity`, those a grant of the caller of `ability` to read it leaves out,
/// whichever rule set it is of: they read a row where it gives them, and no condition says which
/// rows those are. None of its key's, by which a row is named, nor any where no row is read.
pub fn withheld_columns(
    ability: &Ability,
    entity: &'static EntityInfo,
    columns: &[ColumnName],
) -> Vec<ColumnName> {
    let mut columns = columns.to_vec();
    columns.retain(|column| !entity.is_of_key(*column));
    if columns.is_empty() || !ability.grants(Action::Read, entity.id) {
        return Vec::new();
    }
    let grants: Vec<&RowRule> = grants(ability, Action::Read, entity).collect();
    columns.retain(|column| !grants.iter().all(|grant| grant.permits(column)));
    columns
}

/// What a row of `entity` meets for each rule set of `ability` to let its caller read it, in their
/// order: nothing meets that of one with no grant opening it.
pub fn read_by_each(ability: &Ability, entity: &'static EntityInfo) -> Vec<ErasedCondition> {
    let read = |set: &Arc<RuleSet>| standing(set, Action::Read, entity);
    let each = ability.sets().map(read);
    each.map(|read| read.unwrap_or_else(ErasedCondition::never))
        .collect()
}

/// What `set` asks of a row of `entity` as it stands, for `action` to reach it.
fn standing(set: &RuleSet, action: Action, entity: &'static EntityInfo) -> Option<ErasedCondition> {
    let actions = set.actions_at_site(action, entity.id).iter();
    let each = actions.map(|&action| {
        let standing = set.rows.held(action, entity.id, &[], RowRule::standing);
        standing.ok().flatten()
    });
    each.collect::<Option<_>>().map(ErasedCondition::all)
}

/// The rows of `entity` the caller of `ability` may write `columns` of by `action`, and what one
/// so written meets, a relation of what is asked of them reaching what `reaches` says: `None`
/// where one of their rule sets has no grant opening the entity, and refused naming the columns
/// that one of them has no grant permitting.
///
/// A row's columns are the union of the grants it meets in one set, on a write as on a reply: it
/// takes one where, in each set, it meets a grant permitting it.
pub fn written_rows(
    ability: &Ability,
    action: Action,
    entity: &'static EntityInfo,
    columns: &[ColumnName],
    reaches: Reaches,
) -> Result<Option<RowFilter>, Vec<ColumnName>> {
    if !ability.grants(action, entity.id) {
        return Ok(None);
    }
    let readings = ability.sets().map(|set| {
        let held = |said| set.rows.held(action, entity.id, columns, said);
        Ok(held(RowRule::standing)?.zip(held(RowRule::written)?))
    });
    let each: Option<Vec<_>> = all_setting(columns, readings)?.into_iter().collect();
    let Some(each) = each else { return Ok(None) };
    let (found, left) = each.into_iter().unzip();
    Ok(Some(
        RowFilter::scoped(ErasedCondition::all(found), reaches).leaving(left),
    ))
}

/// The columns of a fresh row of `entity` that every `Create` grant constraining them, whichever
/// rule set of `ability` it is of, holds to one same value, which is what the row holds to meet
/// one. Two values, or anything else a grant asks of a column, leave it out: nothing says which
/// row its caller meant. Where a set has no grant at all there is none.
pub fn pinned_columns(ability: &Ability, entity: &'static EntityInfo) -> Vec<(ColumnName, Value)> {
    if !ability.grants(Action::Create, entity.id) {
        return Vec::new();
    }
    let mut agreed: Vec<(ColumnName, Value)> = Vec::new();
    let (mut pinned, mut contested) = (Vec::new(), Vec::new());
    for grant in grants(ability, Action::Create, entity) {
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
