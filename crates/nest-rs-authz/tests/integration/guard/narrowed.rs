//! Units whose hosts name a policy their request did not run, nested in one GraphQL
//! operation: each runs under what every policy above it allows, one ability a policy.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nest_rs_authz::{
    AbilityBuilder, AbilityFactory, AbilityGuard, Action, Read, current_ability, with_ability,
};
use nest_rs_core::{
    AmbientValue, Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable,
    interceptor, module,
};
use nest_rs_graphql::async_graphql::dataloader::DataLoader;
use nest_rs_graphql::async_graphql::{OutputType as _, SimpleObject};
use nest_rs_graphql::{
    GraphqlConfig, GraphqlModule, GraphqlView, dataloader, operations, resolver,
};
use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase, PrincipalClaim};
use nest_rs_http::{EndpointGuards, HttpView};
use nest_rs_testing::TestApp;
use serde_json::{Value, json};

use super::gear;
use crate::graphql::query;
use crate::widget::{self, Widget};

#[derive(Clone)]
struct Reader;

impl AmbientValue for Reader {}

#[injectable]
#[derive(Default, Layer)]
struct IdentifiesReader;

#[async_trait]
impl Guard for IdentifiesReader {
    fn phase(&self) -> GuardPhase {
        GuardPhase::Authentication
    }

    fn produced_principal(&self) -> Option<PrincipalClaim> {
        Some(PrincipalClaim::of::<Reader>())
    }

    async fn check_http(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        if HttpView::of(cx)?.request().header("x-role").is_some() {
            cx.attach(Reader);
        }
        Ok(())
    }

    async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<HttpView> for IdentifiesReader {}

/// Reads two widgets whole, by a grant each.
#[injectable]
#[derive(Default)]
struct WholeRules;

impl AbilityFactory for WholeRules {
    type Actor = Reader;

    fn define(&self, _reader: &Reader, ability: &mut AbilityBuilder) {
        for id in [1, 2] {
            ability
                .can(Action::Read, widget::Entity)
                .when(|p| p.eq(widget::Column::Id, id));
        }
    }

    fn define_visitor(&self, ability: &mut AbilityBuilder) {
        ability.can(Action::Read, widget::Entity);
    }
}

type WholeGuard = AbilityGuard<WholeRules>;

/// Reads the same two, and withholds their names.
#[injectable]
#[derive(Default)]
struct NamelessRules;

impl AbilityFactory for NamelessRules {
    type Actor = Reader;

    fn define(&self, _reader: &Reader, ability: &mut AbilityBuilder) {
        for id in [1, 2] {
            ability
                .can(Action::Read, widget::Entity)
                .fields([widget::Column::Id])
                .when(|p| p.eq(widget::Column::Id, id));
        }
    }

    fn define_visitor(&self, ability: &mut AbilityBuilder) {
        ability
            .can(Action::Read, widget::Entity)
            .fields([widget::Column::Id]);
    }
}

type NamelessGuard = AbilityGuard<NamelessRules>;

/// The size of every batch the operations of one test ran.
static BATCHES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// The most loader sets a field saw alive.
static LOADERS: AtomicUsize = AtomicUsize::new(0);

#[injectable]
#[derive(Default)]
struct Gears;

#[dataloader]
impl Gears {
    async fn by_shelf(&self, keys: &[i32]) -> HashMap<i32, i32> {
        BATCHES.lock().expect("not poisoned").push(keys.len());
        keys.iter().map(|&id| (id, id)).collect()
    }
}

/// Holds what it opens to its own rules, ahead of any host's guards.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct Tenant;

#[async_trait]
impl Interceptor for Tenant {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let mut rules = AbilityBuilder::new();
        rules.can(Action::Read, widget::Entity);
        let rules = Arc::new(rules.build().expect("one grant builds"));
        with_ability(rules, next.run(cx)).await
    }
}

/// A rack's label, its fields lent to the rack.
#[derive(SimpleObject)]
struct Plate {
    engraved: Widget,
}

#[derive(SimpleObject, Clone)]
#[graphql(complex)]
struct Rack {
    id: i32,
}

#[resolver]
struct RacksResolver {
    #[inject]
    gears: Arc<Gears>,
}

#[operations]
impl RacksResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn racks(&self, n: i32) -> Vec<Rack> {
        (0..n).map(|id| Rack { id }).collect()
    }

    #[query]
    #[public]
    async fn open_rack(&self) -> Rack {
        Rack { id: 1 }
    }

    #[query]
    #[authorize(Read, widget::Entity)]
    #[use_interceptors(Tenant)]
    async fn tenant_rack(&self) -> Rack {
        Rack { id: 1 }
    }

    #[field_resolver]
    #[use_guards(WholeGuard)]
    async fn whole(&self, parent: &Rack) -> Rack {
        parent.clone()
    }

    #[field_resolver]
    #[use_guards(WholeGuard)]
    async fn whole_loaded(&self, parent: &Rack, gears: &DataLoader<GearsByShelf>) -> Option<i32> {
        let Ok(gear) = gears.load_one(parent.id).await;
        gear
    }

    #[field_resolver]
    #[use_guards(NamelessGuard)]
    async fn nameless(&self, parent: &Rack) -> Rack {
        parent.clone()
    }

    #[field_resolver]
    #[use_guards(NamelessGuard)]
    async fn nameless_gear(&self, parent: &Rack) -> Widget {
        let _ = parent;
        gear()
    }

    #[field_resolver]
    #[graphql(flatten)]
    #[use_guards(NamelessGuard)]
    async fn plate(&self, parent: &Rack) -> Plate {
        let _ = parent;
        Plate { engraved: gear() }
    }

    #[field_resolver]
    async fn sizes(&self, parent: &Rack) -> &'static [&'static str] {
        let _ = parent;
        &["small", "large"]
    }

    /// The rows it reads, as SQL.
    #[field_resolver]
    async fn condition(&self, parent: &Rack) -> String {
        let _ = parent;
        let ability = current_ability().expect("the request attached an ability");
        format!(
            "{:?}",
            ability.condition_for::<widget::Entity>(Action::Read)
        )
    }

    #[field_resolver]
    #[use_guards(NamelessGuard)]
    async fn seeded(&self, parent: &Rack, _gears: &DataLoader<GearsByShelf>) -> i32 {
        LOADERS.fetch_max(Arc::strong_count(&self.gears), Ordering::Relaxed);
        parent.id
    }
}

#[module(
    imports = [GraphqlModule::for_root(GraphqlConfig {
        max_complexity: None,
        max_depth: None,
        ..GraphqlConfig::default()
    })],
    providers = [
        WholeRules,
        WholeGuard,
        NamelessRules,
        NamelessGuard,
        IdentifiesReader,
        EndpointGuards<GraphqlView, (IdentifiesReader, WholeGuard)>,
        Gears,
        Tenant,
        RacksResolver,
    ],
)]
struct RacksModule;

async fn app() -> TestApp {
    TestApp::for_module::<RacksModule>()
        .await
        .expect("hosts naming two policies boot")
}

/// The condition read under `levels` fields whose hosts alternate the two policies.
async fn condition_under(app: &TestApp, levels: usize) -> Value {
    let fields = ["nameless", "whole"].into_iter().cycle().take(levels);
    let nested = fields.fold(String::from("racks(n: 1)"), |nested, field| {
        format!("{nested} {{ {field}")
    });
    let document = format!("{{ {nested} {{ condition }} {}", "}".repeat(levels + 1));
    let mut at = &query(app, "reader", &document).await["data"]["racks"][0];
    while at["condition"].is_null() {
        at = match (&at["nameless"], &at["whole"]) {
            (Value::Null, Value::Null) => panic!("{document} answers no condition"),
            (Value::Null, whole) => whole,
            (nameless, _) => nameless,
        };
    }
    at["condition"].clone()
}

#[tokio::test]
async fn twelve_levels_under_two_policies_hold_the_grants_of_one() {
    let app = app().await;

    let once = condition_under(&app, 1).await;
    assert_eq!(condition_under(&app, 12).await, once);
}

/// Each parent's field shares the ability its host narrowed the first one's to, whether that
/// host names a further policy or the endpoint's own.
#[tokio::test]
async fn a_list_under_a_host_s_policy_reads_through_one_set_of_loaders() {
    let app = app().await;

    let all = query(&app, "reader", "{ racks(n: 20000) { seeded } }").await;
    assert_eq!(all["data"]["racks"][19_999]["seeded"], 19_999);
    let alive = LOADERS.load(Ordering::Relaxed);
    assert!(alive < 10, "{alive} loaders alive");

    let document = "{ racks(n: 100) { nameless { wholeLoaded } } }";
    let loaded = query(&app, "reader", document).await;
    assert_eq!(
        loaded["data"]["racks"][99]["nameless"]["wholeLoaded"], 99,
        "{loaded}"
    );
    let batches = std::mem::take(&mut *BATCHES.lock().expect("not poisoned"));
    assert_eq!(batches.iter().sum::<usize>(), 100);
    assert!(batches.len() < 10, "{batches:?}");
}

/// Its root is public, its nested field's host names a policy of its own: the visitor reads
/// what both their visitor rules allow.
#[tokio::test]
async fn a_visitor_reads_under_a_host_s_policy_what_both_allow_it() {
    assert_eq!(
        query(
            &app().await,
            "",
            "{ openRack { namelessGear { id name } } }"
        )
        .await,
        json!({ "data": { "openRack": { "namelessGear": { "id": 1, "name": null } } } }),
    );
}

#[tokio::test]
async fn an_ability_narrowed_around_a_unit_leaves_its_host_s_policy_on() {
    assert_eq!(
        query(
            &app().await,
            "reader",
            "{ tenantRack { namelessGear { id name } } }"
        )
        .await,
        json!({ "data": { "tenantRack": { "namelessGear": { "id": 1, "name": null } } } }),
    );
}

/// A flattened object's fields answer under the policy of the field that built it, and a
/// field may answer what lives as long as the program.
#[tokio::test]
async fn a_nested_field_answers_a_flattened_object_and_a_static_list() {
    assert_eq!(
        query(
            &app().await,
            "reader",
            "{ racks(n: 1) { engraved { id name } sizes } }"
        )
        .await,
        json!({ "data": { "racks": [
            { "engraved": { "id": 1, "name": null }, "sizes": ["small", "large"] },
        ] } }),
    );
}
