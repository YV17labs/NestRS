//! `AuthzGuard`'s unit entry on a WebSocket message (`src/guard.rs`), through the
//! real decorators: a `#[public]` message under an upgrade no guard runs at reads
//! the visitor's rules, and a gated one refuses the boot, posture stated or not.

use nest_rs_authz::{AbilityBuilder, AbilityFactory, Action, Delete, Read};
use nest_rs_core::{AmbientValue, Layer, UnitContext, async_trait, injectable, module};
use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase, PrincipalClaim};
use nest_rs_http::HttpView;
use nest_rs_testing::TestApp;
use nest_rs_ws::{WsError, WsModule, gateway, messages};
use serde_json::json;

use super::{
    ActsAsTwoGuard, FirstGear, FirstGearHttp, OpenGuard, OpenRules, ReaderGuard, ReaderRules,
    SignedInGuard, assert_refused_at_the_request, gear, gears, rules_read,
};
use crate::widget::{self, Widget};
use crate::ws::message_as;

const PATH: &str = "/ws/guard/visitor";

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

#[gateway(path = "/ws/guard/visitor")]
struct VisitorGateway;

#[messages]
impl VisitorGateway {
    #[subscribe_message("open")]
    #[public(Delete, widget::Entity)]
    #[use_guards(AuthzGuard)]
    async fn open(&self) -> String {
        rules_read()
    }
}

#[module(imports = [WsModule], providers = [Rules, AuthzGuard, VisitorGateway])]
struct VisitorModule;

#[tokio::test]
async fn a_public_message_beside_the_ability_guard_reads_the_visitors_rules() {
    let app = TestApp::builder()
        .module::<VisitorModule>()
        .build_ws()
        .await
        .expect("a public message beside the ability guard boots");

    let open = message_as(&app, PATH, None, "open").await;
    assert_eq!(open["data"], "visitor may delete", "{open}");

    app.shutdown().await.expect("the transport stops cleanly");
}

#[gateway(path = "/ws/guard/gated")]
struct GatedAtTheUnitGateway;

#[messages]
impl GatedAtTheUnitGateway {
    #[subscribe_message("open")]
    #[public(Delete, widget::Entity)]
    #[use_guards(AuthzGuard)]
    async fn open(&self) -> String {
        rules_read()
    }

    #[subscribe_message("gated")]
    #[authorize(Read, widget::Entity)]
    #[use_guards(AuthzGuard)]
    async fn gated(&self) -> Result<String, WsError> {
        Ok("reached".to_owned())
    }
}

#[module(imports = [WsModule], providers = [Rules, AuthzGuard, GatedAtTheUnitGateway])]
struct GatedAtTheUnitModule;

/// The guard builds an ability at a `#[public]` message alone: a gated one reads what
/// its upgrade attached, so with nothing attaching it there every call would answer
/// `401`.
#[tokio::test]
async fn a_gated_message_whose_ability_guard_sits_at_the_unit_alone_refuses_the_boot() {
    assert_refused_at_the_request(
        TestApp::builder()
            .module::<GatedAtTheUnitModule>()
            .build_ws()
            .await,
        "GatedAtTheUnitGateway::gated",
    );
}

#[gateway(path = "/ws/guard/undeclared")]
struct UndeclaredAtTheUnitGateway;

#[messages]
impl UndeclaredAtTheUnitGateway {
    #[subscribe_message("open")]
    #[public(Delete, widget::Entity)]
    #[use_guards(AuthzGuard)]
    async fn open(&self) -> String {
        rules_read()
    }

    #[subscribe_message("listed")]
    #[use_guards(AuthzGuard)]
    async fn listed(&self) -> Result<String, WsError> {
        Ok("reached".to_owned())
    }
}

#[module(imports = [WsModule], providers = [Rules, AuthzGuard, UndeclaredAtTheUnitGateway])]
struct UndeclaredAtTheUnitModule;

/// A message stating no posture is gated by its guards, so the ability guard there reads
/// what its upgrade attached, as on an `#[authorize]` one.
#[tokio::test]
async fn a_message_stating_no_posture_whose_ability_guard_sits_at_the_unit_alone_refuses_the_boot()
{
    assert_refused_at_the_request(
        TestApp::builder()
            .module::<UndeclaredAtTheUnitModule>()
            .build_ws()
            .await,
        "UndeclaredAtTheUnitGateway::listed",
    );
}

/// Says who is calling at the upgrade, and decides no message.
#[injectable]
#[derive(Default, Layer)]
struct ActorGuard;

#[async_trait]
impl Guard for ActorGuard {
    fn phase(&self) -> GuardPhase {
        GuardPhase::Authentication
    }

    fn produced_principal(&self) -> Option<PrincipalClaim> {
        Some(PrincipalClaim::of::<Actor>())
    }

    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        cx.attach(Actor);
        Ok(())
    }
}

impl GuardFor<HttpView> for ActorGuard {}

#[gateway(path = "/ws/guard/unread")]
#[use_guards(ActorGuard, AuthzGuard)]
struct UnreadGateway;

#[messages]
impl UnreadGateway {
    #[subscribe_message("kick")]
    #[meta("a role")]
    async fn kick(&self) -> &'static str {
        "kicked"
    }
}

#[module(imports = [WsModule], providers = [Rules, ActorGuard, AuthzGuard, UnreadGateway])]
struct UnreadModule;

/// It decides the message and reads no `#[meta]`, so it stands in for no guard that may.
#[tokio::test]
async fn a_message_declaring_meta_the_ability_guard_alone_decides_refuses_the_boot() {
    let Err(refused) = TestApp::for_module::<UnreadModule>().await else {
        panic!("no guard deciding the message reads its role");
    };
    let refused = format!("{refused:#}");
    assert!(
        refused.contains("impl GuardFor<WsView> for ActorGuard {}"),
        "{refused}",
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

#[gateway(path = "/ws/guard/unnamed")]
#[use_guards(ActorGuard, AuthzGuard)]
struct UnnamedGateway;

#[messages]
impl UnnamedGateway {
    #[subscribe_message("whole")]
    #[authorize(Read, widget::Entity)]
    async fn whole(&self) -> Widget {
        gear()
    }

    #[subscribe_message("unnamed")]
    #[authorize(Read, widget::Entity)]
    #[use_guards(UnnamedGuard)]
    async fn unnamed(&self) -> Widget {
        gear()
    }

    #[subscribe_message("first")]
    #[authorize(Read, widget::Entity)]
    #[use_interceptors(FirstGear)]
    async fn first(&self) -> Vec<Widget> {
        gears()
    }

    #[subscribe_message("first_unnamed")]
    #[authorize(Read, widget::Entity)]
    #[use_guards(UnnamedGuard)]
    #[use_interceptors(FirstGear)]
    async fn first_unnamed(&self) -> Vec<Widget> {
        gears()
    }
}

#[module(
    imports = [WsModule],
    providers = [Rules, UnnamedRules, ActorGuard, AuthzGuard, UnnamedGuard, FirstGear, UnnamedGateway],
)]
struct UnnamedModule;

/// Its gateway's policy reads the name, and so does the message beside it.
#[tokio::test]
async fn a_column_a_message_s_policy_withholds_is_withheld_whatever_its_gateway_s_reads() {
    let app = TestApp::builder()
        .module::<UnnamedModule>()
        .build_ws()
        .await
        .expect("a message binding its own policy boots");

    let whole = message_as(&app, "/ws/guard/unnamed", None, "whole").await;
    assert_eq!(whole["data"]["name"], "gear", "{whole}");
    let unnamed = message_as(&app, "/ws/guard/unnamed", None, "unnamed").await;
    assert_eq!(unnamed["data"]["id"], 1, "{unnamed}");
    assert!(unnamed["data"]["name"].is_null(), "{unnamed}");

    app.shutdown().await.expect("the transport stops cleanly");
}

/// An ability narrowed around a message leaves the message's policy on, and never widens it.
#[tokio::test]
async fn an_ability_narrowed_around_a_message_only_narrows_it() {
    let app = TestApp::builder()
        .module::<UnnamedModule>()
        .build_ws()
        .await
        .expect("a message binding its own policy boots");

    for (event, name) in [("first", json!("gear")), ("first_unnamed", json!(null))] {
        let answer = message_as(&app, "/ws/guard/unnamed", None, event).await;
        assert_eq!(
            answer["data"],
            json!([{ "id": 1, "name": name }]),
            "{event}"
        );
    }

    app.shutdown().await.expect("the transport stops cleanly");
}

#[gateway(path = "/ws/guard/replayed")]
#[use_guards(SignedInGuard, ReaderGuard)]
struct ReplayedGateway;

#[messages]
impl ReplayedGateway {
    #[subscribe_message("own")]
    #[authorize(Read, widget::Entity)]
    async fn own(&self) -> Vec<Widget> {
        gears()
    }

    #[subscribe_message("replayed")]
    #[authorize(Read, widget::Entity)]
    #[use_guards(ActsAsTwoGuard)]
    #[force_guards(ReaderGuard)]
    async fn replayed(&self) -> Vec<Widget> {
        gears()
    }
}

#[module(
    imports = [WsModule],
    providers = [ReaderRules, SignedInGuard, ActsAsTwoGuard, ReaderGuard, ReplayedGateway],
)]
struct ReplayedModule;

/// As at a route: the reader the message names reads nothing the connection's may.
#[tokio::test]
async fn a_guard_replayed_at_a_message_under_another_principal_holds_the_rules_of_both() {
    let app = TestApp::builder()
        .module::<ReplayedModule>()
        .build_ws()
        .await
        .expect("a message replaying its ability guard boots");

    let own = message_as(&app, "/ws/guard/replayed", None, "own").await;
    assert_eq!(own["data"], json!([{ "id": 1, "name": "gear" }]), "{own}");
    let replayed = message_as(&app, "/ws/guard/replayed", None, "replayed").await;
    assert_eq!(replayed["data"], json!([]), "{replayed}");

    app.shutdown().await.expect("the transport stops cleanly");
}

#[gateway(path = "/ws/guard/given")]
struct GivenGateway;

#[messages]
impl GivenGateway {
    #[subscribe_message("listed")]
    #[public(Read, widget::Entity)]
    #[use_guards(OpenGuard)]
    async fn listed(&self) -> Vec<Widget> {
        gears()
    }
}

#[module(imports = [WsModule], providers = [OpenRules, OpenGuard, FirstGearHttp, GivenGateway])]
struct GivenModule;

/// No ability guard runs at the upgrade, so the rules given there wait for the message's.
#[tokio::test]
async fn rules_given_around_an_upgrade_hold_what_a_message_s_guard_attaches() {
    let app = TestApp::builder()
        .module::<GivenModule>()
        .build_ws()
        .await
        .expect("a public message beside its ability guard boots");

    let listed = message_as(&app, "/ws/guard/given", None, "listed").await;
    assert_eq!(
        listed["data"],
        json!([{ "id": 1, "name": "gear" }]),
        "{listed}"
    );

    app.shutdown().await.expect("the transport stops cleanly");
}
