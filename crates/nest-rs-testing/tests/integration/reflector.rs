//! `#[meta(...)]` + `Reflector`: guard reads route metadata (the `@Roles`
//! pattern), end-to-end through the HTTP harness; and one bound on the host reads
//! what each of its units declares, whichever edge serves it.

use nest_rs_core::{Layer, async_trait, injectable, module};
use nest_rs_guards::{Denial, Guard, GuardFor};
use nest_rs_http::StatusCode;
use nest_rs_http::{HttpView, controller, routes};
use nest_rs_testing::TestApp;

#[derive(Clone)]
struct RequiredRoles(&'static [&'static str]);

#[injectable]
#[derive(Default, Layer)]
struct RolesGuard;

#[async_trait]
impl Guard for RolesGuard {
    fn phase(&self) -> nest_rs_guards::GuardPhase {
        nest_rs_guards::GuardPhase::Authorization
    }

    async fn check_http(&self, cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        let required = cx
            .reflector()
            .get::<RequiredRoles>()
            .map(|r| r.0)
            .unwrap_or(&[]);
        let caller = HttpView::of(cx)?.request().header("x-role").unwrap_or("");
        (required.is_empty() || required.contains(&caller))
            .ok_or_else(|| Denial::forbidden("forbidden"))
    }

    async fn check(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<HttpView> for RolesGuard {}

#[controller(path = "/")]
struct AdminController;

#[routes]
impl AdminController {
    #[get("/admin")]
    #[use_guards(RolesGuard)]
    #[meta(RequiredRoles(&["admin"]))]
    async fn admin(&self) -> &'static str {
        "secret"
    }
}

#[module(providers = [RolesGuard, AdminController])]
struct AdminModule;

#[tokio::test]
async fn guard_allows_when_caller_role_matches_route_metadata() {
    let app = TestApp::for_module::<AdminModule>().await.expect("boots");
    let resp = app
        .http()
        .get("/admin")
        .header("x-role", "admin")
        .send()
        .await;
    resp.assert_status_is_ok();
    resp.assert_text("secret").await;
}

#[tokio::test]
async fn guard_rejects_when_caller_role_is_insufficient() {
    let app = TestApp::for_module::<AdminModule>().await.expect("boots");
    let resp = app
        .http()
        .get("/admin")
        .header("x-role", "user")
        .send()
        .await;
    resp.assert_status(StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn guard_rejects_when_role_header_is_absent() {
    let app = TestApp::for_module::<AdminModule>().await.expect("boots");
    let resp = app.http().get("/admin").send().await;
    resp.assert_status(StatusCode::FORBIDDEN);
}

/// The same two lines on every host: its guard on the struct, a role beside the method.
mod on_every_host {
    use nest_rs_core::{
        AmbientValue, Layer, UnitContext, UnitView, async_trait, injectable, module,
    };
    use nest_rs_graphql::async_graphql::Result as GqlResult;
    use nest_rs_graphql::{GraphqlModule, operations, resolver};
    use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor, GuardPhase};
    use nest_rs_http::{HttpView, controller, routes};
    use nest_rs_mcp::{McpError, mcp, tools};
    use nest_rs_testing::mcp::call_tool_statelessly;
    use nest_rs_testing::{TestApp, TestResponse};
    use nest_rs_ws::{WsModule, gateway, messages};

    /// The role a caller holds.
    struct Role(String);

    impl AmbientValue for Role {}

    /// Says who is calling, at the request.
    #[injectable]
    #[derive(Default, Layer)]
    struct CallerGuard;

    #[async_trait]
    impl Guard for CallerGuard {
        fn phase(&self) -> GuardPhase {
            GuardPhase::Authentication
        }

        async fn check_http(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            let role = HttpView::of(cx)?.request().header("authorization");
            if let Some(role) = role.map(str::to_owned) {
                cx.attach(Role(role));
            }
            Ok(())
        }

        async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            Ok(())
        }
    }

    /// The role a unit needs.
    struct Needs(&'static str);

    #[injectable]
    #[derive(Default, Layer)]
    struct RoleGuard;

    #[async_trait]
    impl Guard for RoleGuard {
        async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            let Some(Needs(needed)) = cx.reflector().get::<Needs>() else {
                return Ok(());
            };
            match cx.ambient::<Role>() {
                Some(role) if role.0 == *needed => Ok(()),
                _ => Err(Denial::forbidden("another role is required")),
            }
        }
    }

    impl<V: UnitView> GuardFor<V> for RoleGuard {}

    const KICKED: &str = "kicked";

    #[controller(path = "/room")]
    #[use_guards(RoleGuard)]
    struct RoomController;

    #[routes]
    impl RoomController {
        #[get("/")]
        #[meta(Needs("admin"))]
        async fn kick(&self) -> &'static str {
            KICKED
        }
    }

    #[resolver]
    #[use_guards(RoleGuard)]
    struct RoomResolver;

    #[operations]
    impl RoomResolver {
        #[query]
        #[public]
        #[meta(Needs("admin"))]
        async fn kick(&self) -> GqlResult<&'static str> {
            Ok(KICKED)
        }
    }

    #[mcp(path = "/mcp")]
    #[use_guards(RoleGuard)]
    #[derive(Clone)]
    struct RoomTool;

    #[tools]
    impl RoomTool {
        /// Kick.
        #[tool]
        #[meta(Needs("admin"))]
        async fn kick(&self) -> Result<String, McpError> {
            Ok(KICKED.to_owned())
        }
    }

    #[gateway(path = "/ws/room")]
    #[use_guards(RoleGuard)]
    struct RoomGateway;

    #[messages]
    impl RoomGateway {
        #[subscribe_message("kick")]
        #[meta(Needs("admin"))]
        async fn kick(&self) -> &'static str {
            KICKED
        }
    }

    #[module(
        imports = [GraphqlModule, WsModule],
        providers = [
            CallerGuard, RoleGuard, RoomController, RoomResolver, RoomTool, RoomGateway,
            GlobalGuards<(CallerGuard,)>,
        ],
    )]
    struct RoomApp;

    #[tokio::test]
    async fn a_guard_on_the_struct_reads_the_role_beside_the_method() {
        let app = TestApp::for_module::<RoomApp>().await.expect("boots");
        let sockets = TestApp::builder()
            .module::<RoomApp>()
            .build_ws()
            .await
            .expect("boots");

        let nothing = || serde_json::Value::Null;
        for (role, answered) in [("admin", KICKED), ("member", "FORBIDDEN")] {
            let http = app.http();
            let route = http.get("/room").header("authorization", role);
            let field = http
                .post("/graphql")
                .header("authorization", role)
                .body_json(&serde_json::json!({ "query": "{ kick }" }));
            let mut socket = sockets
                .socket("/ws/room")
                .header("authorization", role)
                .connect()
                .await;
            socket.send("kick", nothing()).await;

            let body =
                async |sent: TestResponse| sent.0.into_body().into_string().await.expect("a body");
            let tool = call_tool_statelessly(http, "/mcp", "kick", Some(role), &[], nothing());
            for (edge, answer) in [
                ("HTTP", body(route.send().await).await),
                ("GraphQL", body(field.send().await).await),
                ("MCP", tool.await),
                ("WS", socket.next_envelope().await.to_string()),
            ] {
                assert!(answer.contains(answered), "{edge}, as {role}: {answer}");
            }
        }
        sockets.close().await;
    }
}
