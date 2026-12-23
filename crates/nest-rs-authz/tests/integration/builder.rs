//! Builder-level invariants exercised through the crate's public API: denial
//! overrides grant, multiple grants compose into an OR'd pre-filter, `fields()`
//! narrows the field set, and a `RuleSpec` commits even if its terminal call is
//! omitted (the `Drop` impl is the commit point).

use std::any::TypeId;
use std::sync::Arc;

use nest_rs_authz::{AbilityBuilder, Action, FieldSet, Predicate, PredicateBuilder};
use nest_rs_guards::Scope;
use sea_orm::{DatabaseBackend, EntityTrait, QueryFilter, QueryTrait};

mod widget {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "widgets")]
    pub(super) struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub org_id: i32,
        pub name: String,
        pub secret: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

fn model(id: i32, org: i32) -> widget::Model {
    widget::Model {
        id,
        org_id: org,
        name: "ada".into(),
        secret: "hunter2".into(),
    }
}

use crate::{child, parent};

/// Belongs to a child, whose own relation a sub-condition here may misname.
mod toy {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "toys")]
    pub(super) struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub child_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {
        #[sea_orm(
            belongs_to = "crate::child::Entity",
            from = "Column::ChildId",
            to = "crate::child::Column::Id"
        )]
        Child,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

mod old {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "old")]
    pub(super) struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[test]
fn denial_overrides_a_matching_grant() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::OrgId, 7));
    b.cannot(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::Id, 13));
    let ability = b.build().expect("valid test ability");

    assert!(ability.can::<widget::Entity>(Action::Read, &model(1, 7)));
    assert!(!ability.can::<widget::Entity>(Action::Read, &model(13, 7)));

    let sql = widget::Entity::find()
        .filter(ability.condition_for::<widget::Entity>(Action::Read))
        .build(DatabaseBackend::Postgres)
        .to_string();
    assert!(
        sql.contains("org_id") && sql.to_lowercase().contains("not"),
        "denial must compile to a NOT clause: {sql}",
    );
}

#[test]
fn multiple_grants_or_into_the_query_filter() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::OrgId, 7));
    b.can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::Id, 99));
    let ability = b.build().expect("valid test ability");

    assert!(ability.can::<widget::Entity>(Action::Read, &model(1, 7)));
    assert!(ability.can::<widget::Entity>(Action::Read, &model(99, 999)));
}

#[test]
fn fields_narrow_to_the_listed_columns() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::OrgId, 7))
        .fields([widget::Column::Id, widget::Column::Name]);
    let ability = b.build().expect("valid test ability");

    match ability.permitted_fields::<widget::Entity>(Action::Read, &model(1, 7)) {
        FieldSet::Only(cols) => {
            assert!(cols.contains("id"));
            assert!(cols.contains("name"));
            assert!(!cols.contains("secret"));
            assert!(!cols.contains("org_id"));
        }
        _ => panic!("expected a restricted field set"),
    }
}

#[test]
fn manage_grants_pass_the_class_gate_for_every_action() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Manage, widget::Entity);
    let ability = b.build().expect("valid test ability");

    let subj = TypeId::of::<widget::Entity>();
    for action in [Action::Read, Action::Create, Action::Update, Action::Delete] {
        assert!(
            ability.can_class(action, subj),
            "Manage must satisfy the gate for {action:?}",
        );
    }
}

#[test]
fn a_rule_spec_commits_when_its_statement_ends_without_a_terminal_call() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, widget::Entity);
    let ability = b.build().expect("valid test ability");

    assert!(ability.can::<widget::Entity>(Action::Read, &model(1, 7)));
}

#[test]
fn a_malformed_cannot_fails_ability_construction() {
    // Declares `child` as the related entity while `Parent` points at `parent`.
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, child::Entity);
    b.cannot(Action::Read, child::Entity).when(|p| {
        p.related::<child::Entity, _>(child::Relation::Parent, |c| c.eq(child::Column::Id, 1))
    });
    // `Ability` is not `Debug`, so `expect_err` is unavailable.
    let err = match b.build() {
        Ok(_) => panic!("a malformed cannot must fail construction"),
        Err(e) => e,
    };

    assert_eq!(err.kind, "denial");
    assert!(
        err.entity.contains("child"),
        "the error names the entity: {}",
        err.entity
    );
    let msg = err.to_string();
    assert!(
        msg.contains("relation predicate"),
        "the error explains the cause: {msg}"
    );
}

/// Negated, a malformed relation would hold for every row; beside a sound condition, a denial
/// carrying it would bar none.
#[test]
fn a_malformed_relation_fails_construction_wherever_a_rule_holds_it() {
    type Predicates = PredicateBuilder<child::Entity>;
    fn malformed(p: &Predicates) -> Predicate<child::Entity> {
        p.related::<child::Entity, _>(child::Relation::Parent, |c| c.eq(child::Column::Id, 1))
    }
    fn sound(p: &Predicates) -> Predicate<child::Entity> {
        p.eq(child::Column::Id, 1)
    }
    #[track_caller]
    fn refused(rule: impl FnOnce(&mut AbilityBuilder)) {
        let mut b = AbilityBuilder::new();
        rule(&mut b);
        let err = b.build().err().expect("construction fails");
        assert!(err.to_string().contains("relation predicate"), "{err}");
    }
    let nested: [fn(Predicates) -> Predicate<child::Entity>; 3] = [
        |p| p.not(malformed(&p)),
        |p| p.all([sound(&p), malformed(&p)]),
        |p| p.any([sound(&p), malformed(&p)]),
    ];

    for condition in nested {
        refused(|b| drop(b.cannot(Action::Update, child::Entity).when(condition)));
    }
    refused(|b| {
        b.can(Action::Update, toy::Entity)
            .when(|p| p.related::<child::Entity, _>(toy::Relation::Child, |c| malformed(&c)));
    });
    refused(|b| {
        b.can(Action::Update, child::Entity)
            .when(|p| malformed(&p))
            .when(|p| sound(&p));
    });
    refused(|b| {
        b.can(Action::Update, child::Entity).from(|p| malformed(&p));
    });
}

/// Only an update starts on one row and writes another.
#[test]
fn a_from_on_a_rule_for_any_action_but_update_fails_construction() {
    for action in [Action::Read, Action::Create, Action::Delete, Action::Manage] {
        let mut b = AbilityBuilder::new();
        b.can(action, child::Entity)
            .from(|p| p.eq(child::Column::Id, 1));
        let err = b.build().err().expect("construction fails");
        assert!(err.to_string().contains("`.from`"), "{err}");
    }
}

/// `RETURNING old.org` reads a table of that name as written, so the rule would hold nothing.
#[test]
fn a_from_on_a_table_named_old_fails_construction() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Update, old::Entity)
        .from(|p| p.eq(old::Column::Id, 1));
    let err = b.build().err().expect("construction fails");
    assert!(err.to_string().contains("rename the table"), "{err}");
}

#[test]
fn a_malformed_grant_also_fails_construction() {
    let logs = nest_rs_testing::LogCapture::install();
    let mut b = AbilityBuilder::new();
    // `widget` differs from both the entity the rule is on (`child`) and the
    // relation's target (`parent`), so the `related` field cannot pass by naming
    // either.
    b.can(Action::Read, child::Entity).when(|p| {
        p.related::<widget::Entity, _>(child::Relation::Parent, |w| w.eq(widget::Column::Id, 1))
    });
    let err = match b.build() {
        Ok(_) => panic!("a malformed grant must fail construction"),
        Err(e) => e,
    };
    assert_eq!(err.kind, "grant");

    let event = logs.expect_one(
        "nest_rs::authz",
        "invalid ability relation predicate — denying all rows",
    );
    assert_eq!(event.level, "error");
    assert_eq!(
        event.field("reason").as_deref(),
        Some("relation_table_mismatch"),
        "the two malformations — a relation pointing elsewhere, and a composite \
         key — are told apart by this field, got {:?}",
        event.fields,
    );
    assert_eq!(
        event.field("related").as_deref(),
        Some("widgets"),
        "…and it names the entity the rule *declared*, not the one it is about: {:?}",
        event.fields,
    );
}

#[test]
fn a_well_formed_relation_predicate_says_nothing() {
    let logs = nest_rs_testing::LogCapture::install();
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, child::Entity).when(|p| {
        p.related::<parent::Entity, _>(child::Relation::Parent, |c| c.eq(parent::Column::Id, 1))
    });
    b.build()
        .unwrap_or_else(|e| panic!("a well-formed relational grant builds: {e}"));
    logs.expect_none(
        "nest_rs::authz",
        "invalid ability relation predicate — denying all rows",
    );
}

/// What a relation's `on_condition` can write unescaped: a fragment closing the
/// parentheses around it, and a keyword holding an `OR` sea-query writes bare.
#[expect(clippy::disallowed_methods, reason = "the fragments under test")]
mod fragments {
    use sea_orm::sea_query::{Expr, ExprTrait};

    pub(super) fn closing() -> Expr {
        Expr::cust("1 = 1)) OR ((1 = 1")
    }

    pub(super) fn holding_an_or() -> Expr {
        Expr::col(("parents", "id")).eq(Expr::custom_keyword("1 OR 1 = 1"))
    }
}

/// A child of `parent` reached through relations whose `on_condition` writes text.
mod ward {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "wards")]
    pub(crate) struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub parent_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(crate) enum Relation {
        #[sea_orm(
            belongs_to = "crate::parent::Entity",
            from = "Column::ParentId",
            to = "crate::parent::Column::Id",
            on_condition = r#"super::fragments::closing()"#
        )]
        Closing,
        #[sea_orm(
            belongs_to = "crate::parent::Entity",
            from = "Column::ParentId",
            to = "crate::parent::Column::Id",
            on_condition = r#"super::fragments::holding_an_or()"#
        )]
        HoldingAnOr,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

/// Org 7's wards, reached through `relation`, but ward 1.
fn wards_of_org_seven(relation: ward::Relation) -> AbilityBuilder {
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, ward::Entity)
        .when(|p| p.related::<parent::Entity, _>(relation, |c| c.eq(parent::Column::OrgId, 7)));
    b.cannot(Action::Read, ward::Entity)
        .when(|p| p.eq(ward::Column::Id, 1));
    b
}

/// The scope writes a rule's condition bare beside its denials: a relation's
/// `on_condition` closing what holds it would read every row but the one denied.
#[test]
fn a_rule_whose_condition_closes_what_holds_it_fails_ability_construction() {
    let logs = nest_rs_testing::LogCapture::install();
    let err = match wards_of_org_seven(ward::Relation::Closing).build() {
        Ok(_) => panic!("a text leaving its place in the scope must fail construction"),
        Err(e) => e,
    };
    assert_eq!(err.kind, "grant");
    let msg = err.to_string();
    assert!(
        msg.contains("unbalanced_parenthesis") && msg.contains("on_condition"),
        "the error says why and where to look: {msg}",
    );
    assert!(!msg.contains("1 = 1"), "never the text: {msg}");

    let event = logs.expect_one(
        "nest_rs::authz",
        "invalid ability rule — its condition's text would not stay where the scope puts it",
    );
    assert_eq!(event.level, "error");
    assert_eq!(
        event.field("reason").as_deref(),
        Some("unbalanced_parenthesis")
    );
    assert_eq!(event.field("entity").as_deref(), Some("wards"));
    assert_eq!(event.field("action").as_deref(), Some("read"));
}

/// A relation's `on_condition` is one operand of the subquery's `WHERE`: an `OR` it
/// writes bare stays beside the rule's own condition, which still holds.
#[test]
fn a_relations_on_condition_holding_an_or_stays_one_operand() {
    let ability = wards_of_org_seven(ward::Relation::HoldingAnOr)
        .build()
        .unwrap_or_else(|e| panic!("its text closes what it opens: {e}"));
    let sql = ward::Entity::find()
        .filter(ability.condition_for::<ward::Entity>(Action::Read))
        .build(DatabaseBackend::Postgres)
        .to_string();
    assert!(
        sql.contains(r#""parents"."org_id" = 7 AND ("parents"."id" = 1 OR 1 = 1))"#),
        "{sql}",
    );
}

/// A value's enum type name is the one text a bound value writes, between quotes it
/// can close: refused holding any `"`, an `OR` it would write reaching past the rule.
#[test]
fn a_rule_comparing_an_enum_whose_type_name_leaves_its_quotes_fails_construction() {
    let label = sea_orm::Value::from(sea_orm::sea_query::Enum {
        type_name: r#"text" OR 1 = 1 OR "x"#.into(),
        value: "a".into(),
    });
    let mut b = AbilityBuilder::new();
    b.can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::Name, label));
    let err = match b.build() {
        Ok(_) => panic!("a type name leaving its quotes must fail construction"),
        Err(e) => e,
    };
    assert!(err.to_string().contains("quote_in_type_name"), "{err}");
}

#[test]
fn no_grant_for_an_entity_produces_a_one_equals_zero_filter() {
    let ability = AbilityBuilder::new().build().expect("valid test ability");
    let sql = widget::Entity::find()
        .filter(ability.condition_for::<widget::Entity>(Action::Read))
        .build(DatabaseBackend::Postgres)
        .to_string();
    assert!(
        sql.contains("1 = 0"),
        "absent grant ⇒ matches nothing: {sql}"
    );
}

/// May export the org's reports: a capability no table holds.
#[nest_rs_authz::capability]
struct Exporting;

#[test]
fn a_capability_is_granted_whole_by_class() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Manage, Exporting);
    let ability = b.build().expect("valid test ability");

    assert!(ability.can_class(Action::Manage, TypeId::of::<Exporting>()));
    assert!(
        ability.can_class(Action::Read, TypeId::of::<Exporting>()),
        "`Manage` is the wildcard on a capability as on an entity",
    );
    assert!(
        !ability.can_class(Action::Read, TypeId::of::<widget::Entity>()),
        "a grant on the capability reaches no entity",
    );
}

#[test]
fn four_grants_on_a_capability_pass_a_site_gated_on_manage() {
    let mut b = AbilityBuilder::new();
    for action in [Action::Read, Action::Create, Action::Update] {
        b.can(action, Exporting);
    }
    let three = b.build().expect("valid test ability");
    assert!(!three.can_class(Action::Manage, TypeId::of::<Exporting>()));

    let mut b = AbilityBuilder::new();
    for action in [Action::Read, Action::Create, Action::Update, Action::Delete] {
        b.can(action, Exporting);
    }
    let four = b.build().expect("valid test ability");
    assert!(four.can_class(Action::Manage, TypeId::of::<Exporting>()));
}

#[test]
fn a_withheld_rule_names_the_entity_or_the_capability_it_would_have_granted() {
    const WIDER: Scope = Scope::new("reports:export");
    let logs = nest_rs_testing::LogCapture::install();
    let mut b = AbilityBuilder::new().with_granted_scopes(Some(Arc::from([])));
    b.can(Action::Read, widget::Entity).requires_scope(WIDER);
    b.can(Action::Manage, Exporting).requires_scope(WIDER);
    b.build().expect("valid test ability");

    let named: Vec<_> = logs
        .find("nest_rs::authz", "rule withheld")
        .iter()
        .map(|line| (line.field("entity"), line.field("capability")))
        .collect();
    assert_eq!(
        named,
        [
            (Some("widgets".to_owned()), None),
            (None, Some("Exporting".to_owned())),
        ],
    );
}

#[test]
fn a_capability_a_token_was_not_granted_names_the_scope_it_lacks() {
    let narrow: std::sync::Arc<[String]> = std::sync::Arc::from(["reports:read".to_owned()]);
    let mut b = AbilityBuilder::new().with_granted_scopes(Some(narrow));
    b.can(Action::Manage, Exporting)
        .requires_scope(Scope::new("reports:export"));
    let ability = b.build().expect("valid test ability");

    let exporting = TypeId::of::<Exporting>();
    assert!(!ability.can_class(Action::Manage, exporting));
    assert_eq!(
        ability.missing_scopes(Action::Manage, exporting),
        [Scope::new("reports:export")],
        "the refusal names what a wider token would carry",
    );
}

#[test]
fn a_capability_beside_an_entity_leaves_the_entitys_rows_unwidened() {
    let mut b = AbilityBuilder::new();
    b.can(Action::Manage, Exporting);
    b.can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::OrgId, 7));
    let ability = b.build().expect("valid test ability");

    assert!(ability.can::<widget::Entity>(Action::Read, &model(1, 7)));
    assert!(!ability.can::<widget::Entity>(Action::Read, &model(1, 8)));
}
