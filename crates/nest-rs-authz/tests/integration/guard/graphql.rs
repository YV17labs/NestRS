//! `AuthzGuard`'s unit entry on a GraphQL operation (`src/guard.rs`), through the
//! real decorators: bound at the resolver alone, with nothing at the `/graphql`
//! request, a `#[public]` operation reads the visitor's rules, and a gated one or a
//! field resolver refuses the boot; a visitor's ability reaches no federation root
//! field.

use std::collections::HashMap;

use nest_rs_authz::{AbilityBuilder, AbilityFactory, Action, Delete, Read};
use nest_rs_core::{AmbientValue, Layer, UnitContext, async_trait, injectable, module};
use nest_rs_graphql::async_graphql::{Result as GqlResult, SimpleObject};
use nest_rs_graphql::{
    DataLoader, GraphqlConfig, GraphqlModule, GraphqlView, dataloader, operations, resolver,
};
use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor, GuardPhase, PrincipalClaim};
use nest_rs_http::{EndpointGuards, HttpView};
use nest_rs_testing::TestApp;
use serde_json::json;

use super::{
    ActsAsTwoGuard, ReaderGuard, ReaderRules, SignedInGuard, assert_refused_at_the_request, gear,
    gears, rules_read,
};
use crate::graphql::query;
use crate::widget::{self, Widget};

#[derive(Clone)]
struct Actor;

impl AmbientValue for Actor {}

#[injectable]
#[derive(Default)]
struct Rules;

impl AbilityFactory for Rules {
    type Actor = Actor;

    fn define(&self, _actor: &Self::Actor, ability: &mut AbilityBuilder) {
        ability.can(Action::Read, widget::Entity);
    }

    fn define_visitor(&self, ability: &mut AbilityBuilder) {
        ability.can(Action::Delete, widget::Entity);
    }
}

type AuthzGuard = nest_rs_authz::AuthzGuard<Rules>;

#[resolver]
#[use_guards(AuthzGuard)]
struct VisitorResolver;

#[operations]
impl VisitorResolver {
    #[query]
    #[public(Delete, widget::Entity)]
    async fn open(&self) -> GqlResult<String> {
        Ok(rules_read())
    }

    #[query]
    #[public(Read, widget::Entity)]
    async fn readable(&self) -> GqlResult<String> {
        Ok(rules_read())
    }
}

#[module(imports = [GraphqlModule], providers = [Rules, AuthzGuard, VisitorResolver])]
struct VisitorModule;

#[tokio::test]
async fn a_public_operation_under_its_resolvers_ability_guard_reads_the_visitors_rules() {
    let app = TestApp::for_module::<VisitorModule>()
        .await
        .expect("the resolver boots");

    let open = query(&app, "", "{ open }").await;
    assert_eq!(open["data"]["open"], "visitor may delete", "{open}");
}

#[resolver]
#[use_guards(AuthzGuard)]
struct GatedAtTheUnitResolver;

#[operations]
impl GatedAtTheUnitResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn gated_at_the_unit(&self) -> GqlResult<String> {
        Ok("reached".to_owned())
    }
}

#[module(imports = [GraphqlModule], providers = [Rules, AuthzGuard, GatedAtTheUnitResolver])]
struct GatedAtTheUnitModule;

/// The guard builds an ability at a `#[public]` unit alone: a gated one reads what its
/// request attached, so with nothing attaching it there every call would answer `401`.
#[tokio::test]
async fn a_gated_operation_whose_ability_guard_sits_at_the_unit_alone_refuses_the_boot() {
    assert_refused_at_the_request(
        TestApp::for_module::<GatedAtTheUnitModule>().await,
        "query gated_at_the_unit",
    );
}

#[derive(nest_rs_graphql::async_graphql::SimpleObject)]
#[graphql(complex)]
struct GuardShelf {
    id: i32,
}

#[resolver]
#[use_guards(AuthzGuard)]
struct GuardShelfResolver;

#[operations]
impl GuardShelfResolver {
    #[query]
    #[public(Delete, widget::Entity)]
    async fn guard_shelves(&self) -> GqlResult<Vec<GuardShelf>> {
        Ok(vec![GuardShelf { id: 1 }])
    }

    #[field_resolver]
    async fn label(&self, parent: &GuardShelf) -> String {
        format!("shelf {}", parent.id)
    }
}

#[module(imports = [GraphqlModule], providers = [Rules, AuthzGuard, GuardShelfResolver])]
struct FieldAtTheUnitModule;

/// A field resolver runs its resolver's guards and states no posture: the ability guard
/// there reads what the `/graphql` request attached, never what its root field built, so
/// with nothing attaching it at the request every call would answer `401`.
#[tokio::test]
async fn a_field_resolver_whose_ability_guard_sits_at_the_unit_alone_refuses_the_boot() {
    assert_refused_at_the_request(
        TestApp::for_module::<FieldAtTheUnitModule>().await,
        "GuardShelfResolver.label",
    );
}

#[module(
    imports = [GraphqlModule],
    providers = [
        Rules,
        AuthzGuard,
        EndpointGuards<GraphqlView, (AuthzGuard,)>,
        GuardShelfResolver,
    ],
)]
struct FieldAttachedAtTheRequestModule;

#[tokio::test]
async fn a_field_resolver_reads_the_ability_its_request_attached() {
    let app = TestApp::for_module::<FieldAttachedAtTheRequestModule>()
        .await
        .expect("the request attaches the ability the field reads");

    let shelves = query(&app, "", "{ guardShelves { id label } }").await;
    assert_eq!(
        shelves["data"]["guardShelves"][0]["label"], "shelf 1",
        "{shelves}"
    );
}

/// Identifies a caller at the `/graphql` request, as an authentication guard does,
/// and attaches no ability.
#[injectable]
#[derive(Default, Layer)]
struct IdentifiesAtTheRequest;

#[async_trait]
impl Guard for IdentifiesAtTheRequest {
    fn phase(&self) -> GuardPhase {
        GuardPhase::Authentication
    }

    fn produced_principal(&self) -> Option<PrincipalClaim> {
        Some(PrincipalClaim::of::<Actor>())
    }

    async fn check_http(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        if HttpView::of(cx)?.request().header("x-role").is_some() {
            cx.attach(Actor);
        }
        Ok(())
    }

    async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<HttpView> for IdentifiesAtTheRequest {}

#[module(
    imports = [GraphqlModule],
    providers = [
        Rules,
        AuthzGuard,
        IdentifiesAtTheRequest,
        EndpointGuards<GraphqlView, (IdentifiesAtTheRequest,)>,
        VisitorResolver,
    ],
)]
struct IdentifiedModule;

#[tokio::test]
async fn a_public_operation_under_its_resolvers_ability_guard_reads_its_actors_rules() {
    let app = TestApp::for_module::<IdentifiedModule>()
        .await
        .expect("the resolver boots");

    let readable = query(&app, "reader", "{ readable }").await;
    assert_eq!(
        readable["data"]["readable"], "caller may not delete",
        "{readable}"
    );

    let refused = query(&app, "", "{ readable }").await;
    assert_eq!(
        refused["errors"][0]["extensions"]["code"], "FORBIDDEN",
        "a visitor has no such grant: {refused}",
    );
}

#[module(
    imports = [GraphqlModule],
    providers = [
        Rules,
        AuthzGuard,
        IdentifiesAtTheRequest,
        EndpointGuards<GraphqlView, (IdentifiesAtTheRequest,)>,
        GatedAtTheUnitResolver,
    ],
)]
struct IdentifiedGatedModule;

/// Authentication at the request changes nothing: the ability is what the gated
/// operation reads there.
#[tokio::test]
async fn a_gated_operation_identified_at_its_request_and_authorized_at_the_unit_refuses_the_boot() {
    assert_refused_at_the_request(
        TestApp::for_module::<IdentifiedGatedModule>().await,
        "query gated_at_the_unit",
    );
}

/// Reads a widget, and withholds its name.
#[injectable]
#[derive(Default)]
struct UnnamedRules;

impl AbilityFactory for UnnamedRules {
    type Actor = Actor;

    fn define(&self, _actor: &Self::Actor, ability: &mut AbilityBuilder) {
        ability
            .can(Action::Read, widget::Entity)
            .fields([widget::Column::Id]);
    }
}

type UnnamedGuard = nest_rs_authz::AuthzGuard<UnnamedRules>;

/// Answers a widget by its id, as a relation's loader does.
#[injectable]
#[derive(Default)]
struct Gears;

#[dataloader]
impl Gears {
    async fn by_id(&self, keys: &[i32]) -> HashMap<i32, Widget> {
        keys.iter().map(|&id| (id, gear())).collect()
    }
}

#[derive(SimpleObject)]
#[graphql(complex)]
struct Drawer {
    id: i32,
}

#[resolver]
struct DrawersResolver;

#[operations]
impl DrawersResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn drawer(&self) -> Drawer {
        Drawer { id: 1 }
    }

    #[query]
    #[authorize(Read, widget::Entity)]
    async fn whole(&self, gears: &DataLoader<GearsById>) -> Option<Widget> {
        let Ok(gear) = gears.load_one(1).await;
        gear
    }
}

#[resolver]
#[use_guards(UnnamedGuard)]
struct UnnamedResolver;

#[operations]
impl UnnamedResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn unnamed_gear(&self, gears: &DataLoader<GearsById>) -> Option<Widget> {
        let Ok(gear) = gears.load_one(1).await;
        gear
    }

    #[field_resolver]
    async fn unnamed(&self, parent: &Drawer, gears: &DataLoader<GearsById>) -> Option<Widget> {
        let Ok(gear) = gears.load_one(parent.id).await;
        gear
    }
}

#[module(
    imports = [GraphqlModule],
    providers = [
        Rules,
        AuthzGuard,
        UnnamedRules,
        UnnamedGuard,
        IdentifiesAtTheRequest,
        EndpointGuards<GraphqlView, (IdentifiesAtTheRequest, AuthzGuard)>,
        Gears,
        DrawersResolver,
        UnnamedResolver,
    ],
)]
struct UnnamedModule;

/// Its endpoint's policy reads the name, and so does the resolver beside it: each field asks one
/// loader for one key, and reads the row a batch judged for it.
#[tokio::test]
async fn a_column_a_resolver_s_policy_withholds_is_withheld_whatever_its_request_ran() {
    let app = TestApp::for_module::<UnnamedModule>()
        .await
        .expect("a resolver binding its own policy boots");

    let answered = query(
        &app,
        "reader",
        "{ whole { name } a: unnamedGear { id name } b: unnamedGear { id name } \
         drawer { unnamed { id name } } }",
    )
    .await;
    let unnamed = json!({ "id": 1, "name": null });
    assert_eq!(
        answered,
        json!({ "data": {
            "whole": { "name": "gear" },
            "a": unnamed,
            "b": unnamed,
            "drawer": { "unnamed": unnamed },
        } }),
    );
}

#[module(
    imports = [GraphqlModule::for_root(GraphqlConfig {
        federation: true,
        ..GraphqlConfig::default()
    })],
    providers = [Rules, AuthzGuard, GlobalGuards<(AuthzGuard,)>],
)]
struct PooledSubgraphApp;

/// No guard of this pool identifies anyone, so a visitor's ability is all that
/// reaches `_service`, whose field states no posture for its grant to answer to.
#[tokio::test]
async fn a_visitors_ability_reaches_no_federation_root_field() {
    let app = TestApp::for_module::<PooledSubgraphApp>()
        .await
        .expect("a subgraph under a pooled ability guard boots");

    let sdl = query(&app, "", "{ _service { sdl } }").await;
    assert!(sdl["data"]["_service"].is_null(), "{sdl}");
    assert_eq!(
        sdl["errors"][0]["extensions"]["code"], "UNAUTHENTICATED",
        "{sdl}",
    );
}

#[resolver]
struct ReplayedResolver;

#[operations]
impl ReplayedResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn own_gears(&self) -> GqlResult<Vec<Widget>> {
        Ok(gears())
    }

    #[query]
    #[authorize(Read, widget::Entity)]
    #[use_guards(ActsAsTwoGuard)]
    #[force_guards(ReaderGuard)]
    async fn replayed_gears(&self) -> GqlResult<Vec<Widget>> {
        Ok(gears())
    }
}

#[module(
    imports = [GraphqlModule],
    providers = [
        ReaderRules,
        SignedInGuard,
        ActsAsTwoGuard,
        ReaderGuard,
        EndpointGuards<GraphqlView, (SignedInGuard, ReaderGuard)>,
        ReplayedResolver,
    ],
)]
struct ReplayedModule;

/// As at a route: the reader the operation names reads nothing the request's may.
#[tokio::test]
async fn a_guard_replayed_at_an_operation_under_another_principal_holds_the_rules_of_both() {
    let app = TestApp::for_module::<ReplayedModule>()
        .await
        .expect("an operation replaying its ability guard boots");

    let answer = query(&app, "", "{ ownGears { id } replayedGears { id } }").await;
    assert_eq!(
        answer["data"],
        json!({ "ownGears": [{ "id": 1 }], "replayedGears": [] }),
        "{answer}",
    );
}
