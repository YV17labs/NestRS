//! Units whose hosts name a policy their request did not run, nested in one GraphQL
//! operation: each runs under what every policy above it allows, one ability a policy.

use std::borrow::Cow;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nest_rs_authz::{
    Ability, AbilityBuilder, AbilityFactory, AbilityGuard, Action, Read, current_ability,
    with_ability,
};
use nest_rs_core::{
    AmbientValue, Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable,
    interceptor, module,
};
use nest_rs_graphql::async_graphql::dataloader::DataLoader;
use nest_rs_graphql::async_graphql::futures_util::stream::{self, Stream};
use nest_rs_graphql::async_graphql::{OutputType as _, Result as GqlResult, SimpleObject};
use nest_rs_graphql::{
    GraphqlConfig, GraphqlModule, GraphqlView, dataloader, operations, resolver,
};
use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor, GuardPhase, PrincipalClaim};
use nest_rs_http::{EndpointGuards, HttpView};
use nest_rs_testing::TestApp;
use nest_rs_testing::ws::{WsFrame, WsSocket};
use serde_json::{Value, json};

use super::{FirstGear, gear, gears};
use crate::graphql::query;
use crate::widget::{self, Widget};

#[derive(Clone)]
pub(super) struct Reader;

impl AmbientValue for Reader {}

#[injectable]
#[derive(Default, Layer)]
pub(super) struct IdentifiesReader;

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

/// Holds what it opens to its own rules, built anew at each unit, ahead of any host's guards.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct Tenant;

#[async_trait]
impl Interceptor for Tenant {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let mut rules = AbilityBuilder::new();
        for id in [1, 3] {
            rules
                .can(Action::Read, widget::Entity)
                .when(|p| p.eq(widget::Column::Id, id));
        }
        let rules = Arc::new(rules.build().expect("two grants build"));
        with_ability(rules, next.run(cx)).await
    }
}

/// The next widget [`Window`] reads: always four digits.
static NEXT: AtomicI32 = AtomicI32::new(1000);

/// Holds what it opens to rules no other unit is given, as one reading the clock does.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct Window;

#[async_trait]
impl Interceptor for Window {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let mut rules = AbilityBuilder::new();
        for _ in 0..3 {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            rules
                .can(Action::Read, widget::Entity)
                .when(|p| p.eq(widget::Column::Id, id));
        }
        let rules = Arc::new(rules.build().expect("three grants build"));
        with_ability(rules, next.run(cx)).await
    }
}

fn card_of(gear: Widget) -> String {
    serde_json::to_string(&gear).expect("a widget writes")
}

/// An item that may be missing, its `Option` behind a name.
type Spare<'a> = Option<&'a Rack>;

/// The racks a field lends, as long as the program.
static LENT: [&Rack; 1] = [&Rack { id: 1 }];
static SPARED: [Option<&Rack>; 2] = [Some(&Rack { id: 1 }), None];
static BORROWED: [Cow<'static, Rack>; 1] = [Cow::Borrowed(&Rack { id: 1 })];

fn count_of(lent: &'static [&'static Rack]) -> usize {
    lent.len()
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
    async fn open_sizes(&self) -> &'static [&'static str] {
        &["small", "large"]
    }

    #[query]
    #[public]
    async fn open_grid(
        &self,
    ) -> Result<Option<&'static [&'static [Option<&'static str>]]>, Infallible> {
        Ok(Some(&[&[Some("a"), None], &[]]))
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

    #[subscription]
    #[authorize(Read, widget::Entity)]
    async fn rack_stream(&self, n: i32) -> impl Stream<Item = Rack> {
        stream::iter((0..n).map(|id| Rack { id }))
    }

    #[field_resolver]
    #[use_interceptors(Tenant)]
    async fn tenant(&self, parent: &Rack) -> Rack {
        parent.clone()
    }

    #[field_resolver]
    #[use_interceptors(Window)]
    async fn window(&self, parent: &Rack) -> Rack {
        parent.clone()
    }

    #[field_resolver]
    #[use_interceptors(Tenant)]
    async fn tenant_seeded(&self, parent: &Rack, _gears: &DataLoader<GearsByShelf>) -> i32 {
        LOADERS.fetch_max(Arc::strong_count(&self.gears), Ordering::Relaxed);
        parent.id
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
    #[graphql(
        derived(name = "spare_gear", into = "Option<Widget>"),
        derived(name = "gear_card", into = "String", with = "card_of")
    )]
    #[use_guards(NamelessGuard)]
    async fn only_gear(&self, parent: &Rack) -> Widget {
        let _ = parent;
        gear()
    }

    #[field_resolver]
    async fn sizes(&self, parent: &Rack) -> &'static [&'static str] {
        let _ = parent;
        &["small", "large"]
    }

    /// Built under whatever ability its enclosing field left.
    #[field_resolver]
    async fn gear_here(&self, parent: &Rack) -> Widget {
        let _ = parent;
        gear()
    }

    #[field_resolver]
    #[use_guards(NamelessGuard)]
    #[graphql(
        derived(name = "lent_count", into = "usize", with = "count_of"),
        derived(name = "lent_racks", into = "Vec<&'static Rack>", owned),
        derived(name = "lent_owned", into = "usize", with = "count_of", owned)
    )]
    async fn nameless_lent(
        &self,
        parent: &Rack,
        #[graphql(default)] skip: usize,
    ) -> &'static [&'static Rack] {
        let _ = parent;
        &LENT[skip..]
    }

    #[field_resolver]
    #[use_guards(NamelessGuard)]
    async fn nameless_spared(&self, parent: &Rack) -> &'static [Option<&'static Rack>] {
        let _ = parent;
        &SPARED
    }

    #[field_resolver]
    async fn spares(&self, parent: &Rack) -> &'static [Spare<'static>] {
        let _ = parent;
        &SPARED
    }

    #[field_resolver]
    #[use_guards(NamelessGuard)]
    async fn nameless_borrowed(&self, parent: &Rack) -> &'static [Cow<'static, Rack>] {
        let _ = parent;
        &BORROWED
    }

    #[field_resolver]
    #[use_interceptors(Tenant)]
    async fn tenant_lent(&self, parent: &Rack) -> &'static [&'static Rack] {
        let _ = parent;
        &LENT
    }

    #[field_resolver]
    async fn labels(&self, parent: &Rack) -> &'static [Option<&'static str>] {
        let _ = parent;
        &[Some("spare"), None]
    }

    #[field_resolver]
    async fn finishes(&self, parent: &Rack) -> &'static [Cow<'static, str>] {
        let _ = parent;
        &[Cow::Borrowed("matte")]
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
        Window,
        RacksResolver,
    ],
)]
struct RacksModule;

async fn app() -> TestApp {
    TestApp::for_module::<RacksModule>()
        .await
        .expect("hosts naming two policies boot")
}

/// The condition read under `levels` fields narrowing what they hold, one of `narrowed` after
/// the other.
async fn condition_under(app: &TestApp, narrowed: [&str; 2], levels: usize) -> Value {
    let fields = narrowed.into_iter().cycle().take(levels);
    let nested = fields.fold(String::from("racks(n: 1)"), |nested, field| {
        format!("{nested} {{ {field}")
    });
    let document = format!("{{ {nested} {{ condition }} {}", "}".repeat(levels + 1));
    let mut at = &query(app, "reader", &document).await["data"]["racks"][0];
    while at["condition"].is_null() {
        at = narrowed
            .iter()
            .map(|field| &at[field])
            .find(|nested| !nested.is_null())
            .unwrap_or_else(|| panic!("{document} answers no condition"));
    }
    at["condition"].clone()
}

/// Run `nested` where its levels fit: unoptimized, one takes about 100 KiB, and a test's thread
/// has 2 MiB.
fn on_a_deep_stack(nested: impl AsyncFnOnce() + Send + 'static) {
    let deep = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime starts")
                .block_on(nested());
        })
        .expect("a thread starts");
    if let Err(panicked) = deep.join() {
        std::panic::resume_unwind(panicked);
    }
}

#[test]
fn twelve_levels_under_two_policies_hold_the_grants_of_one() {
    on_a_deep_stack(async || {
        let app = app().await;

        let policies = ["nameless", "whole"];
        let once = condition_under(&app, policies, 1).await;
        assert_eq!(condition_under(&app, policies, 12).await, once);
    });
}

/// Each rule set is held twice at most, which four levels reach for two of them.
#[test]
fn twelve_levels_an_interceptor_narrows_alike_hold_the_grants_of_four() {
    on_a_deep_stack(async || {
        let app = app().await;

        for narrowed in [["tenant", "tenant"], ["tenant", "nameless"]] {
            let held = condition_under(&app, narrowed, 4).await;
            assert_eq!(condition_under(&app, narrowed, 12).await, held);
        }
    });
}

/// Five levels at most: were the grants multiplied, each would hold four times the last.
#[test]
fn a_level_an_interceptor_narrows_by_rules_of_its_own_adds_those_rules_alone() {
    on_a_deep_stack(async || {
        let app = app().await;

        let mut lengths = [0; 3];
        for (length, levels) in lengths.iter_mut().zip(3..) {
            let condition = condition_under(&app, ["window", "window"], levels).await;
            *length = condition.as_str().expect("a condition").len();
        }
        let [three, four, five] = lengths;
        assert_eq!(five - four, four - three, "{lengths:?}");
    });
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
    // How many is the machine's: a batch waits a millisecond of the real clock, and a loaded one
    // asks a few keys in each.
    assert!(batches.len() < 50, "{batches:?}");
}

/// An interceptor building its rules anew at each field narrows a list's rows, and a
/// subscription's, to one ability.
#[tokio::test]
async fn a_list_an_interceptor_narrows_field_by_field_reads_through_one_set_of_loaders() {
    let app = app().await;

    let all = query(&app, "reader", "{ racks(n: 20000) { tenantSeeded } }").await;
    assert_eq!(all["data"]["racks"][19_999]["tenantSeeded"], 19_999);
    let alive = LOADERS.load(Ordering::Relaxed);
    assert!(alive < 10, "{alive} loaders alive");

    let mut rules = AbilityBuilder::new();
    rules.can(Action::Read, widget::Entity);
    let mut socket = app
        .graphql_socket()
        .ability(Arc::new(rules.build().expect("one grant builds")))
        .open();
    socket.connect().await;
    socket.subscribe("1", "subscription { rackStream(n: 100) { tenantSeeded } }");
    for id in 0..100 {
        let item = socket.next_item("1").await.expect("an item a rack");
        assert_eq!(item["data"]["rackStream"]["tenantSeeded"], id, "{item}");
    }
    let alive = LOADERS.load(Ordering::Relaxed);
    assert!(alive < 10, "{alive} loaders alive");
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
            "{ racks(n: 1) { engraved { id name } sizes labels finishes } }"
        )
        .await,
        json!({ "data": { "racks": [
            {
                "engraved": { "id": 1, "name": null },
                "sizes": ["small", "large"],
                "labels": ["spare", null],
                "finishes": ["matte"],
            },
        ] } }),
    );
}

/// What a field lends as long as the program resolves under its own guard and interceptor, as
/// what it builds does.
#[tokio::test]
async fn a_list_a_field_lends_answers_under_what_that_field_holds() {
    let app = app().await;

    let gear = json!({ "gearHere": { "id": 1, "name": null } });
    let nameless = json!([gear]);
    let answered = query(
        &app,
        "reader",
        "{ racks(n: 1) {
            namelessLent { gearHere { id name } }
            namelessSpared { gearHere { id name } }
            namelessBorrowed { gearHere { id name } }
            lentCount
            noneLent: lentCount(skip: 1)
            lentRacks { gearHere { id name } }
            lentOwned
            tenant { condition }
            tenantLent { condition }
        } }",
    )
    .await;
    let rack = &answered["data"]["racks"][0];
    assert_eq!(rack["namelessLent"], nameless, "{answered}");
    assert_eq!(rack["namelessBorrowed"], nameless, "{answered}");
    assert_eq!(rack["namelessSpared"], json!([gear, null]), "{answered}");
    assert_eq!(rack["lentCount"], 1, "{answered}");
    assert_eq!(rack["noneLent"], 0, "{answered}");
    assert_eq!(rack["lentRacks"], nameless, "{answered}");
    assert_eq!(rack["lentOwned"], 1, "{answered}");
    assert_eq!(rack["tenantLent"], json!([rack["tenant"]]), "{answered}");
}

/// A lent list publishes what its items are, one that may be missing nullable.
#[tokio::test]
async fn a_list_a_field_lends_publishes_the_type_of_its_items() {
    let app = app().await;

    let answered = query(
        &app,
        "reader",
        "{ __type(name: \"Rack\") { fields { name type { ofType { ofType { kind } } } } } }",
    )
    .await;
    let fields = answered["data"]["__type"]["fields"].as_array();
    for (field, kind) in [
        ("namelessLent", "NON_NULL"),
        ("namelessBorrowed", "NON_NULL"),
        ("namelessSpared", "OBJECT"),
        ("spares", "OBJECT"),
    ] {
        let published = fields.and_then(|fields| fields.iter().find(|of| of["name"] == field));
        let item = published.map(|published| &published["type"]["ofType"]["ofType"]["kind"]);
        assert_eq!(item, Some(&json!(kind)), "{field}: {answered}");
    }
}

#[tokio::test]
async fn an_operation_answers_a_list_lent_as_long_as_the_program() {
    assert_eq!(
        query(&app().await, "", "{ openSizes openGrid }").await,
        json!({ "data": {
            "openSizes": ["small", "large"],
            "openGrid": [["a", null], []],
        } }),
    );
}

#[derive(SimpleObject, Clone)]
struct Crate {
    id: i32,
    gears: Vec<Widget>,
}

#[resolver]
struct CratesResolver;

#[operations]
impl CratesResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    async fn crated_gears(&self) -> Vec<Widget> {
        gears()
    }

    #[query]
    #[authorize(Read, widget::Entity)]
    #[use_interceptors(FirstGear)]
    async fn first_crated_gear(&self) -> Vec<Widget> {
        gears()
    }

    #[subscription]
    #[authorize(Read, widget::Entity)]
    async fn gears_crated(&self) -> impl Stream<Item = Widget> {
        stream::iter(gears())
    }

    #[entity]
    #[authorize(Read, widget::Entity)]
    async fn crate_by_id(&self, id: i32) -> GqlResult<Crate> {
        Ok(Crate { id, gears: gears() })
    }
}

#[module(
    imports = [
        GraphqlModule::for_root(GraphqlConfig { federation: true, ..GraphqlConfig::default() }),
    ],
    providers = [
        WholeRules,
        WholeGuard,
        NamelessRules,
        NamelessGuard,
        IdentifiesReader,
        GlobalGuards<(IdentifiesReader, WholeGuard)>,
        EndpointGuards<GraphqlView, (NamelessGuard,)>,
        FirstGear,
        CratesResolver,
    ],
)]
struct CratesModule;

async fn next_message(socket: &mut WsSocket) -> Value {
    match socket.next_frame().await {
        Some(WsFrame::Text(text)) => serde_json::from_str(&text).expect("a protocol message"),
        other => panic!("expected a protocol message, got {other:?}"),
    }
}

/// A derived field is served beside the one it converts, under the policy that one's host names.
#[tokio::test]
async fn a_nested_field_s_derived_fields_answer_under_its_policy() {
    assert_eq!(
        query(
            &app().await,
            "reader",
            "{ racks(n: 1) { onlyGear { name } spareGear { id name } gearCard } }"
        )
        .await,
        json!({ "data": { "racks": [
            {
                "onlyGear": { "name": null },
                "spareGear": { "id": 1, "name": null },
                "gearCard": r#"{"id":1,"name":null}"#,
            },
        ] } }),
    );
}

/// The pool folds into each field's chain after its request ran the endpoint's guards, and gives
/// back nothing they withheld, whichever root the field stands under.
#[tokio::test]
async fn a_column_the_endpoint_s_policy_withholds_is_withheld_whatever_the_pool_s_reads() {
    let app = TestApp::builder()
        .module::<CratesModule>()
        .build_ws()
        .await
        .expect("an endpoint naming its own policy boots under the pool");
    let nameless = json!([{ "id": 1, "name": null }, { "id": 2, "name": null }]);

    let document = r#"{
        cratedGears { id name }
        firstCratedGear { id name }
        _entities(representations: [{ __typename: "Crate", id: 7 }]) {
            ... on Crate { gears { id name } }
        }
    }"#;
    let mut socket = app
        .socket("/graphql")
        .header("sec-websocket-protocol", "graphql-transport-ws")
        .header("x-role", "reader")
        .connect()
        .await;
    socket.send_text(r#"{"type":"connection_init"}"#).await;
    assert_eq!(next_message(&mut socket).await["type"], "connection_ack");
    let ask = |id: &str, query: &str| {
        json!({ "id": id, "type": "subscribe", "payload": { "query": query } }).to_string()
    };

    socket.send_text(ask("1", document)).await;
    let roots = next_message(&mut socket).await;
    assert_eq!(
        roots["payload"],
        json!({ "data": {
            "cratedGears": nameless,
            "firstCratedGear": [{ "id": 1, "name": null }],
            "_entities": [{ "gears": nameless }],
        } }),
    );
    assert_eq!(next_message(&mut socket).await["type"], "complete");

    socket
        .send_text(ask("2", "subscription { gearsCrated { id name } }"))
        .await;
    for gear in nameless.as_array().expect("two gears") {
        let item = next_message(&mut socket).await;
        assert_eq!(item["payload"], json!({ "data": { "gearsCrated": gear } }));
    }
}

/// A caller granted every widget whole.
fn granted_whole() -> Arc<Ability> {
    let mut rules = AbilityBuilder::new();
    rules.can(Action::Read, widget::Entity);
    Arc::new(rules.build().expect("one grant builds"))
}

/// The ability a test's socket is given stands for the policy its endpoint's request ran, and a
/// host naming another narrows it, as under a real upgrade.
#[tokio::test]
async fn an_ability_a_test_s_socket_is_given_leaves_a_host_s_further_policy_on() {
    let mut socket = app()
        .await
        .graphql_socket()
        .attach(Arc::new(Reader))
        .ability(granted_whole())
        .open();
    socket.connect().await;
    socket.subscribe(
        "1",
        "subscription { rackStream(n: 1) { namelessGear { id name } } }",
    );
    let item = socket.next_item("1").await.expect("a rack");
    assert_eq!(
        item["data"]["rackStream"],
        json!({ "namelessGear": { "id": 1, "name": null } }),
        "{item}",
    );
}

/// Where the pool and the endpoint name a policy each, it stands for the one the request attached
/// last: the other asks who the caller is, and a socket naming none is refused.
#[tokio::test]
async fn an_ability_a_test_s_socket_is_given_stands_for_the_policy_its_request_attached_last() {
    let app = TestApp::for_module::<CratesModule>()
        .await
        .expect("an endpoint naming its own policy boots under the pool");
    let mut socket = app.graphql_socket().ability(granted_whole()).open();
    socket.connect().await;
    socket.subscribe("1", "subscription { gearsCrated { id } }");
    let item = socket.next_item("1").await.expect("the refusal");
    assert_eq!(
        item["errors"][0]["extensions"]["code"], "UNAUTHENTICATED",
        "{item}",
    );
}
