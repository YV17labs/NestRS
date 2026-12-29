//! Units under several policies: an HTTP route its pool, its controller and its own guards
//! cover, a request its endpoint runs two for, and what one GraphQL operation nests under hosts
//! naming one its request did not run. Each runs under what every policy above it allows.

use std::borrow::Cow;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nest_rs_authz::{
    Ability, AbilityBuilder, AbilityFactory, Action, AuthzGuard, Read, current_ability,
    with_ability,
};
use nest_rs_core::{
    AmbientValue, Interceptor, Layer, Next, Outcome, TaskContext, UnitContext, async_trait,
    injectable, module,
};
use nest_rs_graphql::async_graphql::futures_util::stream::{self, Stream};
use nest_rs_graphql::async_graphql::{OutputType as _, Result as GqlResult, SimpleObject};
use nest_rs_graphql::{
    DataLoader, GraphqlConfig, GraphqlModule, GraphqlView, dataloader, operations, resolver,
};
use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor, GuardPhase, PrincipalClaim};
use nest_rs_http::{EndpointGuards, HttpView, Json, StatusCode, controller, routes};
use nest_rs_testing::TestApp;
use nest_rs_testing::graphql::GraphqlSocketBuilder;
use nest_rs_testing::ws::{WsFrame, WsSocket};
use serde_json::{Value, json};

use super::{FirstGear, FirstGearHttp, OpenGuard, OpenRules, first_gear, gear, gears};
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

type WholeGuard = AuthzGuard<WholeRules>;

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

type NamelessGuard = AuthzGuard<NamelessRules>;

/// Grants nothing.
#[injectable]
#[derive(Default)]
struct NoRules;

impl AbilityFactory for NoRules {
    type Actor = Reader;

    fn define(&self, _reader: &Reader, _ability: &mut AbilityBuilder) {}
}

#[controller(path = "/whole")]
#[use_guards(WholeGuard)]
#[derive(Default)]
struct WholeController;

#[routes]
impl WholeController {
    #[get("/")]
    #[authorize(Read, widget::Entity)]
    async fn whole(&self) -> Json<Widget> {
        Json(gear())
    }

    #[get("/nameless")]
    #[use_guards(NamelessGuard)]
    #[authorize(Read, widget::Entity)]
    async fn nameless(&self) -> Json<Widget> {
        Json(gear())
    }

    #[get("/forced")]
    #[force_guards(WholeGuard)]
    #[authorize(Read, widget::Entity)]
    async fn forced(&self) -> Json<Widget> {
        Json(gear())
    }

    #[get("/open")]
    #[public(Read, widget::Entity)]
    async fn open(&self) -> Json<Widget> {
        Json(gear())
    }

    #[get("/gears")]
    #[authorize(Read, widget::Entity)]
    async fn gears(&self) -> Json<Vec<Widget>> {
        Json(gears())
    }

    #[get("/open/gears")]
    #[public(Read, widget::Entity)]
    async fn open_gears(&self) -> Json<Vec<Widget>> {
        Json(gears())
    }
}

#[controller(path = "/nameless")]
#[use_guards(NamelessGuard)]
#[derive(Default)]
struct NamelessController;

#[routes]
impl NamelessController {
    #[get("/whole")]
    #[use_guards(WholeGuard)]
    #[authorize(Read, widget::Entity)]
    async fn whole(&self) -> Json<Widget> {
        Json(gear())
    }
}

#[module(providers = [
    IdentifiesReader,
    WholeRules,
    WholeGuard,
    NamelessRules,
    NamelessGuard,
    NoRules,
    AuthzGuard<NoRules>,
    WholeController,
    NamelessController,
])]
struct RoutesModule;

#[module(
    imports = [RoutesModule],
    providers = [GlobalGuards<(IdentifiesReader,)>],
)]
struct NoPolicyPoolModule;

#[module(
    imports = [RoutesModule],
    providers = [GlobalGuards<(IdentifiesReader, NamelessGuard)>],
)]
struct NamelessPoolModule;

#[module(
    imports = [RoutesModule],
    providers = [GlobalGuards<(IdentifiesReader, AuthzGuard<NoRules>)>],
)]
struct GrantlessPoolModule;

/// Whichever policy a route's pool, its controller and its own guards name, and in whatever
/// order they run.
#[tokio::test]
async fn a_route_answers_what_every_policy_over_it_grants() {
    let nameless = json!({ "id": 1, "name": null });
    let whole = json!({ "id": 1, "name": "gear" });

    let app = TestApp::for_module::<GrantlessPoolModule>()
        .await
        .expect("a controller naming its own policy boots under the pool's");
    let refused = app.http().get("/whole").header("x-role", "reader");
    refused.send().await.assert_status(StatusCode::FORBIDDEN);

    let app = TestApp::for_module::<NamelessPoolModule>()
        .await
        .expect("a controller naming its own policy boots under the pool's");
    for path in ["/whole", "/whole/forced"] {
        let answered = app.http().get(path).header("x-role", "reader").send().await;
        answered.assert_json(&nameless).await;
    }
    let visited = app.http().get("/whole/open").send().await;
    visited.assert_json(&nameless).await;

    let app = TestApp::for_module::<NoPolicyPoolModule>()
        .await
        .expect("a route naming a policy of its own boots");
    for (path, answer) in [
        ("/nameless/whole", &nameless),
        ("/whole/nameless", &nameless),
        ("/whole", &whole),
    ] {
        let answered = app.http().get(path).header("x-role", "reader").send().await;
        answered.assert_json(answer).await;
    }
}

#[module(
    imports = [RoutesModule],
    providers = [GlobalGuards<(IdentifiesReader,)>, FirstGear],
)]
struct FirstGearModule;

/// Its module's interceptor runs around the guards, before one attached the caller's rules.
#[tokio::test]
async fn a_route_narrowed_around_its_guards_reads_what_they_grant_within_those_rules() {
    let app = TestApp::for_module::<FirstGearModule>()
        .await
        .expect("an interceptor around every unit boots");
    for request in [
        app.http().get("/whole/gears").header("x-role", "reader"),
        app.http().get("/whole/open/gears"),
    ] {
        let answered = request.send().await;
        answered
            .assert_json(json!([{ "id": 1, "name": "gear" }]))
            .await;
    }
}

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

/// Answers each key the rows it was read among, as SQL.
#[injectable]
#[derive(Default)]
struct Ledger;

#[dataloader]
impl Ledger {
    async fn read_under(&self, keys: &[i32]) -> HashMap<i32, String> {
        BATCHES.lock().expect("not poisoned").push(keys.len());
        let rows = rows_read();
        keys.iter().map(|&id| (id, rows.clone())).collect()
    }
}

/// The rows the running unit reads, as SQL.
fn rows_read() -> String {
    let ability = current_ability().expect("the request attached an ability");
    format!(
        "{:?}",
        ability.condition_for::<widget::Entity>(Action::Read)
    )
}

/// Rules reading the widget `id` alone.
fn only(id: i32) -> Arc<Ability> {
    let mut rules = AbilityBuilder::new();
    rules
        .can(Action::Read, widget::Entity)
        .when(|p| p.eq(widget::Column::Id, id));
    Arc::new(rules.build().expect("one grant builds"))
}

/// Holds what it opens to its own rules, built anew at each unit.
#[injectable]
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
#[injectable]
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

/// The racks a field lends, as long as the program.
static LENT: [&Rack; 1] = [&Rack { id: 1 }];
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
    #[use_interceptors(Window)]
    async fn window_seeded(&self, parent: &Rack, _gears: &DataLoader<GearsByShelf>) -> i32 {
        LOADERS.fetch_max(Arc::strong_count(&self.gears), Ordering::Relaxed);
        parent.id
    }

    /// Reads by its own id under rules of its own, two racks sharing them.
    #[field_resolver]
    async fn read_apart(
        &self,
        parent: &Rack,
        reads: &DataLoader<LedgerReadUnder>,
    ) -> Option<String> {
        let Ok(rows) = with_ability(only(100 + parent.id / 2), reads.load_one(parent.id)).await;
        rows
    }

    /// Asks from work it hands to a task, which holds the field's values as its own unit's.
    #[field_resolver]
    async fn task_loaded(&self, parent: &Rack, gears: &DataLoader<GearsByShelf>) -> Option<i32> {
        let Ok(gear) = TaskContext::current()
            .carry(gears.load_one(parent.id))
            .await;
        gear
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
    #[graphql(derived(name = "spare_gear", into = "Option<Widget>"))]
    #[graphql(derived(name = "gear_card", into = "String", with = "card_of"))]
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
    #[graphql(derived(name = "lent_count", into = "usize", with = "count_of"))]
    async fn nameless_lent(&self, parent: &Rack) -> &'static [&'static Rack] {
        let _ = parent;
        &LENT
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
        rows_read()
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
        Ledger,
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

#[test]
fn twelve_levels_an_interceptor_narrows_alike_hold_the_grants_of_one() {
    on_a_deep_stack(async || {
        let app = app().await;

        for narrowed in [["tenant", "tenant"], ["tenant", "nameless"]] {
            let both = condition_under(&app, narrowed, 2).await;
            assert_eq!(condition_under(&app, narrowed, 12).await, both);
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

/// A hundred keys shared their statements. How many is the machine's: a batch waits a millisecond
/// of the real clock, and a loaded one asks a few keys in each.
#[track_caller]
fn assert_loaded_together(list: &str) {
    let batches = std::mem::take(&mut *BATCHES.lock().expect("not poisoned"));
    assert_eq!(batches.iter().sum::<usize>(), 100, "{list}: {batches:?}");
    assert!(batches.len() < 50, "{list}: {batches:?}");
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
    assert_loaded_together("a list");
}

/// Work each field hands to a task holds the very ability its field does, so what it asks
/// shares a statement, whether its field's ability is its request's or a host's.
#[tokio::test]
async fn a_list_whose_fields_each_ask_from_a_task_loads_together() {
    let app = app().await;
    for field in ["taskLoaded", "tenant { taskLoaded }"] {
        let loaded = query(
            &app,
            "reader",
            &format!("{{ racks(n: 100) {{ {field} }} }}"),
        )
        .await;
        assert!(loaded["errors"].is_null(), "{loaded}");
        assert_loaded_together(field);
    }
}

/// A loader's key is read under the ability in force where it was asked, whichever asked
/// first: those asked under one share a statement, and no other's.
#[tokio::test]
async fn a_loader_asked_under_narrowed_rules_reads_each_key_under_the_rules_it_was_asked_under() {
    let app = app().await;

    let read = query(&app, "reader", "{ racks(n: 6) { readApart } }").await;
    for rack in 0..6 {
        let rows = read["data"]["racks"][rack]["readApart"]
            .as_str()
            .unwrap_or_else(|| panic!("{read}"));
        for id in 100..103 {
            assert_eq!(
                rows.contains(&format!("Int(Some({id}))")),
                id == 100 + rack / 2,
                "rack {rack} read {rows}",
            );
        }
    }
    let batches = std::mem::take(&mut *BATCHES.lock().expect("not poisoned"));
    assert_eq!(batches.iter().sum::<usize>(), 6, "{batches:?}");
    assert!(batches.iter().all(|&keys| keys <= 2), "{batches:?}");
}

#[derive(SimpleObject)]
#[graphql(complex)]
struct Shelf {
    id: i32,
}

#[resolver]
struct ShelvesResolver;

#[operations]
impl ShelvesResolver {
    #[query]
    #[public]
    async fn shelves(&self, n: i32) -> Vec<Shelf> {
        (0..n).map(|id| Shelf { id }).collect()
    }

    #[field_resolver]
    async fn gear(&self, parent: &Shelf, gears: &DataLoader<GearsByShelf>) -> Option<i32> {
        let Ok(gear) = with_ability(only(parent.id), gears.load_one(parent.id)).await;
        gear
    }
}

/// No guard of its attaches an ability.
#[module(imports = [GraphqlModule], providers = [Gears, ShelvesResolver])]
struct ShelvesModule;

/// Rules given where no ability is held narrow nothing, so no two fields given theirs are
/// told apart.
#[tokio::test]
async fn a_list_narrowed_where_no_ability_guard_ran_loads_together() {
    let app = TestApp::for_module::<ShelvesModule>()
        .await
        .expect("an app holding no ability boots");

    let loaded = query(&app, "", "{ shelves(n: 100) { gear } }").await;
    assert_eq!(loaded["data"]["shelves"][99]["gear"], 99, "{loaded}");
    assert_loaded_together("a list");
}

/// An operation opens one set of loaders, whatever narrows its fields: rules built anew at
/// each, or no two fields' alike, in a list as in a subscription's items.
#[tokio::test]
async fn a_list_an_interceptor_narrows_field_by_field_reads_through_one_set_of_loaders() {
    let app = app().await;

    for (field, racks) in [("tenantSeeded", 20_000), ("windowSeeded", 2_000)] {
        let document = format!("{{ racks(n: {racks}) {{ {field} }} }}");
        let all = query(&app, "reader", &document).await;
        assert_eq!(all["data"]["racks"][racks - 1][field], racks - 1);
        let alive = LOADERS.load(Ordering::Relaxed);
        assert!(alive < 10, "{alive} loaders alive under {field}");

        let mut socket = app
            .graphql_socket()
            .ability::<WholeRules>(granted_whole())
            .open();
        socket.connect().await;
        let document = format!("subscription {{ rackStream(n: 100) {{ {field} }} }}");
        socket.subscribe("1", &document);
        for id in 0..100 {
            let item = socket.next_item("1").await.expect("an item a rack");
            assert_eq!(item["data"]["rackStream"][field], id, "{item}");
        }
        let alive = LOADERS.load(Ordering::Relaxed);
        assert!(
            alive < 10,
            "{alive} loaders alive under {field}, item by item"
        );
    }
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

    let nameless = json!([{ "gearHere": { "id": 1, "name": null } }]);
    let answered = query(
        &app,
        "reader",
        "{ racks(n: 1) {
            namelessLent { gearHere { id name } }
            namelessBorrowed { gearHere { id name } }
            lentCount
            tenant { condition }
            tenantLent { condition }
        } }",
    )
    .await;
    let rack = &answered["data"]["racks"][0];
    assert_eq!(rack["namelessLent"], nameless, "{answered}");
    assert_eq!(rack["namelessBorrowed"], nameless, "{answered}");
    assert_eq!(rack["lentCount"], 1, "{answered}");
    assert_eq!(rack["tenantLent"], json!([rack["tenant"]]), "{answered}");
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

/// Holds the field it stands on to the first gear.
#[injectable]
#[derive(Default, Layer)]
struct FirstOfCrate;

#[async_trait]
impl Interceptor for FirstOfCrate {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        with_ability(first_gear(), next.run(cx)).await
    }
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
    #[public(Read, widget::Entity)]
    async fn open_gear(&self) -> Widget {
        gear()
    }

    #[query]
    #[authorize(Read, widget::Entity)]
    #[use_interceptors(FirstOfCrate)]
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
        FirstOfCrate,
        CratesResolver,
    ],
)]
struct CratesModule;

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
        EndpointGuards<GraphqlView, (IdentifiesReader, NamelessGuard, WholeGuard)>,
        FirstOfCrate,
        CratesResolver,
    ],
)]
struct TwoPoliciesModule;

/// An operation reads under every policy its endpoint lists, the last one replacing none.
#[tokio::test]
async fn an_operation_answers_what_both_policies_of_its_endpoint_grant() {
    let app = TestApp::for_module::<TwoPoliciesModule>()
        .await
        .expect("an endpoint naming two policies boots");

    for role in ["reader", ""] {
        let answered = query(&app, role, "{ openGear { id name } }").await;
        assert_eq!(
            answered,
            json!({ "data": { "openGear": { "id": 1, "name": null } } }),
        );
    }
    let answered = query(&app, "reader", "{ cratedGears { id name } }").await;
    assert_eq!(
        answered["data"]["cratedGears"],
        json!([{ "id": 1, "name": null }, { "id": 2, "name": null }]),
        "{answered}",
    );
}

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

#[resolver]
#[use_guards(OpenGuard)]
struct GivenResolver;

#[operations]
impl GivenResolver {
    #[query]
    #[public(Read, widget::Entity)]
    async fn given_gears(&self) -> Vec<Widget> {
        gears()
    }

    #[subscription]
    #[public(Read, widget::Entity)]
    async fn gears_given(&self) -> impl Stream<Item = Widget> {
        stream::iter(gears())
    }
}

#[module(
    imports = [GraphqlModule],
    providers = [OpenRules, OpenGuard, FirstGearHttp, GivenResolver],
)]
struct GivenModule;

/// No ability guard runs at the request, so the rules given there wait for the operation's.
#[tokio::test]
async fn rules_given_around_a_graphql_request_hold_what_an_operation_s_guard_attaches() {
    let app = TestApp::builder()
        .module::<GivenModule>()
        .build_ws()
        .await
        .expect("a public operation under its ability guard boots");
    let first = json!({ "id": 1, "name": "gear" });

    let mut socket = app
        .socket("/graphql")
        .header("sec-websocket-protocol", "graphql-transport-ws")
        .connect()
        .await;
    socket.send_text(r#"{"type":"connection_init"}"#).await;
    assert_eq!(next_message(&mut socket).await["type"], "connection_ack");
    let ask = |id: &str, query: &str| {
        json!({ "id": id, "type": "subscribe", "payload": { "query": query } }).to_string()
    };

    socket
        .send_text(ask("1", "{ givenGears { id name } }"))
        .await;
    let asked = next_message(&mut socket).await;
    assert_eq!(
        asked["payload"],
        json!({ "data": { "givenGears": [first] } })
    );
    assert_eq!(next_message(&mut socket).await["type"], "complete");

    socket
        .send_text(ask("2", "subscription { gearsGiven { id name } }"))
        .await;
    let item = next_message(&mut socket).await;
    assert_eq!(item["payload"], json!({ "data": { "gearsGiven": first } }));
    assert_eq!(next_message(&mut socket).await["type"], "complete");
}

/// A caller granted every widget whole.
fn granted_whole() -> Arc<Ability> {
    let mut rules = AbilityBuilder::new();
    rules.can(Action::Read, widget::Entity);
    Arc::new(rules.build().expect("one grant builds"))
}

/// The ability a test's socket is given stands for the policy its test names, and a
/// host naming another narrows it, as under a real upgrade.
#[tokio::test]
async fn an_ability_a_test_s_socket_is_given_leaves_a_host_s_further_policy_on() {
    let mut socket = app()
        .await
        .graphql_socket()
        .attach(Arc::new(Reader))
        .ability::<WholeRules>(granted_whole())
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

/// It stands for the policy its test names alone: under the pool's, a field the pool guards
/// answers; under the endpoint's, the pool's guard asks who the caller is, and none is given.
#[tokio::test]
async fn an_ability_a_test_s_socket_is_given_stands_for_the_policy_it_names_alone() {
    let app = TestApp::for_module::<CratesModule>()
        .await
        .expect("an endpoint naming its own policy boots under the pool");
    let first_answer = async |socket: GraphqlSocketBuilder| {
        let mut socket = socket.open();
        socket.connect().await;
        socket.subscribe("1", "subscription { gearsCrated { id } }");
        socket.next_item("1").await.expect("an answer")
    };

    let pool = app.graphql_socket().ability::<WholeRules>(granted_whole());
    let item = first_answer(pool).await;
    assert_eq!(item["data"]["gearsCrated"]["id"], 1, "{item}");

    let endpoint = app
        .graphql_socket()
        .ability::<NamelessRules>(granted_whole());
    let refused = first_answer(endpoint).await;
    assert_eq!(
        refused["errors"][0]["extensions"]["code"], "UNAUTHENTICATED",
        "{refused}",
    );
}
