//! An `#[entity]` stands inside `_entities`, a unit of its own the app's pools narrow first: its
//! loaders read under what its body reads under, though the entity adds nothing to that unit.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use nest_rs_authz::{
    Ability, AbilityBuilder, AbilityFactory, Action, AuthzGuard, Read, current_ability,
    with_ability,
};
use nest_rs_core::{
    GlobalInterceptors, Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable,
    interceptor, module,
};
use nest_rs_graphql::async_graphql::SimpleObject;
use nest_rs_graphql::{
    DataLoader, GraphqlConfig, GraphqlModule, GraphqlView, dataloader, operations, resolver,
};
use nest_rs_guards::GlobalGuards;
use nest_rs_http::EndpointGuards;
use nest_rs_testing::TestApp;
use serde_json::{Value, json};

use super::narrowed::{IdentifiesReader, Reader};
use crate::graphql::query;
use crate::widget;

/// Reads every widget.
#[injectable]
#[derive(Default)]
struct WideRules;

impl AbilityFactory for WideRules {
    type Actor = Reader;

    fn define(&self, _reader: &Reader, ability: &mut AbilityBuilder) {
        ability.can(Action::Read, widget::Entity);
    }
}

type WideGuard = AuthzGuard<WideRules>;

/// Reads the first widget alone.
#[injectable]
#[derive(Default)]
struct OneRules;

impl AbilityFactory for OneRules {
    type Actor = Reader;

    fn define(&self, _reader: &Reader, ability: &mut AbilityBuilder) {
        ability
            .can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::Id, 1));
    }
}

type OneGuard = AuthzGuard<OneRules>;

/// Rules reading the widget `id` alone, built anew.
fn only(id: i32) -> Arc<Ability> {
    let mut rules = AbilityBuilder::new();
    rules
        .can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::Id, id));
    Arc::new(rules.build().expect("one grant builds"))
}

/// Holds what it runs around to the first widget.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct TenantOne;

#[async_trait]
impl Interceptor for TenantOne {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        with_ability(only(1), next.run(cx)).await
    }
}

/// The widget [`TenantEach`] holds the next root to.
static NEXT: AtomicI32 = AtomicI32::new(1);

/// Holds each root to a widget of its own, and leaves what nests in it there.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct TenantEach;

#[async_trait]
impl Interceptor for TenantEach {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        // The request's own unit, whose guards have not run, holds no rules to narrow.
        if current_ability().is_none() || readable().len() == 1 {
            return next.run(cx).await;
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        with_ability(only(id), next.run(cx)).await
    }
}

/// Which of three widgets the running unit, or a batch, may read.
fn readable() -> Vec<i32> {
    let ability = current_ability().expect("the request attached an ability");
    (1..=3)
        .filter(|&id| {
            let widget = widget::Model {
                id,
                name: "gear".into(),
                secret: "s".into(),
            };
            ability.can::<widget::Entity>(Action::Read, &widget)
        })
        .collect()
}

#[injectable]
#[derive(Default)]
struct Widgets;

#[dataloader]
impl Widgets {
    async fn by_shelf(&self, keys: &[i32]) -> HashMap<i32, Vec<i32>> {
        keys.iter().map(|&shelf| (shelf, readable())).collect()
    }
}

async fn loaded(widgets: &DataLoader<WidgetsByShelf>, shelf: i32) -> Vec<i32> {
    let Ok(read) = widgets.load_one(shelf).await;
    read.expect("every shelf answers")
}

/// What its body read, and what its loader did.
#[derive(SimpleObject)]
#[graphql(complex)]
struct Shelf {
    id: i32,
    read: Vec<i32>,
    loaded: Vec<i32>,
}

#[resolver]
struct ShelvesResolver;

#[operations]
impl ShelvesResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn shelf(&self, id: i32, widgets: &DataLoader<WidgetsByShelf>) -> Shelf {
        Shelf {
            id,
            read: readable(),
            loaded: loaded(widgets, id).await,
        }
    }

    #[entity]
    #[authorize(Read, widget::Entity)]
    async fn shelf_by_id(&self, id: i32, widgets: &DataLoader<WidgetsByShelf>) -> Shelf {
        Shelf {
            id,
            read: readable(),
            loaded: loaded(widgets, id).await,
        }
    }

    #[field_resolver]
    async fn below(&self, parent: &Shelf, widgets: &DataLoader<WidgetsByShelf>) -> Vec<i32> {
        loaded(widgets, parent.id).await
    }

    #[field_resolver]
    #[use_interceptors(TenantOne)]
    async fn tenant_below(&self, parent: &Shelf, widgets: &DataLoader<WidgetsByShelf>) -> Vec<i32> {
        loaded(widgets, parent.id).await
    }
}

/// The app's pool narrows each unit by an interceptor.
#[module(
    imports = [
        GraphqlModule::for_root(GraphqlConfig { federation: true, ..GraphqlConfig::default() }),
    ],
    providers = [
        WideRules,
        WideGuard,
        IdentifiesReader,
        EndpointGuards<GraphqlView, (IdentifiesReader, WideGuard)>,
        GlobalInterceptors<(TenantOne,)>,
        Widgets,
        ShelvesResolver,
    ],
)]
struct TenantPoolModule;

/// The app's pool narrows each root by rules of its own.
#[module(
    imports = [
        GraphqlModule::for_root(GraphqlConfig { federation: true, ..GraphqlConfig::default() }),
    ],
    providers = [
        WideRules,
        WideGuard,
        IdentifiesReader,
        EndpointGuards<GraphqlView, (IdentifiesReader, WideGuard)>,
        GlobalInterceptors<(TenantEach,)>,
        TenantOne,
        Widgets,
        ShelvesResolver,
    ],
)]
struct TenantEachPoolModule;

/// The app's pool narrows each unit by another policy.
#[module(
    imports = [
        GraphqlModule::for_root(GraphqlConfig { federation: true, ..GraphqlConfig::default() }),
    ],
    providers = [
        WideRules,
        WideGuard,
        OneRules,
        OneGuard,
        IdentifiesReader,
        GlobalGuards<(IdentifiesReader, OneGuard)>,
        EndpointGuards<GraphqlView, (WideGuard,)>,
        TenantOne,
        Widgets,
        ShelvesResolver,
    ],
)]
struct PolicyPoolModule;

/// `fields` of a shelf read as `expected` under a root query, and under an entity, each an
/// operation of its own: in one, the root's keys would open the batch the entity's join.
async fn assert_a_shelf_reads(app: &TestApp, fields: &str, expected: Value) {
    let root = format!("{{ shelf(id: 1) {{ {fields} }} }}");
    assert_eq!(
        query(app, "reader", &root).await,
        json!({ "data": { "shelf": expected } }),
    );
    let entity = format!(
        r#"{{ _entities(representations: [{{ __typename: "Shelf", id: 2 }}]) {{
            ... on Shelf {{ {fields} }}
        }} }}"#
    );
    assert_eq!(
        query(app, "reader", &entity).await,
        json!({ "data": { "_entities": [expected] } }),
    );
}

#[tokio::test]
async fn an_entity_s_loader_reads_under_what_an_app_wide_interceptor_narrowed_it_to() {
    let app = TestApp::for_module::<TenantPoolModule>()
        .await
        .expect("an app-wide interceptor boots");
    let one = json!({ "read": [1], "loaded": [1] });
    assert_a_shelf_reads(&app, "read loaded", one).await;
}

#[tokio::test]
async fn an_entity_s_loader_reads_under_the_policy_the_app_s_pool_adds() {
    let app = TestApp::for_module::<PolicyPoolModule>()
        .await
        .expect("a pool of another policy boots");
    let one = json!({ "read": [1], "loaded": [1] });
    assert_a_shelf_reads(&app, "read loaded", one).await;
}

/// Whether the nested field narrows by rules already held, or by none.
#[tokio::test]
async fn a_loader_a_field_below_an_entity_reads_keeps_what_narrowed_the_entity() {
    let app = TestApp::for_module::<TenantPoolModule>()
        .await
        .expect("an app-wide interceptor boots");
    let one = json!({ "below": [1], "tenantBelow": [1] });
    assert_a_shelf_reads(&app, "below tenantBelow", one).await;
}

/// Neither adds anything to the `_entities` it stands in, and the two differ there.
#[tokio::test]
async fn entities_narrowed_apart_in_one_operation_share_no_batch() {
    let app = TestApp::for_module::<TenantEachPoolModule>()
        .await
        .expect("an app-wide interceptor boots");
    let body = query(
        &app,
        "reader",
        r#"{
            a: _entities(representations: [{ __typename: "Shelf", id: 1 }]) {
                ... on Shelf { read loaded }
            }
            b: _entities(representations: [{ __typename: "Shelf", id: 2 }]) {
                ... on Shelf { read loaded }
            }
        }"#,
    )
    .await;
    let [a, b] = ["a", "b"].map(|alias| &body["data"][alias][0]);
    assert_ne!(a["read"], b["read"], "{body}");
    for shelf in [a, b] {
        assert_eq!(shelf["loaded"], shelf["read"], "{body}");
    }
}
