//! [`RowRules`] — the rules an ability factory writes on the entities the framework's own ORM
//! reads.

use std::any::TypeId;
use std::marker::PhantomData;

use nest_rs_database::__private::{Condition, Entity, ErasedCondition, Subject, Tenanted};
use nest_rs_guards::Scope;

use crate::action::{Action, Actions};
use crate::builder::{AbilityBuilder, Can, Cannot};
use crate::row_rule::RowRule;

/// The rules one ability holds on the rows of entities, `O` being the rows each starts from:
/// every one, or a tenant's alone.
pub struct RowRules<'a, O = Everyone> {
    builder: &'a mut AbilityBuilder,
    opening: O,
}

/// Every row, whoever's.
pub struct Everyone;

/// The rows of one tenant.
pub struct OfTenant<T>(T);

/// The rows of `E` a rule starts from, whatever narrows it.
pub trait Opening<E> {
    /// What each of them meets.
    fn rows(&self) -> ErasedCondition;
}

impl<E: Entity> Opening<E> for Everyone {
    fn rows(&self) -> ErasedCondition {
        ErasedCondition::always()
    }
}

impl<T: Clone, E: Tenanted<Tenant = T>> Opening<E> for OfTenant<T> {
    fn rows(&self) -> ErasedCondition {
        E::of_tenant(self.0.clone()).into()
    }
}

impl<'a> RowRules<'a> {
    /// The rules of `builder` on every tenant's rows: a line writing one there is the visible
    /// opening of a policy that has tenants.
    pub fn of(builder: &'a mut AbilityBuilder) -> Self {
        Self {
            builder,
            opening: Everyone,
        }
    }

    /// Its rules on the rows of the tenant `id` alone, whatever narrows them further.
    pub fn tenant<T: Clone>(&mut self, id: T) -> RowRules<'_, OfTenant<T>> {
        RowRules {
            builder: self.builder,
            opening: OfTenant(id),
        }
    }
}

impl<O> RowRules<'_, O> {
    /// Grant `actions`, one or a tuple of them, on `subjects`: one entity, whose rule
    /// [`when`](RowRuleSpec::when) narrows, or a tuple of them, each granted whole.
    pub fn can<S: Subjects<O>>(&mut self, actions: impl Actions, subjects: S) -> S::Grant<'_> {
        subjects.granted(self, actions.list())
    }

    /// Deny `actions` on the rows of `subject` its [`when`](RowRuleSpec::when) keeps, whatever
    /// grant reaches them.
    pub fn cannot<E: Entity>(
        &mut self,
        actions: impl Actions,
        subject: Subject<E>,
    ) -> RowRuleSpec<'_, E, Cannot>
    where
        O: Opening<E>,
    {
        self.rule(actions.list(), subject, true)
    }

    fn rule<E, K>(
        &mut self,
        actions: Vec<Action>,
        _: Subject<E>,
        inverted: bool,
    ) -> RowRuleSpec<'_, E, K>
    where
        E: Entity,
        O: Opening<E>,
    {
        RowRuleSpec {
            rule: RowRule {
                inverted,
                when: self.opening.rows(),
            },
            builder: self.builder,
            actions,
            scopes: Vec::new(),
            of: PhantomData,
        }
    }
}

/// What a grant names: an entity, or a tuple of up to sixteen.
#[diagnostic::on_unimplemented(
    message = "a grant names no `{Self}`",
    note = "it names an entity, `Post`, whose rows it narrows, or several it grants whole, `(Post, Tag)`"
)]
pub trait Subjects<O> {
    /// What narrows it: nothing, where it names several.
    type Grant<'a>
    where
        O: 'a;

    /// Its grant of `actions`, in `rules`.
    fn granted<'a>(self, rules: &'a mut RowRules<'_, O>, actions: Vec<Action>) -> Self::Grant<'a>;
}

impl<E: Entity, O: Opening<E>> Subjects<O> for Subject<E> {
    type Grant<'a>
        = RowRuleSpec<'a, E>
    where
        O: 'a;

    fn granted<'a>(self, rules: &'a mut RowRules<'_, O>, actions: Vec<Action>) -> Self::Grant<'a> {
        rules.rule(actions, self, false)
    }
}

macro_rules! several {
    ($first:ident $($rest:ident)*) => {
        #[diagnostic::do_not_recommend]
        impl<O, $first: Subjects<O>, $($rest: Subjects<O>),*> Subjects<O> for ($first, $($rest,)*) {
            type Grant<'a>
                = ()
            where
                O: 'a;

            #[expect(non_snake_case, reason = "each part goes by its type's own letter")]
            fn granted(self, rules: &mut RowRules<'_, O>, actions: Vec<Action>) {
                let ($first, $($rest,)*) = self;
                $(drop($rest.granted(rules, actions.clone()));)*
                drop($first.granted(rules, actions));
            }
        }
        several!($($rest)*);
    };
    () => {};
}

several!(A B C D E F G H I J K L M N P Q);

/// One rule being written on the rows of `E`, a grant ([`Can`]) or a denial ([`Cannot`]): it
/// joins its ability where its statement ends.
pub struct RowRuleSpec<'a, E: Entity, K = Can> {
    builder: &'a mut AbilityBuilder,
    actions: Vec<Action>,
    rule: RowRule,
    scopes: Vec<Scope>,
    of: PhantomData<fn() -> (E, K)>,
}

impl<E: Entity, K> RowRuleSpec<'_, E, K> {
    /// For the rows meeting `condition` alone; said more than once, those meeting each.
    pub fn when(mut self, condition: Condition<E>) -> Self {
        let held = std::mem::replace(&mut self.rule.when, ErasedCondition::always());
        self.rule.when = ErasedCondition::all(vec![held, condition.into()]);
        self
    }
}

impl<E: Entity> RowRuleSpec<'_, E> {
    /// Where the caller's credential carries `scope` alone, as
    /// [`RuleSpec::requires_scope`](crate::RuleSpec::requires_scope) says.
    pub fn requires_scope(mut self, scope: Scope) -> Self {
        self.scopes.push(scope);
        self
    }
}

impl<E: Entity, K> Drop for RowRuleSpec<'_, E, K> {
    fn drop(&mut self) {
        let entity = TypeId::of::<E>();
        for &action in &self.actions {
            if let Some(missing) = self.builder.withheld(action, entity, &self.scopes) {
                tracing::debug!(
                    target: crate::TARGET,
                    action = action.as_str(),
                    entity = %E::info().table,
                    scopes = missing,
                    reason = "missing_scope",
                    "rule withheld",
                );
                continue;
            }
            self.builder.add_row_rule(action, entity, self.rule.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_database::__private::{Criteria, RowFilter, Statement, Value};
    use nest_rs_orm_macros::entity;
    use nest_rs_testing::LogCapture;

    use super::*;
    use crate::ability::Ability;
    use crate::action::{Create, Delete, Manage, Read, Update};
    use crate::row_rule::row_condition;

    #[expect(dead_code, reason = "its rules are read, never a row")]
    #[entity]
    struct Widget {
        id: i64,
        #[column(tenant)]
        org_id: i64,
        #[column(default)]
        sold: bool,
    }

    #[expect(dead_code, reason = "its rules are read, never a row")]
    #[entity]
    struct Gadget {
        id: i64,
        #[column(tenant)]
        org_id: i64,
    }

    fn ability(rules: impl FnOnce(&mut RowRules<'_>)) -> Ability {
        ability_of(AbilityBuilder::new(), rules)
    }

    fn ability_of(mut builder: AbilityBuilder, rules: impl FnOnce(&mut RowRules<'_>)) -> Ability {
        rules(&mut RowRules::of(&mut builder));
        builder.build().expect("rules as they are meant")
    }

    /// What a row of `E` meets for `action` to reach it, as SQL says it: none where no grant
    /// opens it.
    fn asked_of<E: Entity>(ability: &Ability, action: Action) -> Option<String> {
        let rows = row_condition(ability, action, E::info())?;
        let filter = RowFilter::scoped(rows, |_| ErasedCondition::always());
        let statement = Statement::rows(E::info(), filter, Criteria::default());
        let asked = statement.text().split_once(" AS t1").expect("a table").1;
        let mut asked = asked.replace("t1.", "").replace('"', "");
        for (place, value) in statement.values().iter().enumerate() {
            let value = match value {
                Value::BigInt(number) => number.to_string(),
                Value::Bool(held) => held.to_string(),
                other => panic!("no rule here compares {other:?}"),
            };
            for sql in ["bigint", "boolean"] {
                asked = asked.replace(&format!("${}::{sql}", place + 1), &value);
            }
        }
        Some(asked)
    }

    fn asked(ability: &Ability, action: Action) -> Option<String> {
        asked_of::<Widget>(ability, action)
    }

    const CLASS: TypeId = TypeId::of::<Widget>();

    #[test]
    fn a_row_meets_one_of_its_callers_grants_and_none_of_their_denials() {
        let ability = ability(|rules| {
            rules.tenant(7).can(Read, Widget);
            rules.can(Read, Widget).when(Widget::id.eq(1));
            rules.cannot(Read, Widget).when(Widget::sold.eq(true));
            rules.cannot(Read, Widget).when(Widget::id.eq(2));
        });
        let expected = " WHERE ((org_id = 7 OR id = 1) AND NOT ((sold = true OR id = 2)))";
        assert_eq!(asked(&ability, Action::Read).as_deref(), Some(expected));
    }

    #[test]
    fn a_rule_narrowed_twice_holds_for_the_rows_meeting_both_and_its_tenant() {
        let ability = ability(|rules| {
            let mut org = rules.tenant(7);
            org.can(Read, Widget)
                .when(Widget::id.gt(1))
                .when(Widget::sold.eq(false));
        });
        let expected = " WHERE ((org_id = 7 AND id > 1) AND sold = false)";
        assert_eq!(asked(&ability, Action::Read).as_deref(), Some(expected));
    }

    #[test]
    fn no_action_reaches_an_entity_no_grant_of_it_names() {
        for denied in [
            ability(|_| {}),
            ability(|rules| drop(rules.can(Update, Widget))),
            ability(|rules| drop(rules.can(Read, Gadget))),
            ability(|rules| drop(rules.cannot(Read, Widget).when(Widget::id.eq(1)))),
        ] {
            assert_eq!(asked(&denied, Action::Read), None);
            assert!(!denied.can_class(Action::Read, CLASS));
        }
    }

    #[test]
    fn several_actions_are_granted_on_several_entities_at_once() {
        let ability = ability(|rules| rules.tenant(7).can((Read, Update), (Widget, Gadget)));
        let org = Some(" WHERE org_id = 7".to_owned());
        for action in [Action::Read, Action::Update] {
            assert_eq!(asked(&ability, action), org);
            assert_eq!(asked_of::<Gadget>(&ability, action), org);
        }
        assert_eq!(asked(&ability, Action::Delete), None);
    }

    #[test]
    fn the_wildcard_is_read_for_every_action_and_asks_for_each_where_it_is_the_one_asked() {
        let every = ability(|rules| drop(rules.can(Manage, Widget).when(Widget::id.eq(1))));
        for action in [Action::Create, Action::Delete, Action::Manage] {
            assert_eq!(asked(&every, action).as_deref(), Some(" WHERE id = 1"));
        }
        let (rows, sold) = (Widget::id.lt(9), Widget::sold.eq(true));
        let some = ability(|rules| {
            rules.can((Create, Read, Update), Widget);
            rules.can(Delete, Widget).when(rows);
            rules.cannot(Read, Widget).when(sold);
        });
        let expected = " WHERE (NOT (sold = true) AND id < 9)";
        assert_eq!(asked(&some, Action::Manage).as_deref(), Some(expected));
        let three = ability(|rules| drop(rules.can((Read, Update, Delete), Widget)));
        assert_eq!(asked(&three, Action::Manage), None);
    }

    #[test]
    fn a_class_is_closed_by_a_denial_of_all_its_rows_and_by_no_other() {
        fn closed(denial: impl FnOnce(&mut RowRules<'_>)) -> bool {
            let ability = ability(|rules| {
                rules.can(Read, Widget);
                denial(rules);
            });
            let closed = ability.denied_outright(Action::Read, CLASS);
            assert_eq!(ability.can_class(Action::Read, CLASS), !closed);
            closed
        }
        assert!(closed(|rules| drop(rules.cannot(Read, Widget))));
        assert!(closed(|rules| drop(rules.cannot(Manage, Widget))));
        assert!(!closed(|rules| drop(rules.cannot(Read, Gadget))));
        // A tenant's denial is of its rows.
        assert!(!closed(|rules| drop(rules.tenant(7).cannot(Read, Widget))));
        let (always, never) = (Condition::always, Condition::never);
        let nine = || Widget::id.eq(9);
        for (place, (every, rows)) in [
            (true, always()),
            (true, always() | nine()),
            (true, always() & always()),
            (true, !never()),
            (false, always() & nine()),
            (false, never() | nine()),
            (false, never()),
            (false, !nine()),
        ]
        .into_iter()
        .enumerate()
        {
            let denied = |rules: &mut RowRules<'_>| drop(rules.cannot(Read, Widget).when(rows));
            assert_eq!(closed(denied), every, "{place}");
        }
    }

    #[test]
    fn a_denial_of_one_action_closes_it_and_what_needs_them_all_alone() {
        for barred in Action::CONCRETE {
            let ability = ability(|rules| {
                rules.can(Manage, Widget);
                rules.cannot(barred, Widget);
            });
            for action in Action::CONCRETE {
                assert_eq!(ability.can_class(action, CLASS), action != barred);
            }
            assert!(!ability.can_class(Action::Manage, CLASS));
            assert!(ability.denied_outright(Action::Manage, CLASS));
        }
    }

    #[test]
    fn a_grant_the_credential_falls_short_of_is_withheld_and_its_scope_named() {
        const READ: Scope = Scope::new("widgets:read");
        const AUDIT: Scope = Scope::new("widgets:audit");
        let logs = LogCapture::install();
        let scoped = |granted: &[&str], beside: fn(&mut RowRules<'_>)| {
            let granted = granted.iter().map(|scope| (*scope).to_owned()).collect();
            let builder = AbilityBuilder::new().with_granted_scopes(Some(granted));
            ability_of(builder, |rules| {
                let grant = rules.can(Read, Widget);
                drop(grant.requires_scope(READ).requires_scope(AUDIT));
                rules.cannot(Read, Widget).when(Widget::sold.eq(true));
                beside(rules);
            })
        };
        let missing = |ability: &Ability| ability.missing_scopes(Action::Read, CLASS);
        let withheld = scoped(&["gadgets:read", "widgets:read"], |_| {});
        assert_eq!(asked(&withheld, Action::Read), None);
        assert_eq!(missing(&withheld), [AUDIT]);
        let said = logs.expect_one(crate::TARGET, "rule withheld");
        assert_eq!(said.field("entity").as_deref(), Some("widget"));
        assert_eq!(said.field("scopes").as_deref(), Some("widgets:audit"));
        let whole = scoped(&["widgets:read", "widgets:audit"], |_| {});
        let every = Some(" WHERE NOT (sold = true)");
        assert_eq!(asked(&whole, Action::Read).as_deref(), every);
        assert!(missing(&whole).is_empty());
        assert_eq!(missing(&scoped(&[], |_| {})), [READ, AUDIT]);
        // It denies nothing a grant beside it opens, and no scope lifts a denial.
        let beside = scoped(&[], |rules| drop(rules.can(Read, Widget)));
        assert_eq!(asked(&beside, Action::Read).as_deref(), every);
        let denied = scoped(&[], |rules| drop(rules.cannot(Read, Widget)));
        assert!(missing(&denied).is_empty());
        // Met by another ability, it is named where that one opens what it would.
        let opens = ability(|rules| drop(rules.can(Read, Widget).when(Widget::id.eq(1))));
        assert_eq!(missing(&withheld.intersection(&opens)), [AUDIT]);
        assert!(missing(&withheld.intersection(&ability(|_| {}))).is_empty());
    }

    #[test]
    fn an_intersection_reaches_the_rows_both_sides_reach_and_neither_denies() {
        let mine = ability(|rules| {
            rules.tenant(7).can(Manage, (Widget, Gadget));
            rules.cannot(Read, Widget).when(Widget::sold.eq(true));
        });
        let theirs = ability(|rules| {
            rules.can(Read, Widget).when(Widget::id.lt(9));
            rules.cannot(Read, Widget).when(Widget::id.eq(1));
        });
        for (one, other) in [(&mine, &theirs), (&theirs, &mine)] {
            let both = one.intersection(other);
            let read = asked(&both, Action::Read).expect("each grants it");
            for held in ["org_id = 7", "id < 9", "NOT (", "sold = true", "id = 1"] {
                assert!(read.contains(held), "{held} in {read}");
            }
            assert_eq!(asked(&both, Action::Update), None);
            assert_eq!(asked_of::<Gadget>(&both, Action::Read), None);
        }
        let every = ability(|rules| drop(rules.can(Manage, Widget)));
        let but_one = ability(|rules| {
            rules.can(Manage, Widget);
            rules.cannot(Create, Widget);
        });
        for (one, other) in [(&every, &but_one), (&but_one, &every)] {
            let both = one.intersection(other);
            assert!(both.denied_outright(Action::Create, CLASS));
            assert!(both.can_class(Action::Update, CLASS));
        }
    }

    #[test]
    fn two_grants_that_meet_read_as_one_narrowed_by_both() {
        let rows: [fn() -> Condition<Widget>; 5] = [
            Condition::always,
            Condition::never,
            || Widget::id.eq(1),
            || !Widget::sold.eq(true),
            || Widget::id.lt(9) | Widget::sold.eq(true),
        ];
        let read = |narrowed: &[fn() -> Condition<Widget>]| {
            ability(|rules| {
                let grant = rules.can(Read, Widget);
                drop(
                    narrowed
                        .iter()
                        .fold(grant, |grant, rows| grant.when(rows())),
                );
            })
        };
        for mine in rows {
            for theirs in rows {
                let both = read(&[mine]).intersection(&read(&[theirs]));
                let one = read(&[mine, theirs]);
                assert_eq!(asked(&both, Action::Read), asked(&one, Action::Read));
            }
        }
    }
}
