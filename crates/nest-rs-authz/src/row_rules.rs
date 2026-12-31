//! [`RowRules`] — the rules an ability factory writes on the entities the framework's own ORM
//! reads.

use std::any::TypeId;
use std::marker::PhantomData;

use nest_rs_database::__private::{
    ColumnList, Condition, Entity, ErasedCondition, Subject, Tenanted,
};
use nest_rs_guards::Scope;

use crate::action::{Action, Actions, Update};
use crate::builder::{AbilityBuilder, Can, Cannot};
use crate::error::{Defect, MalformedRuleError};
use crate::judged::unanswerable_in;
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
    /// [`when`](RowRuleSpec::when) and [`fields`](RowRuleSpec::fields) narrow, or a tuple of
    /// them, each granted whole.
    pub fn can<A: Actions, S: Subjects<O>>(&mut self, actions: A, subjects: S) -> S::Grant<'_, A> {
        subjects.granted(self, actions.list())
    }

    /// Deny `actions` on the rows of `subject` its [`when`](RowRuleSpec::when) keeps, whatever
    /// grant reaches them.
    pub fn cannot<A: Actions, E: Entity>(
        &mut self,
        actions: A,
        subject: Subject<E>,
    ) -> RowRuleSpec<'_, E, A, Cannot>
    where
        O: Opening<E>,
    {
        self.rule(actions.list(), subject, true)
    }

    fn rule<E, A, K>(
        &mut self,
        actions: Vec<Action>,
        _: Subject<E>,
        inverted: bool,
    ) -> RowRuleSpec<'_, E, A, K>
    where
        E: Entity,
        O: Opening<E>,
    {
        RowRuleSpec {
            rule: RowRule::new(inverted, self.opening.rows()),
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
    /// What narrows its grant of `A`: nothing, where it names several.
    type Grant<'a, A>
    where
        O: 'a;

    /// Its grant of `actions`, those `A` names, in `rules`.
    fn granted<'a, A>(
        self,
        rules: &'a mut RowRules<'_, O>,
        actions: Vec<Action>,
    ) -> Self::Grant<'a, A>;
}

impl<E: Entity, O: Opening<E>> Subjects<O> for Subject<E> {
    type Grant<'a, A>
        = RowRuleSpec<'a, E, A>
    where
        O: 'a;

    fn granted<'a, A>(
        self,
        rules: &'a mut RowRules<'_, O>,
        actions: Vec<Action>,
    ) -> Self::Grant<'a, A> {
        rules.rule(actions, self, false)
    }
}

macro_rules! several {
    ($first:ident $($rest:ident)*) => {
        #[diagnostic::do_not_recommend]
        impl<O, $first: Subjects<O>, $($rest: Subjects<O>),*> Subjects<O> for ($first, $($rest,)*) {
            type Grant<'a, Of>
                = ()
            where
                O: 'a;

            #[expect(non_snake_case, reason = "each part goes by its type's own letter")]
            fn granted<Of>(self, rules: &mut RowRules<'_, O>, actions: Vec<Action>) {
                let ($first, $($rest,)*) = self;
                $(drop($rest.granted::<Of>(rules, actions.clone()));)*
                drop($first.granted::<Of>(rules, actions));
            }
        }
        several!($($rest)*);
    };
    () => {};
}

several!(A B C D E F G H I J K L M N P Q);

/// One rule for `A` being written on the rows of `E`, a grant ([`Can`]) or a denial ([`Cannot`]):
/// it joins its ability where its statement ends.
pub struct RowRuleSpec<'a, E: Entity, A, K = Can> {
    builder: &'a mut AbilityBuilder,
    actions: Vec<Action>,
    rule: RowRule,
    scopes: Vec<Scope>,
    of: PhantomData<(E, A, K)>,
}

impl<E: Entity, A, K> RowRuleSpec<'_, E, A, K> {
    /// For the rows meeting `condition` alone; said more than once, those meeting each.
    ///
    /// It says which rows are reached, so it is asked of any row of the table: one written in SQL
    /// that fails on a single row, `condition!("1 / {Post::votes} > 0")` on a zero, fails every
    /// statement its ability holds.
    ///
    /// A select in it reads everyone's rows, `Repo::<Member>::unscoped()`: one of its caller's would
    /// ask of them the rules it is a part of, and is refused.
    pub fn when(mut self, condition: Condition<E>) -> Self {
        let held = std::mem::replace(&mut self.rule.when, ErasedCondition::always());
        self.rule.when = ErasedCondition::all(vec![held, condition.into()]);
        self
    }
}

/// The action a rule says [`from`](RowRuleSpec::from) of: the one that starts from a row and leaves
/// another.
#[diagnostic::on_unimplemented(
    message = "a rule for `{Self}` says no `from`",
    label = "starts from no row to leave another",
    note = "what a row is before an update goes in a rule for `Update` alone, `can(Update, Post).from(…)`; what it is whatever is done to it goes in `when`"
)]
pub trait StartsFrom {}

impl StartsFrom for Update {}

impl<E: Entity, A, K> RowRuleSpec<'_, E, A, K> {
    /// For the updates of a row meeting `condition` as it stands before them, which may leave it
    /// out of `condition`. A grant's [`when`](Self::when) holds of the row before and of the one
    /// left, and a denial's bars the update where it holds of either.
    pub fn from(mut self, condition: Condition<E>) -> Self
    where
        A: StartsFrom,
    {
        let held = std::mem::replace(&mut self.rule.from, ErasedCondition::always());
        self.rule.from = ErasedCondition::all(vec![held, condition.into()]);
        self
    }
}

impl<E: Entity, A> RowRuleSpec<'_, E, A> {
    /// Of `columns` alone: what a reply says of a row, what a write may set, and what a statement may
    /// ask of a row, as `RepoError::Forbidden` says. Said more than once, those each names.
    pub fn fields(mut self, columns: impl ColumnList<E>) -> Self {
        let mut named = Vec::new();
        columns.name(&mut named);
        self.rule.keep(named);
        self
    }

    /// Where the caller's credential carries `scope` alone, as
    /// [`RuleSpec::requires_scope`](crate::RuleSpec::requires_scope) says.
    pub fn requires_scope(mut self, scope: Scope) -> Self {
        self.scopes.push(scope);
        self
    }
}

impl<E: Entity, A, K> Drop for RowRuleSpec<'_, E, A, K> {
    fn drop(&mut self) {
        let entity = TypeId::of::<E>();
        for &action in &self.actions {
            // Before the scopes, so that a rule no reply can answer is refused whatever the token.
            if matches!(action, Action::Read | Action::Manage)
                && let Some(columns) = &self.rule.columns
                && let Some((column, field)) = unanswerable_in(E::info(), columns)
            {
                self.builder.malformed.push(MalformedRuleError {
                    action,
                    entity: E::info().name,
                    kind: "grant",
                    defect: Defect::Unanswerable { column, field },
                });
            }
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
    use std::sync::Arc;

    use nest_rs_database::__private::{
        BelongsTo, Changeset, Criteria, Reaches, RowFilter, Statement, Value,
    };
    use nest_rs_orm_macros::entity;
    use nest_rs_testing::LogCapture;

    use super::*;
    use crate::ability::Ability;
    use crate::action::{Create, Delete, Manage, Read, Update};
    use crate::row_rule::{pinned_columns, row_condition, written_rows};

    #[entity]
    struct Widget {
        id: i64,
        #[column(tenant)]
        org_id: i64,
        buyer_id: Option<i64>,
        #[column(default)]
        sold: bool,
    }

    #[entity]
    struct Gadget {
        id: i64,
        #[column(tenant)]
        org_id: i64,
    }

    #[entity]
    struct Gauge {
        id: i64,
        widget_id: i64,
        widget: BelongsTo<Widget>,
        gadget_id: i64,
        gadget: BelongsTo<Gadget>,
    }

    fn ability(rules: impl FnOnce(&mut RowRules<'_>)) -> Arc<Ability> {
        ability_of(AbilityBuilder::new(), rules)
    }

    fn ability_of(
        mut builder: AbilityBuilder,
        rules: impl FnOnce(&mut RowRules<'_>),
    ) -> Arc<Ability> {
        rules(&mut RowRules::of(&mut builder));
        Arc::new(builder.build().expect("rules as they are meant"))
    }

    /// `text` as SQL is said: a column, an operator and a type by their names alone.
    fn said(text: &str) -> String {
        let mut said = text.replace("t1.", "").replace('"', "");
        for operator in ["=", "<", ">"] {
            said = said.replace(&format!("OPERATOR(pg_catalog.{operator})"), operator);
        }
        said.replace("pg_catalog.", "")
    }

    /// Of every entity, each row, and nothing asked of one.
    const EVERY: Reaches = Reaches {
        reader: None,
        rows: |_| ErasedCondition::always(),
    };

    /// What a row of `E` meets for `action` to reach it, as SQL says it: none where no grant
    /// opens it.
    fn asked_of<E: Entity>(ability: &Ability, action: Action) -> Option<String> {
        let rows = row_condition(ability, action, E::info())?;
        let filter = RowFilter::scoped(rows, EVERY);
        let statement = Statement::rows(E::info(), filter, Criteria::default());
        let asked = statement.text().split_once(" AS t1").expect("a table").1;
        let mut asked = said(asked);
        for (place, value) in statement.values().iter().enumerate() {
            let value = match value {
                Value::BigInt(number) => number.to_string(),
                Value::Bool(held) => held.to_string(),
                other => panic!("no rule here compares {other:?}"),
            };
            for sql in ["int8", "bool"] {
                asked = asked.replace(&format!("${}::{sql}", place + 1), &value);
            }
        }
        Some(asked)
    }

    fn asked(ability: &Ability, action: Action) -> Option<String> {
        asked_of::<Widget>(ability, action)
    }

    /// What an update setting `columns` finds and what it leaves, as SQL says them, or the columns
    /// no grant permits.
    fn written(ability: &Ability, columns: impl ColumnList<Widget>) -> Result<String, String> {
        let (entity, mut set) = (Widget::info(), Vec::new());
        columns.name(&mut set);
        let rows = written_rows(ability, Action::Update, entity, &set, EVERY);
        let rows = rows.map_err(|refused| {
            let refused: Vec<String> = refused.iter().map(ToString::to_string).collect();
            refused.join(", ")
        })?;
        let mut sold = Changeset::default();
        sold.set(Widget::sold, true);
        let rows = rows.expect("a grant opens it");
        let update = Statement::update(entity, rows, Criteria::default(), sold);
        let asked = update.text().split_once(" WHERE ").expect("a filter").1;
        let (found, left) = asked.split_once(" RETURNING ").expect("a row");
        let left = left
            .split_once(r#"t1."sold", "#)
            .map_or("", |(_, left)| left);
        Ok(said(&format!("{found} -> {left}")))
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
        let expected = " WHERE (org_id = 7 AND id > 1 AND sold = false)";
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
        assert_eq!(missing(&withheld.narrowed_to(&opens)), [AUDIT]);
        assert!(missing(&withheld.narrowed_to(&ability(|_| {}))).is_empty());
    }

    #[test]
    fn a_grant_permits_the_columns_each_of_its_fields_names() {
        let ability = ability(|rules| {
            let mut org = rules.tenant(7);
            org.can(Update, Widget)
                .fields((Widget::sold, Widget::org_id))
                .fields((Widget::sold, Widget::id));
        });
        assert!(written(&ability, Widget::sold).is_ok());
        let refused = written(&ability, (Widget::id, Widget::sold, Widget::org_id));
        assert_eq!(refused, Err("id, org_id".to_owned()));
    }

    #[test]
    fn a_grant_of_the_action_permits_what_the_wildcards_leaves_out() {
        let ability = ability(|rules| {
            let mut org = rules.tenant(7);
            org.can(Manage, Widget).fields(Widget::sold);
            org.can(Update, Widget).fields(Widget::org_id);
        });
        assert!(written(&ability, (Widget::sold, Widget::org_id)).is_ok());
        assert_eq!(written(&ability, Widget::id), Err("id".to_owned()));
    }

    #[test]
    fn a_fresh_row_is_held_to_the_one_value_its_grants_give_a_column() {
        let held = |ability: &Ability| -> Vec<(String, String)> {
            let pinned = pinned_columns(ability, Widget::info());
            let told = pinned.into_iter().map(|(column, value)| match value {
                Value::BigInt(number) => (column.to_string(), number.to_string()),
                Value::Bool(held) => (column.to_string(), held.to_string()),
                other => panic!("no rule here compares {other:?}"),
            });
            let mut told: Vec<_> = told.collect();
            told.sort_unstable();
            told
        };
        let of = |rules: fn(&mut RowRules<'_>)| ability(rules);
        let said = |held: Vec<(String, String)>| -> String {
            let told = held
                .iter()
                .map(|(column, value)| format!("{column}={value}"));
            told.collect::<Vec<_>>().join(" ")
        };
        for (rules, expected) in [
            // The wildcard's hold it as a create's do, and no other action's; one that leaves a
            // column free takes nothing back.
            (
                (|rules| {
                    rules.tenant(7).can(Create, Widget);
                    rules.can(Manage, Widget).when(Widget::sold.eq(true));
                    rules.can(Update, Widget).when(Widget::id.eq(1));
                }) as fn(&mut RowRules<'_>),
                "org_id=7 sold=true",
            ),
            // Two values are none, nor is what is not one value; what is beside them is.
            (
                |rules| {
                    let mut org = rules.tenant(7);
                    org.can(Create, Widget).when(Widget::id.eq(1));
                    org.can(Create, Widget).when(Widget::id.eq(2));
                },
                "org_id=7",
            ),
            (
                |rules| {
                    let mut org = rules.tenant(7);
                    org.can(Create, Widget).when(Widget::id.eq(1));
                    org.can(Create, Widget).when(Widget::id.lt(9));
                },
                "org_id=7",
            ),
            (
                |rules| {
                    let mut org = rules.tenant(7);
                    let one = org.can(Create, Widget).when(Widget::id.eq(1));
                    drop(one.when(Widget::id.eq(2)));
                },
                "org_id=7",
            ),
            (
                |rules| {
                    let some = Widget::sold.eq(true) | Widget::id.lt(9);
                    rules.tenant(7).can(Create, Widget).when(some);
                },
                "org_id=7",
            ),
            // A value and that there is one are said in one call or in two.
            (
                |rules| {
                    let mut org = rules.tenant(7);
                    let one = org.can(Create, Widget).when(Widget::buyer_id.eq(1));
                    drop(one.when(Widget::buyer_id.is_not_null()));
                },
                "buyer_id=1 org_id=7",
            ),
            // A denial holds a row to nothing.
            (
                |rules| {
                    rules.can(Create, Widget);
                    rules.cannot(Create, Widget).when(Widget::sold.eq(true));
                },
                "",
            ),
        ] {
            assert_eq!(said(held(&of(rules))), expected);
        }
        let mine = of(|rules| drop(rules.tenant(7).can(Create, Widget)));
        let theirs = of(|rules| drop(rules.can(Create, Widget).when(Widget::sold.eq(true))));
        let apart = of(|rules| drop(rules.tenant(8).can(Create, Widget)));
        assert_eq!(said(held(&mine.narrowed_to(&theirs))), "org_id=7 sold=true");
        assert_eq!(said(held(&mine.narrowed_to(&apart))), "");
    }

    #[test]
    fn a_write_both_sides_grant_sets_what_both_permit_of_the_rows_each_starts_from() {
        let mine = ability(|rules| {
            let grant = rules.can(Update, Widget).from(Widget::sold.eq(false));
            drop(grant.fields((Widget::sold, Widget::org_id)));
        });
        let theirs = ability(|rules| {
            let grant = rules.can(Manage, Widget).when(Widget::id.lt(9));
            drop(grant.fields(Widget::sold));
        });
        for (one, other, expected) in [
            (
                &mine,
                &theirs,
                "(sold = $2::bool AND id < $3::int8) \
                 -> ((old.sold = $4::bool AND id < $5::int8)) IS TRUE",
            ),
            (
                &theirs,
                &mine,
                "(id < $2::int8 AND sold = $3::bool) \
                 -> ((id < $4::int8 AND old.sold = $5::bool)) IS TRUE",
            ),
        ] {
            let both = one.narrowed_to(other);
            assert_eq!(written(&both, Widget::sold).as_deref(), Ok(expected));
            assert_eq!(written(&both, Widget::org_id), Err("org_id".to_owned()));
        }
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
            let both = one.narrowed_to(other);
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
            let both = one.narrowed_to(other);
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
        for (place, mine) in rows.into_iter().enumerate() {
            for (other, theirs) in rows.into_iter().enumerate() {
                let both = read(&[mine]).narrowed_to(&read(&[theirs]));
                // Rules held already are held once.
                let one = if place == other {
                    read(&[mine])
                } else {
                    read(&[mine, theirs])
                };
                assert_eq!(asked(&both, Action::Read), asked(&one, Action::Read));
            }
        }
    }

    #[test]
    fn rules_an_ability_holds_already_narrow_it_to_itself_and_any_other_to_another() {
        let nine = || Widget::id.eq(9);
        let of: [fn(&mut RowRules<'_>); 9] = [
            |rules| drop(rules.can(Read, Widget)),
            |rules| drop(rules.can(Update, Widget)),
            |rules| drop(rules.cannot(Read, Widget)),
            |rules| drop(rules.can(Read, Gadget)),
            |rules| drop(rules.can(Read, Widget).when(Widget::id.eq(1))),
            |rules| drop(rules.can(Read, Widget).when(Widget::id.eq(2))),
            |rules| drop(rules.can(Read, Widget).when(Widget::id.ne(1))),
            |rules| drop(rules.can(Read, Widget).fields(Widget::sold)),
            |rules| drop(rules.can(Update, Widget).from(Widget::id.eq(1))),
        ];
        for (place, mine) in of.into_iter().enumerate() {
            for (other, theirs) in of.into_iter().enumerate() {
                let held = ability(mine).narrowed_to(&ability(|rules| {
                    rules.can(Delete, Widget).when(nine());
                }));
                let both = held.narrowed_to(&ability(theirs));
                assert_eq!(Arc::ptr_eq(&held, &both), place == other, "{place} {other}");
            }
        }
    }

    #[test]
    fn a_relation_a_rule_asks_of_is_told_from_one_to_another_entity() {
        let by_widget = |id: i64| {
            let of = Gauge::widget.has(Widget::id.eq(id));
            ability(|rules| drop(rules.can(Read, Gauge).when(of)))
        };
        let by_gadget = || {
            let of = Gauge::gadget.has(Gadget::id.eq(1));
            ability(|rules| drop(rules.can(Read, Gauge).when(of)))
        };
        let held = by_widget(1);
        assert!(Arc::ptr_eq(&held, &held.narrowed_to(&by_widget(1))));
        for other in [by_widget(2), by_gadget()] {
            assert!(!Arc::ptr_eq(&held, &held.narrowed_to(&other)));
        }
    }

    #[test]
    fn a_fresh_row_is_held_to_nothing_where_a_rule_set_creates_none() {
        let mine = ability(|rules| drop(rules.tenant(7).can(Create, Widget)));
        let theirs = ability(|rules| drop(rules.can(Read, Widget)));
        assert_eq!(pinned_columns(&mine, Widget::info()).len(), 1);
        for (one, other) in [(&mine, &theirs), (&theirs, &mine)] {
            let both = one.narrowed_to(other);
            assert!(pinned_columns(&both, Widget::info()).is_empty());
        }
    }

    #[test]
    fn a_write_a_rule_set_grants_nothing_of_reaches_no_row() {
        let mine = ability(|rules| drop(rules.can(Update, Widget)));
        let theirs = ability(|rules| drop(rules.can(Read, Widget)));
        for (one, other) in [(&mine, &theirs), (&theirs, &mine)] {
            let (both, entity) = (one.narrowed_to(other), Widget::info());
            let rows = written_rows(&both, Action::Update, entity, &[], EVERY);
            assert!(matches!(rows, Ok(None)));
        }
    }

    #[test]
    fn every_column_is_granted_where_no_grant_of_any_rule_set_names_one() {
        let whole = ability(|rules| drop(rules.tenant(7).can(Read, Widget)));
        let some = ability(|rules| drop(rules.can(Read, Widget).fields(Widget::sold)));
        let every = |ability: &Ability| ability.grants_every_column(Action::Read, CLASS);
        assert!(every(&whole));
        assert!(!every(&some));
        assert!(!every(&whole.narrowed_to(&some)));
        assert!(!every(&some.narrowed_to(&whole)));
        assert!(!every(&ability(|_| {})));
    }

    #[test]
    fn a_column_one_rule_set_withholds_is_refused_in_the_order_it_was_asked() {
        let mine = ability(|rules| drop(rules.tenant(7).can(Update, Widget).fields(Widget::sold)));
        let theirs = ability(|rules| {
            let columns = (Widget::sold, Widget::org_id);
            drop(rules.can(Update, Widget).fields(columns));
        });
        let both = mine.narrowed_to(&theirs);
        assert!(written(&both, Widget::sold).is_ok());
        let asked = (Widget::org_id, Widget::sold, Widget::id);
        assert_eq!(written(&both, asked), Err("org_id, id".to_owned()));
    }
}
