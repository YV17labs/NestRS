//! An ability guard replayed on an operation where another guard named another principal: a route
//! reads as that principal, a field, a message and a tool as the request's.

use nest_rs_authz::{AbilityBuilder, AbilityFactory, AbilityGuard, Action, Read, current_ability};
use nest_rs_core::{AmbientValue, Layer, UnitContext, async_trait, injectable, module};
use nest_rs_graphql::{GraphqlModule, GraphqlView, operations, resolver};
use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase, PrincipalClaim};
use nest_rs_http::{EndpointGuards, HttpView, Json as HttpJson, controller, routes};
use nest_rs_mcp::{McpError, McpView, mcp, tools};
use nest_rs_testing::{TestApp, mcp::call_tool};
use nest_rs_ws::{WsModule, WsView, gateway, messages};

use crate::graphql::query;
use crate::widget;
use crate::ws::message_as;

#[derive(Clone)]
struct Member(i32);

impl AmbientValue for Member {}

macro_rules! names {
    ($guard:ident, $id:literal, $phase:ident) => {
        #[injectable]
        #[derive(Default, Layer)]
        struct $guard;

        #[async_trait]
        impl Guard for $guard {
            fn phase(&self) -> GuardPhase {
                GuardPhase::$phase
            }

            fn produced_principal(&self) -> Option<PrincipalClaim> {
                Some(PrincipalClaim::of::<Member>())
            }

            async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
                nest_rs_core::__private::set_actor_id("member");
                cx.attach(Member($id));
                Ok(())
            }
        }

        impl GuardFor<HttpView> for $guard {}
        impl GuardFor<GraphqlView> for $guard {}
        impl GuardFor<WsView> for $guard {}
        impl GuardFor<McpView> for $guard {}
    };
}
names!(ActsAsOne, 1, Authentication);
// Refused at boot in the authentication phase, after the request's ability guard.
names!(ActsAsTwo, 2, Authorization);

/// A member reads the widget of its number.
#[injectable]
#[derive(Default)]
struct MemberRules;

impl AbilityFactory for MemberRules {
    type Actor = Member;

    fn define(&self, member: &Member, ability: &mut AbilityBuilder) {
        ability
            .can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::Id, member.0));
    }
}

type MemberGuard = AbilityGuard<MemberRules>;

fn reads() -> String {
    let ability = current_ability().expect("the guard attached an ability");
    let read = [1, 2].map(|id| widget::Model {
        id,
        name: "gear".into(),
        secret: "s".into(),
    });
    let read: Vec<_> = read
        .iter()
        .filter(|gear| ability.can::<widget::Entity>(Action::Read, gear))
        .map(|gear| gear.id)
        .collect();
    format!("reads {read:?}")
}

#[controller(path = "/replayed")]
#[use_guards(ActsAsOne, MemberGuard)]
struct ReplayedController;

#[routes]
impl ReplayedController {
    #[get("/")]
    #[authorize(Read, widget::Entity)]
    #[use_guards(ActsAsTwo)]
    #[force_guards(MemberGuard)]
    async fn replayed(&self) -> HttpJson<String> {
        HttpJson(reads())
    }
}

#[resolver]
struct ReplayedResolver;

#[operations]
impl ReplayedResolver {
    #[query]
    #[authorize(Read, widget::Entity)]
    #[use_guards(ActsAsTwo)]
    #[force_guards(MemberGuard)]
    async fn replayed(&self) -> String {
        reads()
    }
}

#[gateway(path = "/ws/replayed")]
#[use_guards(ActsAsOne, MemberGuard)]
struct ReplayedGateway;

#[messages]
impl ReplayedGateway {
    #[subscribe_message("replayed")]
    #[authorize(Read, widget::Entity)]
    #[use_guards(ActsAsTwo)]
    #[force_guards(MemberGuard)]
    async fn replayed(&self) -> String {
        reads()
    }
}

#[mcp(path = "/mcp/replayed")]
#[derive(Clone, Default)]
struct ReplayedTool;

#[tools]
impl ReplayedTool {
    /// Which gears the caller reads.
    #[tool]
    #[authorize(Read, widget::Entity)]
    #[use_guards(ActsAsTwo)]
    #[force_guards(MemberGuard)]
    async fn replayed(&self) -> Result<String, McpError> {
        Ok(reads())
    }
}

#[module(
    imports = [GraphqlModule, WsModule],
    providers = [
        ActsAsOne, ActsAsTwo, MemberRules, MemberGuard,
        EndpointGuards<GraphqlView, (ActsAsOne, MemberGuard)>,
        EndpointGuards<McpView, (ActsAsOne, MemberGuard)>,
        ReplayedController, ReplayedResolver, ReplayedGateway, ReplayedTool,
    ],
)]
struct ReplayedModule;

#[tokio::test]
async fn a_replay_under_another_principal_changes_what_a_route_reads_and_no_other_edge() {
    let app = TestApp::builder()
        .module::<ReplayedModule>()
        .build_ws()
        .await
        .expect("a gateway replays its guard");
    let message = message_as(&app, "/ws/replayed", None, "replayed").await;
    assert!(message.to_string().contains("reads [1]"), "{message}");
    app.shutdown().await.expect("the app stops");

    let app = TestApp::for_module::<ReplayedModule>()
        .await
        .expect("the edges replay their guard");
    let route = app.http().get("/replayed/").send().await;
    route.assert_json("reads [2]").await;

    let field = query(&app, "", "{ replayed }").await;
    assert_eq!(field["data"]["replayed"], "reads [1]", "{field}");

    let tool = call_tool(app.http(), "/mcp/replayed", "replayed", None).await;
    assert!(tool.to_string().contains("reads [1]"), "{tool}");
}
