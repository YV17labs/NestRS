//! Fluent builder for `AbilityFactory`:
//! `ab.can(Action::Read, users::Entity).when(|p| …).fields([…])`.
//!
//! A [`RuleSpec`] commits on drop — the rule is finalized by ending the
//! statement, with no terminal call to forget. Its kind, [`Can`] or [`Cannot`],
//! decides what it takes: a denial narrows rows alone, whatever the token.

use std::any::{Any, TypeId};
use std::marker::PhantomData;
use std::sync::Arc;

use nest_rs_guards::Scope;
use sea_orm::sea_query::Condition;
use sea_orm::{EntityTrait, IdenStatic};

use crate::ability::{Ability, FieldSet, Rule, When};
use crate::action::Action;
use crate::contained::Uncontained;
use crate::error::{Defect, MalformedRuleError};
use crate::grantable::Named;
use crate::predicate::{OLD, Predicate, PredicateBuilder};
#[cfg(feature = "orm")]
use crate::row_rule::RowRule;
use crate::{Grantable, Narrowable};

/// Accumulates rules into an [`Ability`]. Handed to
/// [`AbilityFactory::define`](crate::AbilityFactory::define); each
/// [`can`](Self::can) / [`cannot`](Self::cannot) opens a [`RuleSpec`] that
/// commits on drop.
#[derive(Default)]
pub struct AbilityBuilder {
    ability: Ability,
    /// Rules refused as malformed, so [`build`](Self::build) fails rather than a
    /// malformed denial going fail-open.
    malformed: Vec<MalformedRuleError>,
    /// What the actor's credential was granted, or `None` when the credential
    /// is not scope-aware. See [`with_granted_scopes`](Self::with_granted_scopes).
    granted_scopes: Option<Arc<[String]>>,
}

impl AbilityBuilder {
    /// An empty builder with no rules — grants nothing until `can` is called.
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed the OAuth scopes the actor's credential carries, which decides
    /// which [`requires_scope`](RuleSpec::requires_scope) grants materialize.
    ///
    /// `None` — the default — means the credential is not scope-aware (a
    /// session, an mTLS identity, a test actor), and every scoped grant applies
    /// in full. `Some` means it is, and a grant requiring a scope the list does
    /// not carry is **withheld**: not added, and remembered so the refusal can
    /// name it. A denial takes no scope, so it holds whatever the list carries.
    ///
    /// The ability guard calls this with the request's
    /// `nest_rs_guards::GrantedScopes::shared()`; an app writing an
    /// `AbilityFactory` never does.
    pub fn with_granted_scopes(mut self, scopes: Option<Arc<[String]>>) -> Self {
        self.granted_scopes = scopes;
        self
    }

    /// The scopes `required` names that this actor's credential does not carry,
    /// compared exactly (RFC 6749 §3.3: scopes are opaque tokens, never patterns).
    fn missing_from_grant(&self, required: &[Scope]) -> Vec<Scope> {
        let Some(granted) = &self.granted_scopes else {
            return Vec::new();
        };
        required
            .iter()
            .copied()
            .filter(|&scope| !granted.iter().any(|carried| *carried == scope))
            .collect()
    }

    /// The words of the scopes the credential lacks of `required`, where it lacks any: a grant
    /// of `action` on `class` requiring them is withheld, and remembered so the refusal can name
    /// them. A denial requires none: withheld for a narrower token, it would widen it.
    pub(crate) fn withheld(
        &mut self,
        action: Action,
        class: TypeId,
        required: &[Scope],
    ) -> Option<String> {
        let missing = self.missing_from_grant(required);
        if missing.is_empty() {
            return None;
        }
        let words = missing.join(" ");
        self.ability.withhold(action, class, missing);
        Some(words)
    }

    #[cfg(feature = "orm")]
    pub(crate) fn add_row_rule(&mut self, action: Action, entity: TypeId, rule: RowRule) {
        self.ability.add_row_rule(action, entity, rule);
    }

    /// Begin a grant: on an entity, narrowed with [`when`](RuleSpec::when) /
    /// [`fields`](RuleSpec::fields), or on a capability `#[capability]` declares,
    /// which the grant covers whole.
    pub fn can<G: Grantable>(&mut self, action: Action, _granted: G) -> RuleSpec<'_, G> {
        RuleSpec::new(self, action, false)
    }

    /// Begin a denial — a matching denial overrides a matching grant, and one
    /// neither [`when`](RuleSpec::when) nor [`from`](RuleSpec::from) narrows
    /// matches every row, so the class gate refuses the action outright.
    ///
    /// An entity's alone: a denial narrows the rows a grant reaches, and a
    /// capability has none — a grant not written is its denial.
    ///
    /// A denial holds whatever the token carries and hides rows, never
    /// columns: it takes neither `requires_scope` nor `fields`.
    ///
    /// ```compile_fail,E0599
    /// # use nest_rs_authz::{AbilityBuilder, Action};
    /// # mod post {
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "posts")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         pub id: i32,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// # const POSTS_ADMIN: nest_rs_guards::Scope = nest_rs_guards::Scope::new("posts:admin");
    /// # let mut ab = AbilityBuilder::new();
    /// ab.cannot(Action::Delete, post::Entity).requires_scope(POSTS_ADMIN);
    /// ```
    pub fn cannot<E: Narrowable>(&mut self, action: Action, _entity: E) -> RuleSpec<'_, E, Cannot> {
        RuleSpec::new(self, action, true)
    }

    /// Finalize the rule set. Fails with [`MalformedRuleError`] if any rule was
    /// refused: a relation predicate rejected as malformed, or a text its condition
    /// writes that would not stay where the scope writes it.
    pub fn build(mut self) -> Result<Ability, MalformedRuleError> {
        match self.malformed.drain(..).next() {
            Some(err) => Err(err),
            None => Ok(self.ability),
        }
    }

    /// [`build`](Self::build) for the **anonymous** caller: the rule set is
    /// identical, but the result answers `true` to
    /// [`Ability::is_visitor`](crate::Ability::is_visitor).
    pub fn build_visitor(self) -> Result<Ability, MalformedRuleError> {
        self.build().map(|mut ability| {
            ability.mark_visitor();
            ability
        })
    }
}

/// The kind of rule [`AbilityBuilder::can`] opens: a grant, which a scope may
/// withhold and a field list may narrow.
#[derive(Debug)]
#[expect(
    clippy::exhaustive_enums,
    reason = "uninhabited: a type-level marker no value ever takes"
)]
pub enum Can {}

/// The kind of rule [`AbilityBuilder::cannot`] opens: a denial, which narrows
/// rows alone and holds whatever the token carries.
#[derive(Debug)]
#[expect(
    clippy::exhaustive_enums,
    reason = "uninhabited: a type-level marker no value ever takes"
)]
pub enum Cannot {}

/// One in-progress rule on `G`, a grant ([`Can`]) or a denial ([`Cannot`]).
/// Commits on drop — binding to a variable defers the commit, and the builder
/// cannot be reused while a spec is still alive.
pub struct RuleSpec<'a, G: Grantable, K = Can> {
    builder: &'a mut AbilityBuilder,
    action: Action,
    inverted: bool,
    /// The predicates [`when`](Self::when) narrowed the rule's rows by, every one
    /// to hold, empty while the rule holds for every row.
    rows: Vec<Arc<dyn ErasedPredicate>>,
    /// The predicates [`from`](Self::from) asks of the row an update starts from.
    start: Vec<Arc<dyn ErasedPredicate>>,
    /// The columns [`fields`](RuleSpec::fields) narrowed a grant to; named
    /// apart from that method, or a call on a denial would read as reaching a
    /// private field.
    columns: FieldSet,
    required_scopes: Vec<Scope>,
    kind: PhantomData<fn() -> (G, K)>,
}

/// A [`when`](RuleSpec::when) or [`from`](RuleSpec::from) predicate with its entity
/// erased, so a rule on any [`Grantable`] carries one; lowered to SQL only when its rule
/// materializes.
trait ErasedPredicate: Any + Send + Sync {
    /// Whether it holds the `Deny` a rejected relation leaves, at any depth.
    fn malformed(&self) -> bool;

    /// Whether it holds for every row by its shape, so it narrows nothing.
    fn is_always(&self) -> bool;

    /// Why a text it writes would not stay where the scope writes it, if one would not.
    fn uncontained(&self) -> Option<Uncontained>;

    fn condition(&self) -> Condition;
}

impl<E> ErasedPredicate for Predicate<E>
where
    E: EntityTrait,
    E::Column: Send + Sync + 'static,
{
    fn malformed(&self) -> bool {
        Predicate::malformed(self)
    }

    fn is_always(&self) -> bool {
        self.holds_for_every_row()
    }

    fn uncontained(&self) -> Option<Uncontained> {
        Predicate::uncontained(self)
    }

    fn condition(&self) -> Condition {
        self.to_condition()
    }
}

impl<'a, G: Grantable, K> RuleSpec<'a, G, K> {
    fn new(builder: &'a mut AbilityBuilder, action: Action, inverted: bool) -> Self {
        Self {
            builder,
            action,
            inverted,
            rows: Vec::new(),
            start: Vec::new(),
            columns: FieldSet::All,
            required_scopes: Vec::new(),
            kind: PhantomData,
        }
    }
}

impl<G: Grantable> RuleSpec<'_, G> {
    /// Gate this grant behind an OAuth scope: it materializes only when the
    /// caller's credential carries `scope`, one the app declares once as a
    /// [`Scope`] constant, which its protected resource advertises too.
    ///
    /// ```
    /// # use std::any::TypeId;
    /// # use std::sync::Arc;
    /// # use nest_rs_authz::{AbilityBuilder, Action};
    /// use nest_rs_guards::Scope;
    /// # mod post {
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "posts")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         pub id: i32,
    /// #         pub org_id: i32,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// # struct Actor {
    /// #     org_id: i32,
    /// # }
    /// # let actor = Actor { org_id: 7 };
    /// # let granted: Arc<[String]> = Arc::from(["profile".to_owned()]);
    /// # let mut ab = AbilityBuilder::new().with_granted_scopes(Some(granted));
    /// const POSTS_READ: Scope = Scope::new("posts:read");
    ///
    /// ab.can(Action::Read, post::Entity)
    ///     .when(|p| p.eq(post::Column::OrgId, actor.org_id))
    ///     .requires_scope(POSTS_READ);
    /// # let ability = ab.build()?;
    ///
    /// let posts = TypeId::of::<post::Entity>();
    /// assert!(!ability.can_class(Action::Read, posts));
    /// assert_eq!(ability.missing_scopes(Action::Read, posts), [POSTS_READ]);
    /// # Ok::<(), nest_rs_authz::MalformedRuleError>(())
    /// ```
    ///
    /// Call it more than once to require **all** of the named scopes; a caller
    /// missing any one of them loses the grant, and the refusal names the ones
    /// they lack. Scopes are opaque tokens compared exactly (RFC 6749 §3.3),
    /// never patterns.
    ///
    /// A credential that is not scope-aware — no
    /// [`PrincipalIdentity::scopes`](https://docs.rs/nest-rs-authn) — is not
    /// gated by this at all.
    ///
    /// A string is no scope, so a rule cannot require one no declaration
    /// holds:
    ///
    /// ```compile_fail,E0308
    /// # use nest_rs_authz::{AbilityBuilder, Action, capability};
    /// # #[capability]
    /// # struct Exporting;
    /// # let mut ab = AbilityBuilder::new();
    /// ab.can(Action::Manage, Exporting).requires_scope("reports:export");
    /// ```
    pub fn requires_scope(mut self, scope: Scope) -> Self {
        self.required_scopes.push(scope);
        self
    }
}

// Bounded per method, never per impl: a capability calling one is refused
// with `Narrowable`'s sentence, where an unmet impl bound reads as no method.
impl<G: Grantable, K> RuleSpec<'_, G, K> {
    /// `.when(|p| p.eq(users::Column::OrgId, actor.org_id))`: the rule holds
    /// for the rows the predicate matches alone. Said more than once, for the rows
    /// every predicate matches.
    pub fn when(mut self, build: impl FnOnce(PredicateBuilder<G>) -> Predicate<G>) -> Self
    where
        G: Narrowable,
    {
        self.rows.push(Arc::new(build(PredicateBuilder::new())));
        self
    }

    /// What must also hold of the row an update starts from, and is not asked of the row
    /// it writes, so the update may take its row out of it, where a [`when`](Self::when)
    /// holds of both. A row another grant found, starting outside this `from`, is held to
    /// that other grant alone.
    ///
    /// ```
    /// # use nest_rs_authz::{AbilityBuilder, Action};
    /// # mod post {
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "posts")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         pub id: i32,
    /// #         pub org_id: i32,
    /// #         pub status: String,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// # let mut ab = AbilityBuilder::new();
    /// ab.can(Action::Update, post::Entity)
    ///     .when(|p| p.eq(post::Column::OrgId, 7))
    ///     .from(|p| p.eq(post::Column::Status, "draft"));
    /// let ability = ab.build()?;
    ///
    /// let draft = post::Model { id: 1, org_id: 7, status: "draft".into() };
    /// assert!(ability.can::<post::Entity>(Action::Update, &draft));
    /// let published = post::Model { status: "published".into(), ..draft };
    /// assert!(!ability.can::<post::Entity>(Action::Update, &published));
    /// # Ok::<(), nest_rs_authz::MalformedRuleError>(())
    /// ```
    ///
    /// Keep in `when` what no update may change, the tenant first: a column only `from`
    /// reads may be set to anything.
    ///
    /// A rule for [`Action::Update`] alone takes it: on any other, [`Action::Manage`]
    /// included, it fails the build ([`MalformedRuleError`]).
    ///
    /// On a denial it bars an update starting on a row it matches, and no row written:
    /// `cannot(Action::Update, …)` from `status = "archived"` freezes an archived row and
    /// lets one be archived. Said more than once, every condition holds.
    pub fn from(mut self, build: impl FnOnce(PredicateBuilder<G>) -> Predicate<G>) -> Self
    where
        G: Narrowable,
    {
        if G::default().table_name() == OLD {
            self.malformed(Defect::FromOnOld);
        }
        self.start.push(Arc::new(build(PredicateBuilder::new())));
        self
    }
}

impl<G: Grantable> RuleSpec<'_, G> {
    /// Restrict the grant to these columns, named by their `Column`, whatever the
    /// database or the wire calls them. Without this, every column is permitted; said
    /// more than once, the columns every call names.
    ///
    /// On a grant a reply reads, `Read` or `Manage`, a wire row built under it holds
    /// only these, and every other reads `null`: so a column it leaves out must be
    /// one its wire type can answer null, an `Option` or a column `#[expose(nullable)]`
    /// declares, or the build fails naming it ([`MalformedRuleError`]). On one a write
    /// reads, `Update`, `Create` or `Manage`, they are what the write may set: `Repo`
    /// and `Creatable` refuse any other by name, sending nothing, and read neither
    /// the key, which addresses the row and is `when`'s to hold, nor what a hook, a
    /// pin or a default fills
    /// ([`condition_for_columns`](crate::Ability::condition_for_columns)).
    pub fn fields<C: IdenStatic>(mut self, columns: impl IntoIterator<Item = C>) -> Self
    where
        G: Narrowable<__Column = C>,
    {
        self.columns = FieldSet::Only(columns.into_iter().map(|c| c.as_str()).collect())
            .narrowed(&self.columns);
        if matches!(self.action, Action::Read | Action::Manage)
            && let Some((column, field)) =
                crate::judged::unanswerable(TypeId::of::<G>(), &self.columns)
        {
            self.malformed(Defect::Unanswerable { column, field });
        }
        self
    }
}

impl<G: Grantable, K> RuleSpec<'_, G, K> {
    /// Remember this rule as refused for `defect`, so the build fails.
    fn malformed(&mut self, defect: Defect) {
        self.builder.malformed.push(MalformedRuleError {
            action: self.action,
            entity: std::any::type_name::<G>(),
            kind: if self.inverted { "denial" } else { "grant" },
            defect,
        });
    }
}

impl<G: Grantable, K> Drop for RuleSpec<'_, G, K> {
    fn drop(&mut self) {
        if !self.start.is_empty() && self.action != Action::Update {
            self.malformed(Defect::FromOutsideUpdate);
        }
        // A `Deny` predicate only comes from a rejected `related(...)`. Checked
        // before the scope gate, so a developer error surfaces whatever the token.
        if self
            .rows
            .iter()
            .chain(&self.start)
            .any(|rows| rows.malformed())
        {
            self.malformed(Defect::Relation);
        }
        // No parenthesis of its own holds the rule in the scope, beside its denials
        // and the tombstone's: a text leaving its place there reaches past them.
        if let Some(why) = self
            .rows
            .iter()
            .chain(&self.start)
            .find_map(|rows| rows.uncontained())
        {
            tracing::error!(
                target: crate::TARGET,
                action = self.action.as_str(),
                entity = G::__line_name(),
                reason = why.as_str(),
                "invalid ability rule — its condition's text would not stay where the scope puts it",
            );
            self.malformed(Defect::Uncontained(why));
        }

        let class = TypeId::of::<G>();
        let (action, required) = (self.action, &self.required_scopes);
        if let Some(missing) = self.builder.withheld(action, class, required) {
            tracing::debug!(
                target: crate::TARGET,
                action = action.as_str(),
                entity = Named::of::<G>().entity,
                capability = Named::of::<G>().capability,
                scopes = missing,
                reason = "missing_scope",
                "rule withheld",
            );
            return;
        }

        // A condition holding for every row narrows nothing, so the class gate reads a
        // denial of that shape as the outright one it is.
        self.rows.retain(|rows| !rows.is_always());
        self.start.retain(|start| !start.is_always());
        let condition = self
            .rows
            .iter()
            .chain(&self.start)
            .fold(Condition::all(), |all, rows| all.add(rows.condition()));
        let when = std::mem::take(&mut self.rows)
            .into_iter()
            .map(|rows| When::Predicate(rows as Arc<dyn Any + Send + Sync>))
            .chain(
                std::mem::take(&mut self.start)
                    .into_iter()
                    .map(|start| When::From(start as Arc<dyn Any + Send + Sync>)),
            )
            .reduce(|one, other| When::Both(Arc::new(one), Arc::new(other)));
        self.builder.ability.add_rule(
            self.action,
            TypeId::of::<G>(),
            Rule {
                inverted: self.inverted,
                condition,
                when,
                fields: std::mem::take(&mut self.columns),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use sea_orm::{DatabaseBackend, QueryFilter, QueryTrait};

    use super::*;

    mod widget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "widgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub org_id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    /// The shared scope list the ability guard hands the builder.
    fn scopes<const N: usize>(granted: [&str; N]) -> Arc<[String]> {
        granted.iter().map(|s| (*s).to_owned()).collect()
    }

    fn widgets() -> TypeId {
        TypeId::of::<widget::Entity>()
    }

    /// One scoped grant, built against the scopes a credential carries.
    fn ability_with(granted: Option<Arc<[String]>>) -> Ability {
        let mut ab = AbilityBuilder::new().with_granted_scopes(granted);
        ab.can(Action::Read, widget::Entity)
            .requires_scope(Scope::new("widgets:read"));
        ab.build().expect("a valid rule set")
    }

    #[test]
    fn a_credential_carrying_the_scope_gets_the_rule() {
        let ability = ability_with(Some(scopes(["widgets:read"])));
        assert!(ability.can_class(Action::Read, widgets()));
        assert!(
            ability.missing_scopes(Action::Read, widgets()).is_empty(),
            "nothing was withheld, so there is nothing to ask for",
        );
    }

    #[test]
    fn a_narrow_credential_loses_the_rule_and_learns_what_to_ask_for() {
        let ability = ability_with(Some(scopes(["ledgers:export"])));
        assert!(
            !ability.can_class(Action::Read, widgets()),
            "a withheld grant must not widen anything",
        );
        assert_eq!(
            ability.missing_scopes(Action::Read, widgets()),
            [Scope::new("widgets:read")],
        );
    }

    #[test]
    fn a_scope_is_an_opaque_token_never_a_wildcard() {
        // RFC 6749 §3.3: `widgets:*` is a value, never a pattern.
        let ability = ability_with(Some(scopes(["widgets:*"])));
        assert!(!ability.can_class(Action::Read, widgets()));
        assert_eq!(
            ability.missing_scopes(Action::Read, widgets()),
            [Scope::new("widgets:read")]
        );
    }

    #[test]
    fn a_credential_that_is_not_scope_aware_is_never_gated() {
        let ability = ability_with(None);
        assert!(ability.can_class(Action::Read, widgets()));
        assert!(ability.missing_scopes(Action::Read, widgets()).is_empty());
    }

    #[test]
    fn an_empty_grant_is_not_the_same_as_no_grant_information() {
        // `Some([])` is an OAuth credential that was granted nothing.
        let ability = ability_with(Some(scopes([])));
        assert!(!ability.can_class(Action::Read, widgets()));
        assert_eq!(
            ability.missing_scopes(Action::Read, widgets()),
            [Scope::new("widgets:read")],
        );
    }

    #[test]
    fn every_named_scope_is_required_and_only_the_missing_ones_are_reported() {
        let mut ab = AbilityBuilder::new().with_granted_scopes(Some(scopes(["widgets:read"])));
        ab.can(Action::Manage, widget::Entity)
            .requires_scope(Scope::new("widgets:read"))
            .requires_scope(Scope::new("widgets:write"));
        let ability = ab.build().expect("a valid rule set");

        assert!(
            !ability.can_class(Action::Manage, widgets()),
            "requiring two scopes means both, not either",
        );
        assert_eq!(
            ability.missing_scopes(Action::Manage, widgets()),
            [Scope::new("widgets:write")],
            "the caller is only told about what they actually lack",
        );
    }

    #[test]
    fn a_withheld_rule_beside_a_granted_one_is_not_a_denial() {
        let mut ab = AbilityBuilder::new().with_granted_scopes(Some(scopes([])));
        ab.can(Action::Read, widget::Entity);
        ab.can(Action::Read, widget::Entity)
            .requires_scope(Scope::new("widgets:admin"));
        let ability = ab.build().expect("a valid rule set");

        assert!(ability.can_class(Action::Read, widgets()));
    }

    #[test]
    fn a_scope_withheld_on_the_manage_wildcard_answers_a_read_refusal() {
        let mut ab = AbilityBuilder::new().with_granted_scopes(Some(scopes([])));
        ab.can(Action::Manage, widget::Entity)
            .requires_scope(Scope::new("widgets:write"));
        let ability = ab.build().expect("a valid rule set");

        assert!(!ability.can_class(Action::Read, widgets()));
        assert_eq!(
            ability.missing_scopes(Action::Read, widgets()),
            [Scope::new("widgets:write")],
        );
    }

    /// Two grants, either sufficient: the refusal names one set — every scope
    /// of it needed, and enough — the action's own grant before the wildcard's,
    /// so a client asking for it never asks for more than it needs.
    #[test]
    fn of_two_sufficient_grants_the_refusal_names_the_narrowest_alone() {
        let mut ab = AbilityBuilder::new().with_granted_scopes(Some(scopes([])));
        ab.can(Action::Manage, widget::Entity)
            .requires_scope(Scope::new("widgets:write"));
        ab.can(Action::Read, widget::Entity)
            .requires_scope(Scope::new("widgets:read"));
        ab.can(Action::Read, widget::Entity)
            .requires_scope(Scope::new("widgets:audit"));
        let ability = ab.build().expect("a valid rule set");

        assert!(!ability.can_class(Action::Read, widgets()));
        assert_eq!(
            ability.missing_scopes(Action::Read, widgets()),
            [Scope::new("widgets:read")],
            "one grant's scopes, never the union of every grant's",
        );
        assert_eq!(
            ability.missing_scopes(Action::Manage, widgets()),
            [Scope::new("widgets:write")],
        );
    }

    #[test]
    fn a_denial_holds_for_a_token_carrying_no_scope() {
        let mut ab = AbilityBuilder::new().with_granted_scopes(Some(scopes([])));
        ab.can(Action::Read, widget::Entity);
        ab.cannot(Action::Read, widget::Entity);
        let ability = ab.build().expect("a valid rule set");

        assert!(
            !ability.can_class(Action::Read, widgets()),
            "a token asking fewer scopes never escapes a denial",
        );
        assert!(
            ability.missing_scopes(Action::Read, widgets()).is_empty(),
            "no scope lifts a denial, so none is advertised",
        );
    }

    #[test]
    fn an_unscoped_rule_set_is_untouched_by_any_of_this() {
        let mut ab = AbilityBuilder::new().with_granted_scopes(Some(scopes([])));
        ab.can(Action::Read, widget::Entity);
        let ability = ab.build().expect("a valid rule set");

        assert!(ability.can_class(Action::Read, widgets()));
        assert!(ability.missing_scopes(Action::Read, widgets()).is_empty());
    }

    fn a_widget(id: i32, org_id: i32) -> widget::Model {
        widget::Model { id, org_id }
    }

    /// The first `when`'s tenant is not dropped by the second.
    #[test]
    fn a_rule_saying_when_twice_holds_for_the_rows_both_admit() {
        let mut ab = AbilityBuilder::new();
        ab.can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 7))
            .when(|p| p.eq(widget::Column::Id, 1));
        let ability = ab.build().expect("a valid rule set");

        assert!(ability.can::<widget::Entity>(Action::Read, &a_widget(1, 7)));
        assert!(!ability.can::<widget::Entity>(Action::Read, &a_widget(1, 8)));
        let sql = widget::Entity::find()
            .filter(ability.condition_for::<widget::Entity>(Action::Read))
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(
            sql.contains(r#""widgets"."org_id" = 7"#) && sql.contains(r#""widgets"."id" = 1"#),
            "{sql}",
        );
    }

    #[test]
    fn a_grant_saying_fields_twice_permits_the_columns_both_name() {
        let mut ab = AbilityBuilder::new();
        ab.can(Action::Update, widget::Entity)
            .fields([widget::Column::OrgId])
            .fields([widget::Column::Id, widget::Column::OrgId]);
        let ability = ab.build().expect("a valid rule set");

        let permits =
            |column| ability.condition_for_columns::<widget::Entity>(Action::Update, &[column]);
        assert!(permits(widget::Column::OrgId).is_ok());
        let refused = permits(widget::Column::Id).expect_err("the first list leaves it out");
        assert_eq!(refused.columns, ["id"]);
    }
}
