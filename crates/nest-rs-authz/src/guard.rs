//! [`AuthzGuard<F>`] — request-scoped bridge from the authenticated actor to
//! the [`Ability`] the enforcement layers read. Generic over
//! the app's [`AbilityFactory`].

use std::any::TypeId;
use std::sync::Arc;

use nest_rs_core::__private::MetaValue;
use nest_rs_core::{
    Edge, Layer, MissingAmbientError, Posture, UnitContext, async_trait, injectable,
};
use nest_rs_guards::__private::anonymous_denial;
use nest_rs_guards::{Denial, GrantedScopes, Guard, GuardPhase, PrincipalClaim};

use crate::context::{AmbientAbility, within_given};
use crate::gate::reason;
use crate::narrowing::{Caller, HeldPolicy};
use crate::{Ability, AbilityBuilder, AbilityFactory, MalformedRuleError};

/// Bind after the auth guard: `#[use_guards(AuthnGuard, AuthzGuard<AuthzAbility>)]`.
/// `F::Actor` is the principal the authentication guard attached; its absence
/// on a non-public route is a `500` (an authn guard must run first). On a
/// `#[public]` unit of any edge, and on an in-band endpoint (`/graphql`) whose
/// operations gate themselves, the guard builds an Ability for the anonymous
/// (visitor) actor — see the dev's `AbilityFactory` to define visitor rules —
/// and for the actor when a guard ahead of it identified one, on a unit as on a
/// route.
///
/// The ability is attached for the rest of the request: on every edge, the reads
/// it scopes run where the unit's posture names an entity or a capability, and
/// nowhere else, and each wire row the unit answers is judged under it where it
/// is built. Another policy's guard on the same request, from the pool, a
/// controller, a route or one list, replaces none: a row, a column or an action is
/// granted where every one of them grants it, in whatever order they run. Run again,
/// it changes nothing, or holds the rules of both where another principal was
/// attached since. A
/// controller meant to open more than the pool binds its own guard under a pool
/// listing authentication alone.
///
/// An app aliases it once at its authz module's root, as it does `AuthnGuard`:
/// `pub type AuthzGuard = nest_rs::authz::AuthzGuard<AuthzAbility>;`.
#[injectable]
#[derive(Layer)]
pub struct AuthzGuard<F: AbilityFactory> {
    #[inject]
    factory: Arc<F>,
}

impl<F: AbilityFactory> AuthzGuard<F> {
    /// The rules of the actor a guard ahead of this one identified, if any.
    fn actor(&self, cx: &UnitContext<'_>) -> Option<Result<Ability, MalformedRuleError>> {
        let actor = cx.ambient::<F::Actor>()?;
        // Absent ⇒ the principal is not scope-aware and no rule is scope-gated.
        let granted = cx
            .ambient::<GrantedScopes>()
            .map(|granted| granted.shared());
        let mut builder = AbilityBuilder::new().with_granted_scopes(granted);
        self.factory.define(&actor, &mut builder);
        Some(builder.build())
    }

    /// A caller no credential backs: the factory's visitor branch decides.
    fn visitor(&self) -> Result<Ability, MalformedRuleError> {
        // No credential, so no scopes — `Some(empty)`, not `None`: a scope-gated
        // visitor rule is withheld, never granted to everyone.
        let mut builder = AbilityBuilder::new().with_granted_scopes(Some(Arc::from([])));
        self.factory.define_visitor(&mut builder);
        // Marked anonymous, so a posture's gate can refuse a visitor.
        builder.build_visitor()
    }
}

/// Whether `cx` is a federation root field: its site reads no posture, so nothing
/// after this guard would refuse a visitor.
#[cfg(feature = "graphql")]
fn states_no_posture(cx: &UnitContext<'_>) -> bool {
    use nest_rs_graphql::{FieldRole, GraphqlView};
    cx.switch_to::<GraphqlView>()
        .is_some_and(|field| field.role() == FieldRole::Federation)
}

/// Every other edge's unit answers to its posture.
#[cfg(not(feature = "graphql"))]
fn states_no_posture(_cx: &UnitContext<'_>) -> bool {
    false
}

/// A malformed rule fails construction (fail-closed): the unit is denied rather
/// than handed an ability whose denial evaporates.
fn misconfigured(malformed: MalformedRuleError) -> Denial {
    Denial::internal("authorization rules are misconfigured")
        .with_reason(reason::RULES_MISCONFIGURED)
        .with_source(malformed)
}

/// Whom the policy `F` decides for at `cx`.
fn caller_of<F: AbilityFactory>(cx: &UnitContext<'_>) -> Caller {
    Caller {
        actor: cx.ambient::<F::Actor>().map(|actor| actor as _),
        scopes: cx.ambient::<GrantedScopes>(),
    }
}

/// This policy's `rules`, held for the rest of the unit beside what it holds already: rules it
/// holds change nothing, any other narrow it to what both allow.
fn hold<F: AbilityFactory>(
    cx: &mut UnitContext<'_>,
    rules: impl FnOnce(&UnitContext<'_>) -> Result<Ability, MalformedRuleError>,
) -> Result<(), Denial> {
    let policy = TypeId::of::<F>();
    let held = cx.ambient::<AmbientAbility>();
    let own = held.as_ref().and_then(|held| held.ability());
    let (Some(held), Some(ability)) = (&held, own) else {
        let own = Arc::new(rules(cx).map_err(misconfigured)?);
        let ability = within_given(held.as_deref(), own);
        let own = HeldPolicy {
            policy,
            caller: Some(caller_of::<F>(cx)),
        };
        cx.attach(AmbientAbility::holding(ability, vec![own]));
        return Ok(());
    };
    let narrowed = if held.holds(policy) {
        // A replay, whose principal may be another by now.
        Arc::clone(held).narrowed_to(&ability, Arc::new(rules(cx).map_err(misconfigured)?))
    } else {
        held.narrowed_by(&ability, policy, caller_of::<F>(cx), || rules(cx))
            .map_err(misconfigured)?
    };
    cx.__attach_shared(narrowed);
    Ok(())
}

/// Layer-System impl — bound after the authentication guard, on a host or in an
/// endpoint's `EndpointGuards`.
#[async_trait]
impl<F: AbilityFactory> Guard for AuthzGuard<F> {
    async fn check_http(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        let built = match self.actor(cx) {
            Some(built) => built,
            // `#[public]` or in band: no authenticated actor.
            None if matches!(cx.reflector().posture(), Posture::Public | Posture::InBand) => {
                self.visitor()
            }
            // Off a `#[public]` or in-band site, an actor is an earlier guard's
            // work: its absence is a wiring defect.
            None => return Err(MissingAmbientError::of::<F::Actor>().into()),
        };
        hold::<F>(cx, |_| built)
    }

    /// Read the ability the unit's request attached, holding this guard's policy
    /// too; a visitor's reaches no federation root field, which states no posture
    /// its grant could answer to. With none, a `#[public]` unit takes its actor's
    /// rules or the visitor's, as a `#[public]` route does; any other is refused,
    /// for what its request ran.
    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        let rules = |cx: &UnitContext<'_>| self.actor(cx).unwrap_or_else(|| self.visitor());
        let held = cx.ambient::<AmbientAbility>();
        if let Some((held, ability)) = held.and_then(|held| held.ability().map(|own| (held, own))) {
            if ability.is_visitor() && states_no_posture(cx) {
                return Err(anonymous_denial());
            }
            if held.holds_for(TypeId::of::<F>(), &caller_of::<F>(cx)) {
                return Ok(());
            }
            let visits = ability.is_visitor() || cx.reflector().posture() == Posture::Public;
            if !visits && cx.ambient::<F::Actor>().is_none() {
                return Err(anonymous_denial());
            }
            return hold::<F>(cx, rules);
        }
        if cx.reflector().posture() == Posture::Public {
            return hold::<F>(cx, rules);
        }
        let refused = Denial::unauthorized(match cx.edge() {
            _ if cx.ambient::<F::Actor>().is_some() => {
                "no ambient ability — the caller authenticated, and no ability guard ran at its request"
            }
            Some(Edge::Graphql) => {
                "no ambient ability — authentication did not run on the GraphQL operation"
            }
            Some(Edge::Ws) => "no ambient ability — WS connection did not authenticate",
            Some(Edge::Mcp) => "no ambient ability — the MCP operation did not authenticate",
            _ => "no ambient ability — the unit's request did not authenticate",
        });
        Err(refused.with_reason(reason::NO_AMBIENT_ABILITY))
    }

    fn phase(&self) -> GuardPhase {
        GuardPhase::Authorization
    }

    /// Its visitor branch decides a caller with none.
    fn expected_principal(&self) -> Option<PrincipalClaim> {
        Some(PrincipalClaim::of::<F::Actor>().or_visitor())
    }

    fn __may_read_meta(&self, _declared: &[MetaValue]) -> bool {
        false
    }

    fn __attaches_ability(&self) -> bool {
        true
    }

    /// At a carried unit, on a `#[public]` one alone: a gated unit reads what its
    /// request attached ([`check`](Guard::check)).
    fn __attaches_ability_to(&self, posture: Posture) -> bool {
        posture == Posture::Public
    }

    /// None: a request is refused here only for a wiring defect, a `500`. The
    /// `403` an ability earns is answered by what reads it — the route's class
    /// gate, the row its `bind` loads, its service.
    fn denial_statuses(&self, _public: bool) -> &'static [u16] {
        &[]
    }

    /// Every refusal is filed on `nest_rs::authz`.
    fn target(&self) -> &'static str {
        crate::TARGET
    }
}

/// `AuthzGuard` checks HTTP: [`check_http`](Guard::check_http) attaches the
/// caller's ability. Declared under every transport feature, since each one
/// runs it on an HTTP request: a `#[controller]` binds it, a `#[gateway]`
/// struct on its upgrade, `/graphql` and `/mcp` on theirs.
impl<F: AbilityFactory> nest_rs_guards::GuardFor<nest_rs_http::HttpView> for AuthzGuard<F> {}

/// `AuthzGuard` checks GraphQL: [`check`](Guard::check) refuses a gated
/// operation no ability reaches. Declared so a resolver may bind it.
#[cfg(feature = "graphql")]
impl<F: AbilityFactory> nest_rs_guards::GuardFor<nest_rs_graphql::GraphqlView> for AuthzGuard<F> {}

/// And WebSocket messages, for the same reason: bound on a gateway or beside a
/// message, `check` refuses a gated one whose connection never authenticated.
#[cfg(feature = "ws")]
impl<F: AbilityFactory> nest_rs_guards::GuardFor<nest_rs_ws::WsView> for AuthzGuard<F> {}

/// And MCP operations: [`check`](Guard::check) refuses a gated operation no
/// ability reaches.
#[cfg(feature = "mcp")]
impl<F: AbilityFactory> nest_rs_guards::GuardFor<nest_rs_mcp::McpView> for AuthzGuard<F> {}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use nest_rs_core::__private::{
        HandlerDeclaration, MetaLevels, declare_handler, declare_unit, new_unit_context,
    };
    use nest_rs_core::operation_log::Kind;
    use nest_rs_core::{AmbientValue, Handler, UnitView, with_ambient};
    use nest_rs_http::__private::{attached, check_request};
    use nest_rs_http::Request;

    use super::*;
    use crate::__private::install_ability;
    use crate::{Ability, AbilityBuilder, Action};

    mod post {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "posts")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub published: bool,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    // `Post` points at `post::Entity`, so naming `comment::Entity` as the
    // related side trips the `Deny` sentinel `build` refuses.
    mod comment {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "comments")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub post_id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {
            #[sea_orm(
                belongs_to = "super::post::Entity",
                from = "Column::PostId",
                to = "super::post::Column::Id"
            )]
            Post,
        }

        impl ActiveModelBehavior for ActiveModel {}
    }

    /// The principal an authentication guard would have attached.
    #[derive(Clone)]
    struct Caller;

    impl AmbientValue for Caller {}

    struct NoRules;

    impl AbilityFactory for NoRules {
        type Actor = Caller;
        fn define(&self, _actor: &Caller, _builder: &mut AbilityBuilder) {}
    }

    fn guard() -> AuthzGuard<NoRules> {
        AuthzGuard {
            factory: Arc::new(NoRules),
        }
    }

    struct Routes;

    static PUBLIC_ROUTE: Handler = declare_handler::<Routes>(HandlerDeclaration {
        unit: nest_rs_http::unit::REQUEST,
        host_name: "Routes",
        method: "list",
        address: "/posts",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    static GATED_ROUTE: Handler = declare_handler::<Routes>(HandlerDeclaration {
        unit: nest_rs_http::unit::REQUEST,
        host_name: "Routes",
        method: "create",
        address: "/posts",
        posture: Posture::Gated,
        meta: MetaLevels::default,
    });

    /// Run `guard`'s HTTP entry on a request to `route`: the ability it
    /// attached, or its denial.
    async fn ability_on<F: AbilityFactory>(
        guard: &AuthzGuard<F>,
        route: &'static Handler,
    ) -> Result<Option<Arc<Ability>>, Denial> {
        let mut req = Request::builder().finish();
        check_request(route, [("AuthzGuard", guard as &dyn Guard)], &mut req).await?;
        Ok(attached::<AmbientAbility>(&req).and_then(|held| held.ability()))
    }

    #[tokio::test]
    async fn the_default_visitor_branch_grants_nothing() {
        let ability = ability_on(&guard(), &PUBLIC_ROUTE)
            .await
            .expect("a public route admits the anonymous caller")
            .expect("the guard attaches an ability");
        assert!(
            !ability.can_class(Action::Read, TypeId::of::<post::Entity>()),
            "the default `define_visitor` must grant nothing",
        );
    }

    #[tokio::test]
    async fn a_visitor_grant_reaches_the_request() {
        struct PublicReads;

        impl AbilityFactory for PublicReads {
            type Actor = Caller;
            fn define(&self, _actor: &Caller, _builder: &mut AbilityBuilder) {}
            fn define_visitor(&self, ability: &mut AbilityBuilder) {
                ability
                    .can(Action::Read, post::Entity)
                    .when(|p| p.eq(post::Column::Published, true));
            }
        }

        let guard = AuthzGuard {
            factory: Arc::new(PublicReads),
        };
        let ability = ability_on(&guard, &PUBLIC_ROUTE)
            .await
            .expect("a public route admits the anonymous caller")
            .expect("the guard attaches an ability");
        assert!(
            ability.can_class(Action::Read, TypeId::of::<post::Entity>()),
            "the visitor branch's grant must reach the request",
        );
        assert!(
            ability.is_visitor(),
            "the ability must carry that no principal backs it — the GraphQL gate \
             reads this to keep a visitor grant out of an `#[authorize]` operation",
        );
    }

    #[tokio::test]
    async fn an_authenticated_ability_is_not_a_visitors() {
        let ability = with_ambient(Arc::new(Caller), ability_on(&guard(), &GATED_ROUTE))
            .await
            .expect("an authenticated actor builds an ability")
            .expect("the guard attaches an ability");
        assert!(
            !ability.is_visitor(),
            "an actor-backed ability is never the visitor's",
        );
    }

    #[tokio::test]
    async fn a_gated_route_with_no_actor_is_a_wiring_500() {
        let Err(denial) = ability_on(&guard(), &GATED_ROUTE).await else {
            panic!("no authentication guard ran, so the route is refused");
        };
        assert_eq!(denial.http_status(), 500);
    }

    /// Its one refusal of a request is that wiring `500`, which no guard
    /// declares; a `403` is answered by what reads the ability it attaches.
    #[test]
    fn it_declares_no_status_of_its_own_on_any_route() {
        assert!(guard().denial_statuses(true).is_empty());
        assert!(guard().denial_statuses(false).is_empty());
    }

    #[tokio::test]
    async fn a_malformed_visitor_rule_denies_instead_of_degrading() {
        struct MalformedVisitor;

        impl AbilityFactory for MalformedVisitor {
            type Actor = Caller;
            fn define(&self, _actor: &Caller, _builder: &mut AbilityBuilder) {}
            fn define_visitor(&self, ability: &mut AbilityBuilder) {
                ability.can(Action::Read, comment::Entity).when(|p| {
                    p.related::<comment::Entity, _>(comment::Relation::Post, |c| {
                        c.eq(comment::Column::Id, 1)
                    })
                });
            }
        }

        let mut req = Request::builder().finish();
        let guard = AuthzGuard {
            factory: Arc::new(MalformedVisitor),
        };
        let denial = check_request(
            &PUBLIC_ROUTE,
            [("AuthzGuard", &guard as &dyn Guard)],
            &mut req,
        )
        .await
        .expect_err("a malformed visitor rule must deny");
        assert_eq!(denial.http_status(), 500);
        assert!(
            attached::<AmbientAbility>(&req).is_none(),
            "a denied request must carry no ability at all",
        );
    }

    /// The rules the guard's `check` attached on the unit `handler` declares.
    async fn checked(handler: &'static Handler) -> Result<Arc<Ability>, Denial> {
        let mut view = Message;
        let mut cx = new_unit_context(handler, &mut view, None, None);
        guard().check(&mut cx).await?;
        Ok(crate::context::carried(&cx).expect("the guard attaches an ability"))
    }

    #[tokio::test]
    async fn a_public_unit_with_an_actor_ahead_takes_the_actors_rules() {
        let ability = with_ambient(Arc::new(Caller), checked(&PUBLIC_MESSAGE))
            .await
            .expect("a public unit admits its caller");
        assert!(
            !ability.is_visitor(),
            "a caller a guard identified takes its own rules, as on a route",
        );
    }

    #[tokio::test]
    async fn a_public_unit_with_no_actor_takes_the_visitors_rules() {
        let ability = checked(&PUBLIC_MESSAGE)
            .await
            .expect("a public unit admits a visitor");
        assert!(ability.is_visitor());
    }

    #[tokio::test]
    async fn a_gated_unit_with_an_actor_and_no_ability_names_the_ability_guard() {
        let Err(denial) = with_ambient(Arc::new(Caller), checked(&PING)).await else {
            panic!("nothing attached an ability at its request");
        };
        assert_eq!(denial.http_status(), 401);
        assert_eq!(denial.reason(), Some("no_ambient_ability"));
        assert!(
            denial.message().contains("ability guard"),
            "authentication ran, so the sentence names what did not: {}",
            denial.message(),
        );
    }

    struct Gateway;

    static PING: Handler = declare_handler::<Gateway>(HandlerDeclaration {
        unit: declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message"),
        host_name: "Gateway",
        method: "ping",
        address: "ping",
        posture: Posture::Gated,
        meta: MetaLevels::default,
    });

    struct Message;

    impl UnitView for Message {}

    static PUBLIC_MESSAGE: Handler = declare_handler::<Gateway>(HandlerDeclaration {
        unit: declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message"),
        host_name: "Gateway",
        method: "open",
        address: "open",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    // A message whose upgrade attached no ability carries none: the
    // per-message guard must deny.
    #[tokio::test]
    async fn ws_message_without_ambient_ability_is_denied() {
        let mut view = Message;
        let mut cx = new_unit_context(&PING, &mut view, None, None);
        let guard = guard();
        let denial = guard
            .check(&mut cx)
            .await
            .expect_err("missing ambient ability must deny");
        assert_eq!(denial.http_status(), 401);
        assert_eq!(denial.reason(), Some("no_ambient_ability"));
        assert_eq!(
            guard.target(),
            crate::TARGET,
            "the edge files it on the authorization target"
        );
    }

    #[tokio::test]
    async fn ws_message_with_ambient_ability_passes() {
        let ability: Arc<Ability> =
            Arc::new(AbilityBuilder::new().build().expect("empty ability builds"));
        install_ability(ability, async {
            let mut view = Message;
            let mut cx = new_unit_context(&PING, &mut view, None, None);
            guard()
                .check(&mut cx)
                .await
                .expect("seeded ability admits the message");
        })
        .await;
    }

    /// A nested field below a unit that signed its caller in on its own: the ability crossed
    /// with the answer, the principal did not, and no other one is named.
    #[tokio::test]
    async fn a_unit_naming_no_principal_runs_under_the_rules_its_policy_already_gave() {
        let signed_in = HeldPolicy {
            policy: TypeId::of::<NoRules>(),
            caller: Some(super::Caller {
                actor: Some(Arc::new(Caller)),
                scopes: None,
            }),
        };
        let held = AmbientAbility::holding(rules_of(&Wide), vec![signed_in]);
        with_ambient(Arc::new(held), checked(&PING))
            .await
            .expect("the rules are its caller's already");
    }

    struct Handle;

    impl nest_rs_database::Executor for Handle {
        fn holds(&self) -> nest_rs_database::Holds<'_> {
            nest_rs_database::Holds::Pool(self)
        }
    }

    impl nest_rs_database::HeldPool for Handle {
        fn transaction(&self) -> Arc<dyn nest_rs_database::AtomicBlock> {
            unreachable!("no test opens a block on this handle")
        }

        fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
            None
        }
    }

    /// Reads every post.
    struct Wide;

    impl AbilityFactory for Wide {
        type Actor = Caller;
        fn define(&self, _actor: &Caller, builder: &mut AbilityBuilder) {
            builder.can(Action::Read, post::Entity);
        }
    }

    /// Reads the published posts.
    struct Published;

    impl AbilityFactory for Published {
        type Actor = Caller;
        fn define(&self, _actor: &Caller, builder: &mut AbilityBuilder) {
            builder
                .can(Action::Read, post::Entity)
                .when(|p| p.eq(post::Column::Published, true));
        }
    }

    fn rules_of(factory: &impl AbilityFactory<Actor = Caller>) -> Arc<Ability> {
        let mut builder = AbilityBuilder::new();
        factory.define(&Caller, &mut builder);
        Arc::new(builder.build().expect("a valid rule set"))
    }

    #[tokio::test]
    async fn an_ability_holds_every_set_of_rules_given_around_its_guard() {
        let wide = AuthzGuard {
            factory: Arc::new(Wide),
        };
        let mut first = AbilityBuilder::new();
        first
            .can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::Id, 1));
        let first = Arc::new(first.build().expect("a valid rule set"));

        let attached = crate::with_ability(
            rules_of(&Published),
            crate::with_ability(
                first,
                with_ambient(Arc::new(Caller), ability_on(&wide, &GATED_ROUTE)),
            ),
        )
        .await
        .expect("an authenticated actor builds an ability")
        .expect("the guard attaches an ability");
        let reads = [(1, true), (1, false), (2, true)].map(|(id, published)| {
            attached.can::<post::Entity>(Action::Read, &post::Model { id, published })
        });
        assert_eq!(reads, [true, false, false]);
    }

    /// Its job named no policy, which reads as holding every one: its capture holds the
    /// running unit's no less, whether it already keeps to their rules or is narrowed to them.
    #[tokio::test]
    async fn a_job_s_capture_re_entered_in_a_request_leaves_its_host_s_policy_on() {
        use nest_rs_core::{Continuation, RequestContinuation};
        use nest_rs_database::__private::{with_job_executor, with_request_executor};

        let mut first = AbilityBuilder::new();
        first
            .can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::Id, 1));
        let first = Arc::new(first.build().expect("a valid rule set"));

        for given in [rules_of(&Wide), first] {
            let captured = with_job_executor(
                Arc::new(Handle),
                with_ambient(
                    Arc::new(Caller),
                    crate::with_ability(given, async {
                        RequestContinuation::capture(Continuation::Commit)
                    }),
                ),
            )
            .await
            .expect("a unit runs");

            let requested = AmbientAbility::under(rules_of(&Wide), vec![TypeId::of::<Wide>()]);
            let read = with_request_executor(
                Arc::new(Handle),
                with_ambient(
                    Arc::new(requested),
                    captured.scope(async {
                        let mut view = Message;
                        let mut cx = new_unit_context(&PING, &mut view, None, None);
                        AuthzGuard {
                            factory: Arc::new(Published),
                        }
                        .check(&mut cx)
                        .await
                        .expect("its caller is identified");
                        let held = crate::context::carried(&cx).expect("an ability is held");
                        format!("{:?}", held.condition_for::<post::Entity>(Action::Read))
                    }),
                ),
            )
            .await;
            assert!(read.contains("published"), "{read}");
        }
    }
}
