//! Mirror tests for `src/guard.rs`; each file covers one of the guard's four
//! entries and is gated on the feature that compiles it, `narrowed.rs` a unit under several
//! policies, `entity.rs` the loaders of an entity its enclosing unit narrowed, `item.rs` what each item of
//! a list reads under rules a body gives it.

#[cfg(feature = "graphql")]
mod entity;
#[cfg(feature = "graphql")]
mod graphql;
#[cfg(feature = "http")]
mod http;
#[cfg(feature = "graphql")]
mod item;
#[cfg(feature = "mcp")]
mod mcp;
#[cfg(feature = "graphql")]
mod narrowed;
#[cfg(feature = "ws")]
mod ws;

/// Rules reading the first gear alone.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
fn first_gear() -> std::sync::Arc<nest_rs_authz::Ability> {
    let mut rules = nest_rs_authz::AbilityBuilder::new();
    rules
        .can(nest_rs_authz::Action::Read, crate::widget::Entity)
        .when(|p| p.eq(crate::widget::Column::Id, 1));
    std::sync::Arc::new(rules.build().expect("one grant builds"))
}

/// Narrows every unit to the first gear, around its guards.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::interceptor(stage = unit)]
#[derive(Default, nest_rs_core::Layer)]
struct FirstGear;

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::async_trait]
impl nest_rs_core::Interceptor for FirstGear {
    async fn intercept(
        &self,
        cx: &mut nest_rs_core::UnitContext<'_>,
        next: nest_rs_core::Next<'_>,
    ) -> nest_rs_core::Outcome {
        nest_rs_authz::with_ability(first_gear(), next.run(cx)).await
    }
}

/// Narrows every HTTP request to the first gear, around its guards: a gateway's upgrade, a
/// `/graphql` request and an `/mcp` one, whose units are handed the rules.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::interceptor(stage = unit, view = nest_rs_http::HttpView)]
#[derive(Default, nest_rs_core::Layer)]
struct FirstGearHttp;

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::async_trait]
impl nest_rs_core::Interceptor<nest_rs_http::HttpView> for FirstGearHttp {
    async fn intercept(
        &self,
        cx: &mut nest_rs_core::UnitContext<'_, nest_rs_http::HttpView>,
        next: nest_rs_core::Next<'_>,
    ) -> nest_rs_core::Outcome {
        nest_rs_authz::with_ability(first_gear(), next.run(cx)).await
    }
}

/// Every gear, to a visitor.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::injectable]
#[derive(Default)]
struct OpenRules;

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
impl nest_rs_authz::AbilityFactory for OpenRules {
    type Actor = Reader;

    fn define(&self, _reader: &Reader, _ability: &mut nest_rs_authz::AbilityBuilder) {}

    fn define_visitor(&self, ability: &mut nest_rs_authz::AbilityBuilder) {
        ability.can(nest_rs_authz::Action::Read, crate::widget::Entity);
    }
}

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
type OpenGuard = nest_rs_authz::AuthzGuard<OpenRules>;

/// The rules the running unit reads under, in words a test asserts on: whose
/// they are, and whether they hold the one grant only a visitor's fixture writes.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
fn rules_read() -> String {
    let ability = nest_rs_authz::current_ability().expect("the guard attached an ability");
    let who = if ability.is_visitor() {
        "visitor"
    } else {
        "caller"
    };
    let delete = ability.can_class(
        nest_rs_authz::Action::Delete,
        std::any::TypeId::of::<crate::widget::Entity>(),
    );
    format!("{who} may {}", if delete { "delete" } else { "not delete" })
}

/// A gated unit whose ability guard sits at the unit alone, none at its request,
/// names its site, the code every call would answer and where to bind the guard.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
fn assert_refused_at_the_request(boot: nest_rs_core::anyhow::Result<impl Sized>, site: &str) {
    let Err(refused) = boot else {
        panic!("{site}: every call would answer `401`, so the boot refuses it");
    };
    let refused = format!("{refused:#}");
    assert!(refused.contains(site), "{refused}");
    assert!(refused.contains("`401`"), "{refused}");
    assert!(refused.contains("at its request"), "{refused}");
    assert!(refused.contains("AuthzGuard"), "{refused}");
}

/// A widget, judged where the running unit builds it.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
fn gear() -> crate::widget::Widget {
    crate::widget::Widget::from(&crate::widget::Model {
        id: 1,
        name: "gear".into(),
        secret: "s".into(),
    })
}

/// The gears the running unit may read, two in all, as a filtered query answers them.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
fn gears() -> Vec<crate::widget::Widget> {
    let ability = nest_rs_authz::current_ability().expect("the guard attached an ability");
    [1, 2]
        .map(|id| crate::widget::Model {
            id,
            name: "gear".into(),
            secret: "s".into(),
        })
        .iter()
        .filter(|gear| ability.can::<crate::widget::Entity>(nest_rs_authz::Action::Read, gear))
        .map(crate::widget::Widget::from)
        .collect()
}

/// Who reads: the gear of its own id alone.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[derive(Clone)]
struct Reader(i32);

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
impl nest_rs_core::AmbientValue for Reader {}

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::injectable]
#[derive(Default)]
struct ReaderRules;

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
impl nest_rs_authz::AbilityFactory for ReaderRules {
    type Actor = Reader;

    fn define(&self, reader: &Reader, ability: &mut nest_rs_authz::AbilityBuilder) {
        ability
            .can(nest_rs_authz::Action::Read, crate::widget::Entity)
            .when(|p| p.eq(crate::widget::Column::Id, reader.0));
    }
}

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
type ReaderGuard = nest_rs_authz::AuthzGuard<ReaderRules>;

/// Says the first reader calls, whatever unit it runs at.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::injectable]
#[derive(Default, nest_rs_core::Layer)]
struct SignedInGuard;

/// Says the second one does, past the guard that decided for the first.
#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::injectable]
#[derive(Default, nest_rs_core::Layer)]
struct ActsAsTwoGuard;

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::async_trait]
impl nest_rs_guards::Guard for SignedInGuard {
    fn phase(&self) -> nest_rs_guards::GuardPhase {
        nest_rs_guards::GuardPhase::Authentication
    }

    fn produced_principal(&self) -> Option<nest_rs_guards::PrincipalClaim> {
        Some(nest_rs_guards::PrincipalClaim::of::<Reader>())
    }

    async fn check(
        &self,
        cx: &mut nest_rs_core::UnitContext<'_>,
    ) -> Result<(), nest_rs_guards::Denial> {
        nest_rs_core::__private::set_actor_id("1");
        cx.attach(Reader(1));
        Ok(())
    }
}

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
#[nest_rs_core::async_trait]
impl nest_rs_guards::Guard for ActsAsTwoGuard {
    fn produced_principal(&self) -> Option<nest_rs_guards::PrincipalClaim> {
        Some(nest_rs_guards::PrincipalClaim::of::<Reader>())
    }

    async fn check(
        &self,
        cx: &mut nest_rs_core::UnitContext<'_>,
    ) -> Result<(), nest_rs_guards::Denial> {
        cx.attach(Reader(2));
        Ok(())
    }
}

#[cfg(any(feature = "graphql", feature = "mcp", feature = "ws"))]
impl nest_rs_guards::GuardFor<nest_rs_http::HttpView> for SignedInGuard {}

#[cfg(feature = "graphql")]
impl nest_rs_guards::GuardFor<nest_rs_graphql::GraphqlView> for ActsAsTwoGuard {}

#[cfg(feature = "ws")]
impl nest_rs_guards::GuardFor<nest_rs_ws::WsView> for ActsAsTwoGuard {}

#[cfg(feature = "mcp")]
impl nest_rs_guards::GuardFor<nest_rs_mcp::McpView> for ActsAsTwoGuard {}
