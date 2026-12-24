//! What `#[routes]` records and what its generated wrapper binds; the handlers
//! reuse the wrapper's local names, so compiling them is half the assertion.

use nest_rs_core::module;
use nest_rs_http::{ClientIp, Json, Method, Path, Query, controller, routes};
use nest_rs_testing::TestClient;
use serde::Deserialize;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct Probe {
    name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct Filter {
    limit: u32,
}

#[controller(path = "/hygiene")]
struct HygieneController {
    marker: &'static str,
}

impl Default for HygieneController {
    fn default() -> Self {
        Self {
            marker: "controller",
        }
    }
}

#[routes]
impl HygieneController {
    /// `body` is the wrapper's `RequestBody` local, which `ClientIp` reads after it.
    #[post("/body")]
    #[public]
    async fn body_named_body(&self, Json(body): Json<Probe>, ip: ClientIp) -> String {
        format!("{} {}", body.name, ip.ip)
    }

    /// `req` is the wrapper's `Request` local, which `Query` reads after it.
    #[get("/req/{req}")]
    #[public]
    async fn param_named_req(&self, Path(req): Path<String>, filter: Query<Filter>) -> String {
        format!("{req} {}", filter.0.limit)
    }

    /// `__ctrl` is the wrapper's `&Arc<Self>` local; `marker` proves the real
    /// instance is called.
    #[get("/ctrl/{value}")]
    #[public]
    async fn param_named_ctrl(&self, Path(__ctrl): Path<String>) -> String {
        format!("{} {__ctrl}", self.marker)
    }

    /// A response shaper re-forwards every parameter and binds `__out`,
    /// `__response` and `res` of its own.
    #[post("/shaped/{tag}")]
    #[public]
    #[http_code(201)]
    #[response_header("x-hygiene", "ok")]
    async fn shaped(
        &self,
        Json(__out): Json<Probe>,
        Path(__response): Path<String>,
        res: ClientIp,
    ) -> String {
        format!("{} {__response} {}", __out.name, res.ip)
    }
}

#[module(providers = [HygieneController])]
struct HygieneModule;

async fn boot() -> TestClient {
    crate::boot::<HygieneModule>().await
}

#[tokio::test]
async fn a_parameter_named_body_reaches_the_handler_and_leaves_later_extractors_intact() {
    let client = boot().await;
    let resp = client
        .post("/hygiene/body")
        .body_json(&serde_json::json!({ "name": "probe" }))
        .send()
        .await;
    resp.assert_status_is_ok();
    // `0.0.0.0` is `ClientIp::unknown()`: the test client has no peer socket.
    resp.assert_text("probe 0.0.0.0").await;
}

#[tokio::test]
async fn a_parameter_named_req_reaches_the_handler_and_leaves_later_extractors_intact() {
    let client = boot().await;
    let resp = client
        .get("/hygiene/req/alpha")
        .query("limit", &"7")
        .send()
        .await;
    resp.assert_status_is_ok();
    resp.assert_text("alpha 7").await;
}

#[tokio::test]
async fn a_parameter_named_ctrl_does_not_displace_the_controller_instance() {
    let client = boot().await;
    let resp = client.get("/hygiene/ctrl/beta").send().await;
    resp.assert_status_is_ok();
    resp.assert_text("controller beta").await;
}

#[tokio::test]
async fn the_collision_stays_closed_under_a_response_shaper() {
    let client = boot().await;
    let resp = client
        .post("/hygiene/shaped/tagged")
        .body_json(&serde_json::json!({ "name": "shaped" }))
        .send()
        .await;
    resp.assert_status(nest_rs_http::StatusCode::CREATED);
    resp.assert_header("x-hygiene", "ok");
    resp.assert_text("shaped tagged 0.0.0.0").await;
}

/// A controller whose dependencies this build compiles out, each with all its
/// injection emits, and whose own field says once what a lint says of its type.
#[controller(path = "/gated")]
struct GatedController {
    #[cfg(not(test))]
    #[inject]
    gone: Arc<NoSuchType>,
    #[cfg(not(test))]
    #[inject]
    gone_port: Option<Arc<dyn NoSuchTrait>>,
    #[expect(
        clippy::disallowed_types,
        reason = "what the lint finds twice is a bug"
    )]
    last: Option<multer::Error>,
    served: u8,
}

#[routes]
impl GatedController {
    #[get("/")]
    #[public]
    async fn served(&self) -> String {
        assert!(self.last.is_none());
        self.served.to_string()
    }
}

#[module(providers = [GatedController])]
struct GatedModule;

#[tokio::test]
async fn a_dependency_compiled_out_leaves_its_controller_serving() {
    let client = crate::boot::<GatedModule>().await;
    let resp = client.get("/gated").send().await;
    resp.assert_status_is_ok();
    resp.assert_text("0").await;
}

/// Method syntax on the route's `Arc<Controller>` finds this impl before it
/// derefs to the handler of the same name.
#[expect(
    dead_code,
    reason = "never called: the expansion calls the method by its path"
)]
trait NamedLikeATrait {
    fn named_like_a_trait(&self) -> String;
}

impl<T> NamedLikeATrait for std::sync::Arc<T> {
    fn named_like_a_trait(&self) -> String {
        "the trait on Arc".into()
    }
}

#[controller(path = "/shadowed")]
#[derive(Default)]
struct ShadowedController;

#[routes]
impl ShadowedController {
    #[get("/")]
    #[public]
    fn named_like_a_trait(&self) -> String {
        "the handler".into()
    }
}

#[module(providers = [ShadowedController])]
struct ShadowedModule;

#[tokio::test]
async fn a_route_calls_its_handler_and_not_a_trait_method_of_the_same_name_on_arc() {
    let client = crate::boot::<ShadowedModule>().await;
    let resp = client.get("/shadowed").send().await;
    resp.assert_status_is_ok();
    resp.assert_text("the handler").await;
}

#[controller(path = "/addresses", version = ["1", "2"])]
struct AddressController;

#[routes]
impl AddressController {
    #[get("/versioned")]
    #[public]
    #[version("1")]
    async fn versioned_one(&self) -> String {
        "one".into()
    }

    #[get("/versioned")]
    #[public]
    #[version("2")]
    async fn versioned_two(&self) -> String {
        "two".into()
    }

    #[get("/parcels/{id}")]
    #[public]
    async fn read_parcel(&self, Path(id): Path<String>) -> String {
        format!("read {id}")
    }

    #[delete("parcels/{id}/")]
    #[public]
    async fn drop_parcel(&self, Path(id): Path<String>) -> String {
        format!("dropped {id}")
    }

    #[get("/slashed/")]
    #[public]
    async fn slashed(&self) -> String {
        "slashed".into()
    }
}

#[module(providers = [AddressController])]
struct AddressModule;

#[tokio::test]
async fn one_route_in_two_versions_serves_each_version_with_its_own_handler() {
    let client = crate::boot::<AddressModule>().await;
    for (path, body) in [
        ("/v1/addresses/versioned", "one"),
        ("/v2/addresses/versioned", "two"),
    ] {
        let resp = client.get(path).send().await;
        resp.assert_status_is_ok();
        resp.assert_text(body).await;
    }
}

#[tokio::test]
async fn two_spellings_of_one_address_mount_one_node_serving_both_verbs() {
    let client = crate::boot::<AddressModule>().await;
    let read = client.get("/v1/addresses/parcels/7").send().await;
    read.assert_status_is_ok();
    read.assert_text("read 7").await;
    let dropped = client.delete("/v1/addresses/parcels/7").send().await;
    dropped.assert_status_is_ok();
    dropped.assert_text("dropped 7").await;
}

#[tokio::test]
async fn a_route_declared_with_a_trailing_slash_is_served_at_the_address_without_it() {
    let client = crate::boot::<AddressModule>().await;
    let resp = client.get("/v2/addresses/slashed").send().await;
    resp.assert_status_is_ok();
    resp.assert_text("slashed").await;
}

#[controller(path = "/orgs/{org}")]
struct MembersController;

#[routes]
impl MembersController {
    #[get("/members/{id}")]
    #[public]
    async fn member(&self, ids: Path<(String, String)>) -> String {
        let Path((org, id)) = ids;
        format!("{org}/{id}")
    }
}

#[module(providers = [MembersController])]
struct MembersModule;

#[tokio::test]
async fn a_parameter_in_the_controller_path_binds_before_the_route_s_own() {
    let bare = crate::boot::<MembersModule>().await;
    let prefixed = crate::boot_on::<MembersModule>(nest_rs_http::HttpConfig {
        global_prefix: Some("/api".into()),
        ..Default::default()
    })
    .await;
    for (client, path) in [
        (&bare, "/orgs/acme/members/7"),
        (&prefixed, "/api/orgs/acme/members/7"),
    ] {
        let resp = client.get(path).send().await;
        resp.assert_status_is_ok();
        resp.assert_text("acme/7").await;
    }
}

#[derive(Deserialize)]
struct Member {
    org: String,
    id: u64,
}

#[controller(path = "/teams/{org}")]
struct RosterController;

#[routes]
impl RosterController {
    #[get("/members/{id}")]
    #[public]
    async fn member(&self, ids: Path<(String, u64)>, Path(member): Path<Member>) -> String {
        let Path((org, id)) = ids;
        format!("{org}#{id} {}#{}", member.org, member.id)
    }
}

#[module(providers = [RosterController])]
struct RosterModule;

#[tokio::test]
async fn path_binds_by_position_and_name() {
    let client = crate::boot::<RosterModule>().await;
    let resp = client.get("/teams/a%2Fb+c/members/7").send().await;
    resp.assert_status_is_ok();
    resp.assert_text("a/b+c#7 a/b+c#7").await;
}

// A router that reads a path differently from `RoutePath::identity` fails here:
// one address is refused as two shapes of it, two addresses each answer.
#[tokio::test]
async fn a_route_identity_is_the_address_the_table_serves() {
    use nest_rs_codegen::__private::RoutePath;

    /// A template and a request it serves.
    type Probe = (&'static str, &'static str);
    // Two probes, and whether the macro calls them one address.
    let pairs: &[(Probe, Probe, bool)] = &[
        (("/t", "/t"), ("t", "/t"), true),
        (("/u", "/u"), ("/u/", "/u"), true),
        (("/a//b", "/a/b"), ("/a/b", "/a/b"), true),
        (("/q/{id}", "/q/7"), ("/q/{other}", "/q/8"), true),
        (("/@{handle}", "/@bob"), ("/@{name}", "/@ada"), true),
        (("/f/{*rest}", "/f/x/y"), ("/f/{*tail}", "/f/z"), true),
        (("/Users", "/Users"), ("/users", "/users"), false),
        (("/q/{id}", "/q/7"), ("/q/{id}/x", "/q/7/x"), false),
        (("/m/{id}", "/m/7"), ("/m/@{id}", "/m/@7"), false),
        (("/b/{{x}}", "/b/{x}"), ("/b/{x}", "/b/y"), false),
        (("/c/{*rest}", "/c/x/y"), ("/c/{id}", "/c/x"), false),
    ];

    for &((a, probe_a), (b, probe_b), same) in pairs {
        let parsed = |path: &str| RoutePath::parse(path).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(
            parsed(a).identity() == parsed(b).identity(),
            same,
            "the macro's reading of `{a}` and `{b}`",
        );

        let mounted = crate::routes::table_under(None, move |routes| {
            routes.route(Method::GET, a, crate::answering("a")).route(
                Method::GET,
                b,
                crate::answering("b"),
            );
        })
        .await;
        let table_says_one = match mounted {
            Err(_) => true,
            Ok(client) => {
                let mut answers = Vec::new();
                for probe in [probe_a, probe_b] {
                    // The edge trims a trailing slash before routing.
                    let trimmed = match probe.trim_end_matches('/') {
                        "" => "/",
                        trimmed => trimmed,
                    };
                    let resp = client.get(trimmed).send().await;
                    resp.assert_status_is_ok();
                    answers.push(resp.0.into_body().into_string().await.unwrap_or_default());
                }
                answers[0] == answers[1]
            }
        };
        assert_eq!(
            table_says_one, same,
            "the table's reading of `{a}` and `{b}`"
        );
    }
}

/// Each handler of `MethodsController` and the method it answers.
const METHODS: [(&str, Method); 6] = [
    ("read", Method::GET),
    ("create", Method::POST),
    ("replace", Method::PUT),
    ("remove", Method::DELETE),
    ("amend", Method::PATCH),
    ("events", Method::GET),
];

#[tokio::test]
async fn a_route_records_the_method_its_decorator_names() {
    let app = nest_rs_core::App::builder()
        .module::<crate::MethodsModule>()
        .build()
        .await
        .expect("the module boots");
    let controllers =
        nest_rs_core::Discovery::new(app.container()).meta::<nest_rs_http::HttpControllerMeta>();
    let recorded: Vec<(&str, Method)> = controllers[0]
        .meta
        .routes()
        .iter()
        .map(|route| (route.handler(), route.method().clone()))
        .collect();
    assert_eq!(recorded, METHODS, "`#[sse]` is a `GET`");
}
