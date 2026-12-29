//! What each item of a list reads where one interceptor gives them all the same rules: a loader
//! asked for one item's key answers under that item's own.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use nest_rs_authz::{
    Ability, AbilityBuilder, AbilityFactory, AbilityGuard, Action, Read, current_ability,
    with_ability,
};
use nest_rs_core::{
    Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable, interceptor, module,
};
use nest_rs_graphql::async_graphql::SimpleObject;
use nest_rs_graphql::async_graphql::dataloader::DataLoader;
use nest_rs_graphql::{GraphqlModule, GraphqlView, dataloader, operations, resolver};
use nest_rs_http::EndpointGuards;
use nest_rs_testing::TestApp;
use serde_json::json;

use super::narrowed::{IdentifiesReader, Reader};
use crate::graphql::query;
use crate::widget;

/// Rules reading the widgets `ids` alone, built anew.
fn only(ids: &[i32]) -> Arc<Ability> {
    let mut rules = AbilityBuilder::new();
    for &id in ids {
        rules
            .can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::Id, id));
    }
    Arc::new(rules.build().expect("a grant an id builds"))
}

/// Which of four widgets the running unit, or a batch, may read.
fn readable() -> Vec<i32> {
    let ability = current_ability().expect("the request attached an ability");
    (1..=4)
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

type WideGuard = AbilityGuard<WideRules>;

/// Reads one more widget each time it is asked, as a policy reading the clock does.
#[injectable]
#[derive(Default)]
struct TurnRules {
    turn: AtomicI32,
}

impl AbilityFactory for TurnRules {
    type Actor = Reader;

    fn define(&self, _reader: &Reader, ability: &mut AbilityBuilder) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        ability
            .can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::Id, turn));
    }
}

type TurnGuard = AbilityGuard<TurnRules>;

/// Holds every item to the first three widgets, by rules built anew at each.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct FirstThree;

#[async_trait]
impl Interceptor for FirstThree {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        with_ability(only(&[1, 2, 3]), next.run(cx)).await
    }
}

/// How many keys each batch of a list read.
static BATCHES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

#[injectable]
#[derive(Default)]
struct Widgets;

#[dataloader]
impl Widgets {
    async fn by_item(&self, keys: &[i32]) -> HashMap<i32, Vec<i32>> {
        keys.iter().map(|&item| (item, readable())).collect()
    }

    async fn by_counted(&self, keys: &[i32]) -> HashMap<i32, i32> {
        BATCHES.lock().expect("not poisoned").push(keys.len());
        keys.iter().map(|&item| (item, item)).collect()
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(complex)]
struct Item {
    id: i32,
}

#[resolver]
struct ItemsResolver;

#[operations]
impl ItemsResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn items(&self, n: i32) -> Vec<Item> {
        (1..=n).map(|id| Item { id }).collect()
    }

    /// Its body holds the item to a widget of its own.
    #[field_resolver]
    #[use_interceptors(FirstThree)]
    async fn own(&self, parent: &Item, widgets: &DataLoader<WidgetsByItem>) -> Vec<i32> {
        let Ok(read) = with_ability(only(&[parent.id]), widgets.load_one(parent.id)).await;
        read.expect("every item answers")
    }

    /// The same, where no interceptor narrows the field around it.
    #[field_resolver]
    async fn alone(&self, parent: &Item, widgets: &DataLoader<WidgetsByItem>) -> Vec<i32> {
        let Ok(read) = with_ability(only(&[parent.id]), widgets.load_one(parent.id)).await;
        read.expect("every item answers")
    }

    #[field_resolver]
    #[use_interceptors(FirstThree)]
    async fn counted(&self, parent: &Item, widgets: &DataLoader<WidgetsByCounted>) -> Option<i32> {
        let Ok(read) = widgets.load_one(parent.id).await;
        read
    }

    #[field_resolver]
    #[use_interceptors(FirstThree)]
    async fn narrowed(&self, parent: &Item) -> Item {
        parent.clone()
    }

    #[field_resolver]
    #[use_guards(TurnGuard)]
    async fn turn(&self, parent: &Item) -> Vec<i32> {
        let _ = parent;
        readable()
    }
}

#[module(
    imports = [GraphqlModule],
    providers = [
        WideRules,
        WideGuard,
        TurnRules,
        TurnGuard,
        IdentifiesReader,
        EndpointGuards<GraphqlView, (IdentifiesReader, WideGuard)>,
        FirstThree,
        Widgets,
        ItemsResolver,
    ],
)]
struct ItemsModule;

async fn app() -> TestApp {
    TestApp::for_module::<ItemsModule>()
        .await
        .expect("a field an interceptor narrows boots")
}

#[tokio::test]
async fn a_loader_a_body_narrows_for_its_item_reads_each_key_under_that_item_s_rules() {
    assert_eq!(
        query(&app().await, "reader", "{ items(n: 4) { own alone } }").await,
        json!({ "data": { "items": [
            { "own": [1], "alone": [1] },
            { "own": [2], "alone": [2] },
            { "own": [3], "alone": [3] },
            { "own": [], "alone": [4] },
        ] } }),
    );
}

/// An item's own ability costs it a batch of its own, and none more.
#[tokio::test]
async fn an_item_an_interceptor_narrows_asks_its_loader_once() {
    query(&app().await, "reader", "{ items(n: 50) { counted } }").await;

    let batches = std::mem::take(&mut *BATCHES.lock().expect("not poisoned"));
    assert_eq!(batches, [1; 50]);
}

#[tokio::test]
async fn a_further_policy_defines_its_rules_for_each_item_an_interceptor_narrows() {
    assert_eq!(
        query(
            &app().await,
            "reader",
            "{ items(n: 4) { narrowed { turn } } }"
        )
        .await,
        json!({ "data": { "items": [
            { "narrowed": { "turn": [1] } },
            { "narrowed": { "turn": [2] } },
            { "narrowed": { "turn": [3] } },
            { "narrowed": { "turn": [] } },
        ] } }),
    );
}
