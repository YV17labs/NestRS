//! `src/registry.rs` + `src/composite.rs`: several `#[mcp]` hosts, one endpoint —
//! the capability's composition witness.

use std::sync::Arc;

use nest_rs_core::{Discovery, module};
use nest_rs_guards::GlobalGuards;
use nest_rs_http::HttpEndpointMeta;
use nest_rs_mcp::__private::hosts_on;
use nest_rs_mcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, CompleteRequestParams, CompleteResult,
    ContentBlock, GetPromptRequestParams, GetPromptResponse, GetPromptResult, Implementation,
    ListPromptsResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams, Prompt,
    PromptMessage, ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse,
    ReadResourceResult, Resource, ResourceContents, Role, ServerCapabilities, ServerConfig, Tool,
};
use nest_rs_mcp::rmcp;
use nest_rs_mcp::rmcp::serde_json::json;
use nest_rs_mcp::rmcp::{prompt, prompt_handler, prompt_router, tool, tool_handler, tool_router};
use nest_rs_mcp::service::{RequestContext, RoleServer};
use nest_rs_mcp::{
    DEFAULT_PATH, McpAccess, McpError, McpIdentity, McpModule, McpSetup, ServerHandler, mcp, tools,
};
use nest_rs_testing::mcp::{call_method, call_tool, initialize, open_session, result};
use nest_rs_testing::{LogCapture, TestApp};

/// Where a bare `#[mcp]` lands. Spelled out, not read from the crate: a test
/// computing it from the code's own source would pass through a change to it.
const SHARED: &str = "/mcp";

/// Stands in for a feature that serves tools only.
#[mcp]
#[derive(Clone)]
struct AlphaTool;

#[tool_router]
impl AlphaTool {
    #[tool(description = "Alpha's own tool.")]
    async fn alpha_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            "alpha here",
        )]))
    }
}

#[tool_handler]
impl ServerHandler for AlphaTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions("Alpha instructions.")
    }
}

/// Stands in for a feature that serves all three capabilities, so the merge is
/// exercised beyond `tools/call`.
#[mcp]
#[derive(Clone)]
struct BetaTool;

#[tool_router]
impl BetaTool {
    #[tool(description = "Beta's own tool.")]
    async fn beta_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            "beta here",
        )]))
    }
}

#[prompt_router]
impl BetaTool {
    #[prompt(description = "Beta's own prompt.")]
    async fn beta_prompt(&self) -> Result<GetPromptResult, McpError> {
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(
            Role::User,
            "beta prompt body",
        )]))
    }
}

#[tool_handler]
#[prompt_handler]
impl ServerHandler for BetaTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .enable_resources()
                .build(),
        )
        .with_instructions("Beta instructions.")
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult {
            resources: vec![Resource::new("beta://one", "Beta one")],
            ..ListResourcesResult::default()
        })
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        if request.uri != "beta://one" {
            return Err(McpError::resource_not_found("unknown resource", None));
        }
        Ok(ReadResourceResult::new(vec![ResourceContents::text("beta body", request.uri)]).into())
    }
}

#[module(imports = [crate::open_mcp()], providers = [AlphaTool])]
struct AlphaMcpModule;

#[module(providers = [BetaTool])]
struct BetaMcpModule;

#[module(imports = [AlphaMcpModule, BetaMcpModule])]
struct SharedEndpointApp;

async fn shared_app() -> TestApp {
    TestApp::for_module::<SharedEndpointApp>()
        .await
        .expect("two #[mcp] hosts on one path boot")
}

#[module(
    imports = [
        AlphaMcpModule,
        nest_rs_http::HttpModule::for_root(nest_rs_http::HttpConfig {
            shutdown_timeout: std::time::Duration::from_secs(1),
            ..nest_rs_http::HttpConfig::default()
        }),
    ],
)]
struct ShortWindowApp;

/// The sentence a mount files for a deadline the window cannot hold.
const OUTLASTS_THE_WINDOW: &str = "the operation timeout outlasts the shutdown window: an \
                                   operation admitted just before a stop can be cut unanswered";

#[tokio::test]
async fn an_operation_deadline_past_the_shutdown_window_is_said_once_per_endpoint_at_boot() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<ShortWindowApp>()
        .await
        .expect("a short window boots");

    let said = logs.expect_one(nest_rs_mcp::TARGET, OUTLASTS_THE_WINDOW);
    assert_eq!(said.level, "warn");
    assert_eq!(said.field("path").as_deref(), Some(SHARED));
    assert_eq!(said.field("operation_timeout_ms").as_deref(), Some("20000"));
    assert_eq!(said.field("shutdown_timeout_ms").as_deref(), Some("1000"));
    drop(app);
}

#[tokio::test]
async fn an_operation_deadline_inside_the_window_is_not_worth_a_word() {
    let logs = LogCapture::install();
    let _app = shared_app().await;
    assert!(
        logs.find(nest_rs_mcp::TARGET, OUTLASTS_THE_WINDOW)
            .is_empty()
    );
}

#[tokio::test]
async fn two_modules_on_one_path_share_a_single_mount() {
    let app = shared_app().await;

    let mounts = Discovery::new(app.container())
        .meta::<HttpEndpointMeta>()
        .into_iter()
        .filter(|discovered| discovered.meta.label() == "mcp")
        .count();
    assert_eq!(
        mounts, 1,
        "two hosts on one path attach exactly one endpoint — a second would be \
         the transport's duplicate-mount boot error",
    );

    let hosts = hosts_on(app.container(), SHARED);
    let names: Vec<&str> = hosts.iter().map(|meta| meta.host()).collect();
    assert_eq!(names, ["AlphaTool", "BetaTool"]);
}

#[tokio::test]
async fn both_tool_sets_answer_on_one_endpoint() {
    let app = shared_app().await;

    let alpha = call_tool(app.http(), SHARED, "alpha_ping", None).await;
    assert!(
        alpha.contains("alpha here"),
        "the first module's tool answers on the shared path: {alpha}",
    );

    let beta = call_tool(app.http(), SHARED, "beta_ping", None).await;
    assert!(
        beta.contains("beta here"),
        "the second module's tool answers on the *same* path: {beta}",
    );
}

#[tokio::test]
async fn tools_list_is_the_union_of_every_host() {
    let app = shared_app().await;
    let session = open_session(app.http(), SHARED, None).await;

    let body = call_method(app.http(), SHARED, &session, None, "tools/list", json!({})).await;
    let names: Vec<String> = result(&body)["result"]["tools"]
        .as_array()
        .expect("tools/list returns an array")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap_or_default().to_owned())
        .collect();

    assert!(
        names.contains(&"alpha_ping".to_owned()) && names.contains(&"beta_ping".to_owned()),
        "a client discovers both features' tools in one listing: {names:?}",
    );
}

#[tokio::test]
async fn prompts_and_resources_survive_the_merge() {
    let app = shared_app().await;
    let session = open_session(app.http(), SHARED, None).await;

    let prompts = call_method(
        app.http(),
        SHARED,
        &session,
        None,
        "prompts/list",
        json!({}),
    )
    .await;
    assert!(
        prompts.contains("beta_prompt"),
        "the prompt host's prompts are listed on the shared endpoint: {prompts}",
    );

    let resources = call_method(
        app.http(),
        SHARED,
        &session,
        None,
        "resources/read",
        json!({ "uri": "beta://one" }),
    )
    .await;
    assert!(
        resources.contains("beta body"),
        "a resource read is routed to the host that owns the URI: {resources}",
    );
}

const PROMPTS: &str = "/mcp/prompts";

#[mcp(path = "/mcp/prompts")]
#[derive(Clone, Default)]
struct OpeningPromptTool;

#[tools]
impl OpeningPromptTool {
    /// Open a note.
    #[prompt]
    #[public]
    async fn opening(&self) -> Result<GetPromptResult, McpError> {
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(
            Role::User,
            "opening body",
        )]))
    }
}

#[mcp(path = "/mcp/prompts")]
#[derive(Clone, Default)]
struct ClosingPromptTool;

#[tools]
impl ClosingPromptTool {
    /// Close a note.
    #[prompt]
    #[public]
    async fn closing(&self) -> Result<GetPromptResult, McpError> {
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(
            Role::User,
            "closing body",
        )]))
    }
}

#[module(imports = [crate::open_mcp()], providers = [OpeningPromptTool, ClosingPromptTool])]
struct PromptsApp;

/// rmcp's refusal of a prompt its host does not declare is no answer for the
/// path: the next host serves its own, and a prompt no host declares is
/// refused by kind, listing every host's prompts and never the name sent.
#[tokio::test]
async fn a_prompt_reaches_its_host_past_another_host_s_refusal() {
    let app = TestApp::for_module::<PromptsApp>()
        .await
        .expect("two prompt hosts on one path boot");
    let session = open_session(app.http(), PROMPTS, None).await;
    let get = |name: &'static str| {
        call_method(
            app.http(),
            PROMPTS,
            &session,
            None,
            "prompts/get",
            json!({ "name": name }),
        )
    };

    let closing = get("closing").await;
    assert!(closing.contains("closing body"), "{closing}");

    let unknown = get("marked-prompt").await;
    assert!(!unknown.contains("marked"), "{unknown}");
    let refused = result(&unknown);
    assert_eq!(refused["error"]["code"], json!(-32602), "{refused}");
    assert_eq!(
        refused["error"]["data"]["available_prompts"],
        json!(["opening", "closing"]),
        "{refused}"
    );
}

/// One `#[tools]` host on `$path` serving the prompt `$name`, whose body
/// answers `$answer`.
macro_rules! prompt_host {
    ($host:ident, $path:literal, $name:ident, $answer:expr) => {
        #[mcp(path = $path)]
        #[derive(Clone, Default)]
        struct $host;

        #[tools]
        impl $host {
            /// A note.
            #[prompt]
            #[public]
            async fn $name(&self) -> Result<GetPromptResult, McpError> {
                $answer
            }
        }
    };
}

/// Its prompt is gone: what a host serving it answers, in a code that also
/// means *not found*.
fn the_note_is_gone(note: &str) -> Result<GetPromptResult, McpError> {
    Err(McpError::resource_not_found(
        format!("the {note} note is gone"),
        None,
    ))
}

fn opening_note() -> Result<GetPromptResult, McpError> {
    Ok(GetPromptResult::new(vec![PromptMessage::new_text(
        Role::User,
        "opening body",
    )]))
}

const NOTES: &str = "/mcp/notes";

prompt_host!(NotesOpeningTool, "/mcp/notes", opening, opening_note());
prompt_host!(
    NotesClosingTool,
    "/mcp/notes",
    closing,
    the_note_is_gone("closing")
);

/// Writes rmcp's handler by hand, with no `prompt_router()`: the mount's index
/// cannot read it, so its own listing says what it serves.
#[mcp(path = "/mcp/notes")]
#[derive(Clone)]
struct DraftNotesTool;

impl ServerHandler for DraftNotesTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_prompts().build())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult::with_all_items(vec![Prompt::new(
            "draft",
            Some("A draft."),
            None,
        )]))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        match request.name.as_str() {
            "draft" => Err(McpError::resource_not_found("the draft note is gone", None)),
            _ => Err(McpError::method_not_found::<
                rmcp::model::GetPromptRequestMethod,
            >()),
        }
    }
}

#[module(imports = [crate::open_mcp()], providers = [NotesOpeningTool, NotesClosingTool, DraftNotesTool])]
struct NotesApp;

const NOTES_REVERSED: &str = "/mcp/notes-reversed";

prompt_host!(
    ReversedClosing,
    "/mcp/notes-reversed",
    closing,
    the_note_is_gone("closing")
);
prompt_host!(
    ReversedOpening,
    "/mcp/notes-reversed",
    opening,
    opening_note()
);

#[module(imports = [crate::open_mcp()], providers = [ReversedClosing, ReversedOpening])]
struct ReversedNotesApp;

/// `prompts/get` on `path`, answered through `session`.
async fn get_prompt(app: &TestApp, path: &str, session: &str, name: &str) -> serde_json::Value {
    result(
        &call_method(
            app.http(),
            path,
            session,
            None,
            "prompts/get",
            json!({ "name": name }),
        )
        .await,
    )
}

/// A prompt is answered by the host declaring it, whatever that host says —
/// a code meaning *not found* included, which another host's refusal used to
/// outrank — and in either host order; a host the mount's index cannot read
/// is asked through its own listing.
#[tokio::test]
async fn a_prompt_is_answered_by_the_host_declaring_it_whatever_it_answers() {
    let app = TestApp::for_module::<NotesApp>()
        .await
        .expect("three prompt hosts on one path boot");
    let session = open_session(app.http(), NOTES, None).await;

    let opening = get_prompt(&app, NOTES, &session, "opening").await;
    assert!(opening.to_string().contains("opening body"), "{opening}");
    for (name, said) in [
        ("closing", "the closing note is gone"),
        ("draft", "the draft note is gone"),
    ] {
        let answered = get_prompt(&app, NOTES, &session, name).await;
        assert_eq!(answered["error"]["code"], json!(-32002), "{answered}");
        assert_eq!(answered["error"]["message"], json!(said), "{answered}");
    }

    let unknown = get_prompt(&app, NOTES, &session, "marked-prompt").await;
    assert!(!unknown.to_string().contains("marked"), "{unknown}");
    assert_eq!(unknown["error"]["code"], json!(-32602), "{unknown}");
    assert_eq!(
        unknown["error"]["data"]["available_prompts"],
        json!(["opening", "closing", "draft"]),
        "every host's prompts, as prompts/list on the path lists them: {unknown}",
    );

    let reversed = TestApp::for_module::<ReversedNotesApp>()
        .await
        .expect("two prompt hosts on one path boot");
    let session = open_session(reversed.http(), NOTES_REVERSED, None).await;
    let closing = get_prompt(&reversed, NOTES_REVERSED, &session, "closing").await;
    assert_eq!(
        closing["error"]["message"],
        json!("the closing note is gone"),
        "{closing}"
    );
}

const TASKS: &str = "/mcp/tasks";
task_host!(FirstTasksTool, "/mcp/tasks", "start_first");
task_host!(SecondTasksTool, "/mcp/tasks", "start_second");

#[module(imports = [crate::open_mcp()], providers = [FirstTasksTool, SecondTasksTool])]
struct TasksApp;

const LONE_TASKS: &str = "/mcp/lone-tasks";
task_host!(LoneTasksTool, "/mcp/lone-tasks", "start_lone");

#[module(imports = [crate::open_mcp()], providers = [LoneTasksTool])]
struct LoneTasksApp;

/// rmcp's `TaskManager` refuses a task it does not hold as `unknown task:
/// <id>`, the id the client sent: it is answered by kind on every `tasks/*`
/// method, through a lone host or several.
#[tokio::test]
async fn a_task_no_host_holds_is_refused_without_its_id() {
    let shared = TestApp::for_module::<TasksApp>()
        .await
        .expect("two task hosts on one path boot");
    let lone = TestApp::for_module::<LoneTasksApp>()
        .await
        .expect("a task host boots");
    for (app, path) in [(&shared, TASKS), (&lone, LONE_TASKS)] {
        let session = crate::tasks_session(app, path, None).await;
        for (method, params) in [
            ("tasks/get", json!({ "taskId": "marked-task" })),
            (
                "tasks/update",
                json!({ "taskId": "marked-task", "inputResponses": {} }),
            ),
            ("tasks/cancel", json!({ "taskId": "marked-task" })),
        ] {
            let body = call_method(app.http(), path, &session, None, method, params).await;
            assert!(!body.contains("marked"), "{path} {method}: {body}");
            let refused = result(&body);
            assert_eq!(refused["error"]["code"], json!(-32602), "{refused}");
            assert_eq!(
                refused["error"]["message"],
                json!("unknown task"),
                "{refused}"
            );
            assert_eq!(
                refused["error"]["data"],
                json!({ "code": "NOT_FOUND" }),
                "{refused}"
            );
        }
    }
}

/// A host refusing a task it does not hold is no answer for the path: the
/// host holding it answers.
#[tokio::test]
async fn a_task_reaches_the_host_holding_it_past_another_host_s_refusal() {
    let app = TestApp::for_module::<TasksApp>()
        .await
        .expect("two task hosts on one path boot");
    let session = crate::tasks_session(&app, TASKS, None).await;
    let started = result(
        &call_method(
            app.http(),
            TASKS,
            &session,
            None,
            "tools/call",
            json!({ "name": "start_second", "arguments": {} }),
        )
        .await,
    );
    let task = started["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("the started task's id: {started}"))
        .to_owned();

    let got = result(
        &call_method(
            app.http(),
            TASKS,
            &session,
            None,
            "tasks/get",
            json!({ "taskId": task }),
        )
        .await,
    );
    assert_eq!(got["result"]["taskId"], json!(task), "{got}");
}

/// Two hosts on `$path`: `$none` serves no method a test asks — rmcp's
/// `-32601`, as a host written without them answers — and `$all` serves each,
/// refusing a resource and a logger it does not hold and answering an empty
/// completion.
macro_rules! serving_hosts {
    ($path:literal, $none:ident, $all:ident) => {
        #[mcp(path = $path)]
        #[derive(Clone)]
        struct $none;

        impl ServerHandler for $none {}

        #[mcp(path = $path)]
        #[derive(Clone)]
        struct $all;

        impl ServerHandler for $all {
            async fn complete(
                &self,
                _request: CompleteRequestParams,
                _context: RequestContext<RoleServer>,
            ) -> Result<CompleteResult, McpError> {
                Ok(CompleteResult::default())
            }

            async fn read_resource(
                &self,
                _request: ReadResourceRequestParams,
                _context: RequestContext<RoleServer>,
            ) -> Result<ReadResourceResponse, McpError> {
                Err(McpError::resource_not_found("unknown resource", None))
            }

            #[expect(
                deprecated,
                reason = "rmcp still routes the deprecated methods for legacy protocol versions"
            )]
            async fn set_level(
                &self,
                _request: rmcp::model::SetLevelRequestParams,
                _context: RequestContext<RoleServer>,
            ) -> Result<(), McpError> {
                Err(McpError::resource_not_found("unknown logger", None))
            }
        }
    };
}

const SERVING_LAST: &str = "/mcp/serving-last";
serving_hosts!(
    "/mcp/serving-last",
    ServingNoneFirstTool,
    ServingAllLastTool
);

#[module(imports = [crate::open_mcp()], providers = [ServingNoneFirstTool, ServingAllLastTool])]
struct ServingLastApp;

const SERVING_FIRST: &str = "/mcp/serving-first";
serving_hosts!(
    "/mcp/serving-first",
    ServingNoneLastTool,
    ServingAllFirstTool
);

#[module(imports = [crate::open_mcp()], providers = [ServingAllFirstTool, ServingNoneLastTool])]
struct ServingFirstApp;

/// A host that does not serve a method (`-32601`) never answers for one that
/// does, in either host order: a resource or a logger the serving host
/// refuses is its refusal, and its empty completion the answer.
#[tokio::test]
async fn a_host_serving_no_method_never_answers_for_one_serving_it() {
    let serving_last = TestApp::for_module::<ServingLastApp>()
        .await
        .expect("two hosts on one path boot");
    let serving_first = TestApp::for_module::<ServingFirstApp>()
        .await
        .expect("two hosts on one path boot");
    assert_eq!(
        hosts_on(serving_first.container(), SERVING_FIRST)
            .iter()
            .map(|meta| meta.host())
            .collect::<Vec<_>>(),
        ["ServingAllFirstTool", "ServingNoneLastTool"],
    );
    for (app, path) in [
        (&serving_last, SERVING_LAST),
        (&serving_first, SERVING_FIRST),
    ] {
        let session = open_session(app.http(), path, None).await;
        let session = session.as_str();
        let call = |method: &'static str, params: serde_json::Value| async move {
            result(&call_method(app.http(), path, session, None, method, params).await)
        };

        for (method, params, said) in [
            (
                "resources/read",
                json!({ "uri": "serving://gone" }),
                "unknown resource",
            ),
            (
                "logging/setLevel",
                json!({ "level": "info" }),
                "unknown logger",
            ),
        ] {
            let refused = call(method, params).await;
            assert_eq!(
                refused["error"]["code"],
                json!(-32002),
                "{path} {method}: {refused}"
            );
            assert_eq!(
                refused["error"]["message"],
                json!(said),
                "{path} {method}: {refused}"
            );
        }
        let completed = call(
            "completion/complete",
            json!({
                "ref": { "type": "ref/prompt", "name": "any" },
                "argument": { "name": "a", "value": "" },
            }),
        )
        .await;
        assert_eq!(
            completed["result"]["completion"]["values"],
            json!([]),
            "{path}: {completed}"
        );
    }
}

#[tokio::test]
async fn initialize_advertises_the_union_of_capabilities_and_instructions() {
    let app = shared_app().await;
    let body = initialize(app.http(), SHARED, None).await;

    let advertised = &result(&body)["result"];
    assert!(
        advertised["capabilities"]["tools"].is_object()
            && advertised["capabilities"]["prompts"].is_object()
            && advertised["capabilities"]["resources"].is_object(),
        "a capability any host serves is a capability the endpoint serves: {advertised}",
    );

    let instructions = advertised["instructions"].as_str().unwrap_or_default();
    assert!(
        instructions.contains("Alpha instructions.") && instructions.contains("Beta instructions."),
        "both hosts' instructions reach the one blurb a client reads: {instructions:?}",
    );
}

/// The app naming itself once, for every endpoint no host on it refines.
fn app_identity() -> McpSetup {
    McpModule::for_root(McpIdentity {
        name: Some("composition-witness".into()),
        version: Some("9.9.9".into()),
        title: Some("Composition witness".into()),
        instructions: Some("Endpoint instructions.".into()),
        ..Default::default()
    })
}

#[module(imports = [AlphaMcpModule, BetaMcpModule, app_identity()])]
struct DeclaredEndpointApp;

#[tokio::test]
async fn the_app_identity_is_what_a_shared_endpoint_reports() {
    let app = TestApp::for_module::<DeclaredEndpointApp>()
        .await
        .expect("a named app boots");

    let body = initialize(app.http(), SHARED, None).await;
    let advertised = &result(&body)["result"];

    assert_eq!(
        advertised["serverInfo"]["name"].as_str(),
        Some("composition-witness"),
        "the endpoint reports the app's name, not whichever host `imports` listed \
         first: {advertised}",
    );
    assert_eq!(
        advertised["serverInfo"]["version"].as_str(),
        Some("9.9.9"),
        "…at the app's own version: {advertised}",
    );
    assert_eq!(
        advertised["serverInfo"]["title"].as_str(),
        Some("Composition witness"),
    );

    assert_eq!(
        advertised["instructions"].as_str(),
        Some("Endpoint instructions."),
        "the app's instructions *replace* the hosts' own blurbs — on a shared \
         endpoint no host can see the whole, so nobody speaks for it but the \
         app: {advertised}",
    );

    assert!(
        advertised["capabilities"]["tools"].is_object()
            && advertised["capabilities"]["prompts"].is_object()
            && advertised["capabilities"]["resources"].is_object(),
        "identity is declared, capabilities stay observed — a declaration cannot \
         claim a surface no host serves, nor hide one: {advertised}",
    );
}

#[tokio::test]
async fn declaring_an_identity_changes_nothing_about_routing() {
    let app = TestApp::for_module::<DeclaredEndpointApp>()
        .await
        .expect("a named app boots");

    let alpha = call_tool(app.http(), SHARED, "alpha_ping", None).await;
    let beta = call_tool(app.http(), SHARED, "beta_ping", None).await;
    assert!(
        alpha.contains("alpha here") && beta.contains("beta here"),
        "both hosts still answer under the declared endpoint: {alpha} / {beta}",
    );
}

const OWNED: &str = "/mcp/owned";

/// Renames its endpoint; the version and instructions stay the app's.
#[mcp(path = "/mcp/owned", name = "witness-owned")]
#[derive(Clone)]
struct OwnedTool;

#[tool_router]
impl OwnedTool {
    #[tool(description = "The tool of a self-framing endpoint.")]
    async fn owned_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("owned")]))
    }
}

#[tool_handler]
impl ServerHandler for OwnedTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions("Host blurb nobody should read.")
    }
}

#[module(imports = [crate::open_mcp()], providers = [OwnedTool])]
struct OwnedMcpModule;

#[module(imports = [OwnedMcpModule, app_identity()])]
struct OwnedEndpointApp;

#[tokio::test]
async fn a_host_declares_its_own_endpoint_and_inherits_the_rest() {
    let app = TestApp::for_module::<OwnedEndpointApp>()
        .await
        .expect("a self-declaring host boots");

    let body = initialize(app.http(), OWNED, None).await;
    let advertised = &result(&body)["result"];

    assert_eq!(
        advertised["serverInfo"]["name"].as_str(),
        Some("witness-owned"),
        "the host's own name wins for its endpoint: {advertised}",
    );
    assert_eq!(
        advertised["serverInfo"]["version"].as_str(),
        Some("9.9.9"),
        "…while the version stays the app's, which is the only place that knows \
         it: {advertised}",
    );
    assert_eq!(
        advertised["serverInfo"]["title"].as_str(),
        Some("Composition witness"),
        "a field the host left out keeps the app's: {advertised}",
    );
    assert_eq!(
        advertised["instructions"].as_str(),
        Some("Endpoint instructions."),
        "…and the app's instructions reach it too, replacing the host's own \
         blurb rather than being appended to it: {advertised}",
    );
}

/// An endpoint nobody named reports the binary's package, as `#[nest_rs::main]`
/// and the harness publish it — never the SDK's own name, and with no word at
/// boot.
#[tokio::test]
async fn an_endpoint_nobody_named_reports_the_binarys_name_and_version() {
    let logs = LogCapture::install();
    let app = shared_app().await;
    assert!(
        logs.find("nest_rs::mcp", SDK_DEFAULT_IDENTITY).is_empty()
            && logs.find("nest_rs::mcp", UNDECLARED_IDENTITY).is_empty(),
        "the binary named it: {:#?}",
        logs.events(),
    );
    let body = initialize(app.http(), SHARED, None).await;
    let advertised = &result(&body)["result"];

    assert_eq!(
        advertised["serverInfo"]["name"].as_str(),
        Some(env!("CARGO_PKG_NAME")),
        "{advertised}",
    );
    assert_eq!(
        advertised["serverInfo"]["version"].as_str(),
        Some(env!("CARGO_PKG_VERSION")),
        "{advertised}",
    );
    assert_eq!(
        advertised["serverInfo"]["description"].as_str(),
        Some(env!("CARGO_PKG_DESCRIPTION")),
        "{advertised}",
    );
}

/// The `server/discover` request of a stateless client, which opens no session.
async fn discover(client: &nest_rs_testing::TestClient, path: &str) -> String {
    let version = nest_rs_mcp::model::ProtocolVersion::LATEST;
    nest_rs_testing::mcp::post_message_with(
        client,
        path,
        None,
        None,
        &[
            ("mcp-protocol-version", version.as_str()),
            ("mcp-method", "server/discover"),
        ],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": {
                "io.modelcontextprotocol/protocolVersion": version.as_str(),
                "io.modelcontextprotocol/clientInfo": { "name": "nest-rs-testing", "version": "0" },
                "io.modelcontextprotocol/clientCapabilities": {},
            } },
        }),
    )
    .await
    .0
    .into_body()
    .into_string()
    .await
    .expect("a discover response body")
}

/// A lone host is served verbatim but for the name nobody gave it: over
/// `initialize` and `discover`, the endpoint reports the binary's package.
#[tokio::test]
async fn a_lone_host_nobody_named_reports_the_binarys_name_and_version() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<AlphaOnlyApp>()
        .await
        .expect("one host boots");
    assert!(
        logs.find("nest_rs::mcp", SDK_DEFAULT_IDENTITY).is_empty(),
        "the binary named it: {:#?}",
        logs.events(),
    );

    let body = initialize(app.http(), SHARED, None).await;
    let initialized = &result(&body)["result"]["serverInfo"];
    let body = discover(app.http(), SHARED).await;
    let discovered = &result(&body)["result"]["_meta"]["io.modelcontextprotocol/serverInfo"];

    for (method, info) in [("initialize", initialized), ("discover", discovered)] {
        assert_eq!(
            (info["name"].as_str(), info["version"].as_str()),
            (
                Some(env!("CARGO_PKG_NAME")),
                Some(env!("CARGO_PKG_VERSION"))
            ),
            "{method}: {info}",
        );
    }
}

/// No app identity declared, so the host's name stands on the binary's version.
#[module(imports = [OwnedMcpModule])]
struct UnbackedNameApp;

#[tokio::test]
async fn a_host_naming_its_endpoint_stands_on_the_binarys_version() {
    let app = TestApp::for_module::<UnbackedNameApp>()
        .await
        .expect("the binary's version backs the host's name");
    let body = initialize(app.http(), OWNED, None).await;
    let advertised = &result(&body)["result"];

    assert_eq!(
        advertised["serverInfo"]["name"].as_str(),
        Some("witness-owned")
    );
    assert_eq!(
        advertised["serverInfo"]["version"].as_str(),
        Some(env!("CARGO_PKG_VERSION")),
        "{advertised}",
    );
}

/// Names nothing, so the app's own declaration is what is refused.
#[mcp(path = "/mcp/unbacked")]
#[derive(Clone)]
struct UnclaimingTool;

#[tool_router]
impl UnclaimingTool {
    #[tool(description = "Answers.")]
    async fn unbacked_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("pong")]))
    }
}

#[tool_handler]
impl ServerHandler for UnclaimingTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[module(imports = [
    McpModule::for_root((McpAccess::Public, McpIdentity {
        name: Some("witness-app".into()),
        ..Default::default()
    })),
], providers = [UnclaimingTool])]
struct LoneNameApp;

#[module(imports = [
    McpModule::for_root((McpAccess::Public, McpIdentity {
        version: Some("1.2.3".into()),
        ..Default::default()
    })),
], providers = [UnclaimingTool])]
struct LoneVersionApp;

/// With no binary, a lone field of the app's says who stated it and what to
/// write: no host stated this one.
#[tokio::test]
async fn an_apps_lone_name_and_lone_version_fail_boot_naming_the_app() {
    let Err(err) = nest_rs_core::App::builder()
        .module::<LoneNameApp>()
        .build()
        .await
    else {
        panic!("a name with no version anywhere must not boot");
    };
    let err = format!("{err:#}");
    assert!(
        err.contains("The app's McpIdentity") && err.contains("witness-app"),
        "{err}"
    );
    assert!(!err.contains("<none>"), "{err}");

    let Err(err) = nest_rs_core::App::builder()
        .module::<LoneVersionApp>()
        .build()
        .await
    else {
        panic!("a version with no name anywhere must not boot");
    };
    let err = format!("{err:#}");
    assert!(err.contains("/mcp/unbacked"), "{err}");
    assert!(err.contains("McpIdentity {"), "{err}");
}

/// A process no `#[nest_rs::main]` nor harness named — a container built by
/// hand — has no version behind a host's name.
#[tokio::test]
async fn a_name_with_no_version_behind_it_fails_boot() {
    let err = match nest_rs_core::App::builder()
        .module::<UnbackedNameApp>()
        .build()
        .await
    {
        Ok(_) => panic!("a named endpoint with no version anywhere must not boot"),
        Err(err) => format!("{err:#}"),
    };

    assert!(
        err.contains("OwnedTool") && err.contains("witness-owned"),
        "the failure names the host and what it called itself: {err}",
    );
    assert!(
        err.contains("McpIdentity {"),
        "…and carries the remedy at the seam that fixes it: {err}",
    );
}

/// A peer of `OwnedTool` on the same path, also declaring.
#[mcp(path = "/mcp/owned", name = "witness-contender")]
#[derive(Clone)]
struct ContendingTool;

#[tool_router]
impl ContendingTool {
    #[tool(description = "A peer that also wants to name the endpoint.")]
    async fn contending_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            "contending",
        )]))
    }
}

#[tool_handler]
impl ServerHandler for ContendingTool {}

#[module(providers = [ContendingTool])]
struct ContendingMcpModule;

#[module(imports = [OwnedMcpModule, ContendingMcpModule, app_identity()])]
struct ContestedDeclarationApp;

#[tokio::test]
async fn two_hosts_declaring_one_endpoint_fail_boot() {
    let err = match TestApp::for_module::<ContestedDeclarationApp>().await {
        Ok(_) => panic!("two hosts naming one endpoint must not boot"),
        Err(err) => format!("{err:#}"),
    };

    assert!(
        err.contains("OwnedTool") && err.contains("ContendingTool"),
        "the failure names both claimants: {err}",
    );
    assert!(err.contains(OWNED), "…and the endpoint they contest: {err}",);
}

#[module(imports = [app_identity()])]
struct OrphanDeclarationApp;

#[tokio::test]
async fn an_identity_no_host_serves_fails_boot() {
    let err = match TestApp::for_module::<OrphanDeclarationApp>().await {
        Ok(_) => panic!("an identity declared with no host at all must not boot"),
        Err(err) => format!("{err:#}"),
    };

    assert!(
        err.contains("no #[mcp] host"),
        "the failure says the declaration reaches nothing: {err}",
    );
}

/// A second `for_root` naming another identity: an app reports one
/// `serverInfo`, so the boot refuses before any transport configures.
#[module(imports = [
    AlphaMcpModule,
    app_identity(),
    McpModule::for_root(McpIdentity {
        name: Some("second-witness".into()),
        version: Some("0.0.1".into()),
        ..Default::default()
    }),
])]
struct ContestedServerApp;

#[tokio::test]
async fn two_server_identities_fail_the_boot_naming_both_imports() {
    let Err(refused) = nest_rs_core::App::builder()
        .module::<ContestedServerApp>()
        .build()
        .await
    else {
        panic!("two server identities must not boot");
    };
    let contested = refused
        .downcast_ref::<nest_rs_core::ContestedDeclarationError>()
        .unwrap_or_else(|| panic!("refused as a contest, before any transport: {refused:#}"));
    assert_eq!(contested.type_name, std::any::type_name::<McpIdentity>());
    assert_eq!(
        contested.first,
        "`app_identity(..)` at `imports[1]` of `ContestedServerApp`"
    );
    assert_eq!(
        contested.second,
        "`McpModule::for_root(..)` at `imports[2]` of `ContestedServerApp`"
    );
    let said = format!("{refused:#}");
    assert!(
        !said.contains("composition-witness") && !said.contains("second-witness"),
        "the refusal names the imports, never the values: {said}",
    );
}

/// One pin, one site: the same identity imported twice is still declared
/// twice.
#[module(imports = [AlphaMcpModule, app_identity(), app_identity()])]
struct RepeatedServerApp;

#[tokio::test]
async fn the_same_identity_declared_twice_fails_the_boot_naming_both_imports() {
    let Err(refused) = nest_rs_core::App::builder()
        .module::<RepeatedServerApp>()
        .build()
        .await
    else {
        panic!("one identity declared at two sites must not boot");
    };
    let contested = refused
        .downcast_ref::<nest_rs_core::ContestedDeclarationError>()
        .unwrap_or_else(|| panic!("refused as a contest: {refused:#}"));
    assert_eq!(
        (contested.first.as_str(), contested.second.as_str()),
        (
            "`app_identity(..)` at `imports[1]` of `RepeatedServerApp`",
            "`app_identity(..)` at `imports[2]` of `RepeatedServerApp`",
        )
    );
}

/// `/mcp/` and `/mcp` are one endpoint, mounted once.
#[mcp(path = "/mcp/")]
#[derive(Clone)]
struct TrailingSlashTool;

#[tool_router]
impl TrailingSlashTool {
    #[tool(description = "A tool whose path was written with a trailing slash.")]
    async fn trailing_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            "trailing",
        )]))
    }
}

#[tool_handler]
impl ServerHandler for TrailingSlashTool {}

#[module(providers = [TrailingSlashTool])]
struct TrailingSlashModule;

#[module(imports = [AlphaMcpModule, TrailingSlashModule])]
struct TrailingSlashApp;

#[tokio::test]
async fn a_trailing_slash_names_the_same_endpoint() {
    let app = TestApp::for_module::<TrailingSlashApp>()
        .await
        .expect("a path written with a trailing slash boots rather than panicking");

    let names: Vec<&str> = hosts_on(app.container(), SHARED)
        .iter()
        .map(|meta| meta.host())
        .collect();
    assert_eq!(
        names,
        ["AlphaTool", "TrailingSlashTool"],
        "the two spellings claim one mount, so the hosts merge",
    );

    let body = call_tool(app.http(), SHARED, "trailing_ping", None).await;
    assert!(
        body.contains("trailing"),
        "…and the endpoint serves both: {body}",
    );
}

#[mcp(path = "/named")]
#[derive(Clone)]
struct SelfNamedTool;

#[tool_router]
impl SelfNamedTool {
    #[tool(description = "The only tool of a self-contained server.")]
    async fn named_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("named")]))
    }
}

#[tool_handler]
impl ServerHandler for SelfNamedTool {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = Implementation::new("standalone-host", "1.2.3");
        info
    }
}

#[module(imports = [crate::open_mcp()], providers = [SelfNamedTool])]
struct SelfNamedModule;

#[tokio::test]
async fn a_lone_host_that_names_itself_needs_no_declaration() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<SelfNamedModule>()
        .await
        .expect("one self-named host boots");

    assert!(
        logs.find("nest_rs::mcp", UNDECLARED_IDENTITY).is_empty()
            && logs.find("nest_rs::mcp", SDK_DEFAULT_IDENTITY).is_empty(),
        "a lone host that named itself is a complete endpoint: {:#?}",
        logs.events(),
    );
    let body = initialize(app.http(), "/named", None).await;
    let info = &result(&body)["result"]["serverInfo"];
    assert_eq!(
        (info["name"].as_str(), info["version"].as_str()),
        (Some("standalone-host"), Some("1.2.3")),
        "its own name stands over the binary's: {info}",
    );
}

const SDK_DEFAULT_IDENTITY: &str = "an MCP endpoint introduces itself with the SDK's own name and \
     version — neither its hosts nor the app named it";
const UNDECLARED_IDENTITY: &str = "several MCP hosts share an endpoint whose identity nobody \
     declared — it reports the first host's";

/// rmcp's `ServerConfig::new` leaves `serverInfo` at the SDK's own identity,
/// and nothing fails, in a process no `#[nest_rs::main]` nor harness named.
#[tokio::test]
async fn an_endpoint_nobody_named_reports_the_sdk_and_is_told_so() {
    let logs = LogCapture::install();
    let _app = nest_rs_core::App::builder()
        .module::<AlphaOnlyApp>()
        .build()
        .await
        .expect("one host boots");

    let event = logs.expect_one("nest_rs::mcp", SDK_DEFAULT_IDENTITY);
    assert_eq!(event.level, "warn");
    assert_eq!(event.field("hosts").as_deref(), Some("AlphaTool"));
    assert_eq!(
        event.field("reports_as"),
        Some(
            ServerConfig::new(ServerCapabilities::default())
                .server_info
                .name
        ),
        "the event names what the client actually reads — taken from the SDK's \
         own constructor, so it cannot drift from the rmcp the framework built \
         against",
    );
    let hint = event.field("hint").unwrap_or_default();
    assert!(
        hint.contains("#[nest_rs::main]") && hint.contains("McpIdentity {"),
        "no binary named this process, so starting it from main is a remedy: {hint}",
    );
}

#[tokio::test]
async fn an_undeclared_shared_endpoint_is_reported_at_boot() {
    let logs = LogCapture::install();
    let _app = nest_rs_core::App::builder()
        .module::<SharedEndpointApp>()
        .build()
        .await
        .expect("two #[mcp] hosts on one path boot");

    let event = logs.expect_one("nest_rs::mcp", SDK_DEFAULT_IDENTITY);
    assert_eq!(event.level, "warn");
    assert_eq!(
        event.field("hosts").as_deref(),
        Some("AlphaTool, BetaTool"),
        "the event names every host that could have spoken for the endpoint",
    );
}

#[mcp(path = "/mcp/self-named-peers")]
#[derive(Clone)]
struct FirstNamedTool;

#[tool_router]
impl FirstNamedTool {
    #[tool(description = "First of two self-named peers.")]
    async fn first_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("first")]))
    }
}

#[tool_handler]
impl ServerHandler for FirstNamedTool {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = Implementation::new("first-peer", "1.0.0");
        info
    }
}

#[mcp(path = "/mcp/self-named-peers")]
#[derive(Clone)]
struct SecondNamedTool;

#[tool_router]
impl SecondNamedTool {
    #[tool(description = "Second of two self-named peers.")]
    async fn second_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("second")]))
    }
}

#[tool_handler]
impl ServerHandler for SecondNamedTool {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = Implementation::new("second-peer", "1.0.0");
        info
    }
}

#[module(providers = [FirstNamedTool, SecondNamedTool])]
struct SelfNamedPeersModule;

#[tokio::test]
async fn self_named_peers_are_told_the_endpoint_reports_the_first() {
    let logs = LogCapture::install();
    let _app = TestApp::for_module::<SelfNamedPeersModule>()
        .await
        .expect("two self-named peers boot");

    let event = logs.expect_one("nest_rs::mcp", UNDECLARED_IDENTITY);
    assert_eq!(event.level, "warn");
    assert_eq!(
        event.field("reports_as").as_deref(),
        Some("first-peer"),
        "the message and the field say the same thing",
    );
    let hint = event.field("hint").unwrap_or_default();
    assert!(
        hint.contains("#[mcp(name") && hint.contains("McpIdentity {"),
        "a binary identity already backs a host's name, so either declaration \
         settles the endpoint: {hint}",
    );
    assert!(
        !hint.contains("#[nest_rs::main]"),
        "…and the binary, already in force, names no peer that named itself: {hint}",
    );
    assert!(
        logs.find("nest_rs::mcp", SDK_DEFAULT_IDENTITY).is_empty(),
        "…and the fact that is *not* true here is not claimed: {:#?}",
        logs.events(),
    );
}

const MANUAL: &str = "/manual";

/// Hand-writes `call_tool`/`list_tools`: `DefaultToolRouter` answers its static
/// names empty, and the merge offers an unclaimed name to each host in turn.
#[mcp(path = "/manual")]
#[derive(Clone)]
struct ManualTool;

impl ServerHandler for ManualTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult {
            tools: vec![Tool::new(
                "manual_ping",
                "Hand-routed.",
                Arc::new(rmcp::model::JsonObject::new()),
            )],
            ..ListToolsResult::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        if request.name != "manual_ping" {
            return Err(McpError::invalid_params("tool not found", None));
        }
        Ok(CallToolResult::success(vec![ContentBlock::text("manual here")]).into())
    }
}

#[mcp(path = "/manual")]
#[derive(Clone)]
struct RoutedTool;

#[tool_router]
impl RoutedTool {
    #[tool(description = "A router-declared peer of the hand-written host.")]
    async fn routed_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("routed")]))
    }
}

#[tool_handler]
impl ServerHandler for RoutedTool {}

#[module(imports = [crate::open_mcp()], providers = [ManualTool, RoutedTool])]
struct MixedHostModule;

/// A host with no `tool_router()` gives `check_duplicate_tools` no names, so a
/// clash through it goes unchecked: said at boot instead.
#[tokio::test]
async fn a_host_the_boot_check_cannot_read_is_reported_at_boot() {
    let logs = LogCapture::install();
    let _app = TestApp::for_module::<MixedHostModule>()
        .await
        .expect("the path still boots — this is a gap, not a refusal");

    let event = logs.expect_one(
        "nest_rs::mcp",
        "mcp hosts on a shared path declare no tool names the boot check can read",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(
        event.field("hosts").as_deref(),
        Some("ManualTool"),
        "the host whose tools are invisible is named, and its router-backed peer is not",
    );
}

#[tokio::test]
async fn a_host_without_a_tool_router_still_serves_beside_one_that_has() {
    let app = TestApp::for_module::<MixedHostModule>()
        .await
        .expect("a hand-written host and a router-backed one share a path");

    let manual = call_tool(app.http(), MANUAL, "manual_ping", None).await;
    assert!(
        manual.contains("manual here"),
        "a name no host claims through `get_tool` is offered to each in turn: {manual}",
    );

    let routed = call_tool(app.http(), MANUAL, "routed_ping", None).await;
    assert!(
        routed.contains("routed"),
        "…and the router-backed peer is still routed by name: {routed}",
    );
}

const OTHER: &str = "/mcp/other";

#[mcp(path = "/mcp/other")]
#[derive(Clone)]
struct OtherTool;

#[tool_router]
impl OtherTool {
    #[tool(description = "A tool on its own endpoint.")]
    async fn other_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("other")]))
    }
}

#[tool_handler]
impl ServerHandler for OtherTool {}

#[module(providers = [OtherTool])]
struct OtherMcpModule;

#[module(imports = [AlphaMcpModule, BetaMcpModule, OtherMcpModule])]
struct TwoPathApp;

#[tokio::test]
async fn a_second_path_is_a_second_endpoint() {
    let app = TestApp::for_module::<TwoPathApp>()
        .await
        .expect("two paths boot");

    assert_eq!(
        hosts_on(app.container(), SHARED).len(),
        2,
        "the shared path still carries both of its hosts",
    );
    assert_eq!(
        hosts_on(app.container(), OTHER).len(),
        1,
        "the second path carries only its own",
    );

    let session = open_session(app.http(), OTHER, None).await;
    let body = call_method(app.http(), OTHER, &session, None, "tools/list", json!({})).await;
    assert!(
        body.contains("other_ping") && !body.contains("alpha_ping"),
        "the second endpoint lists its own tools and nobody else's: {body}",
    );
}

/// Every endpoint address a pooled guard saw a request run as, in order. Each
/// test runs in its own process.
static ADDRESSES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

/// Admits every request, recording the address of the site it runs as.
#[nest_rs_core::injectable]
#[derive(Default, nest_rs_core::Layer)]
struct AddressWitness;

#[nest_rs_core::async_trait]
impl nest_rs_guards::Guard for AddressWitness {
    fn phase(&self) -> nest_rs_guards::GuardPhase {
        nest_rs_guards::GuardPhase::Authorization
    }

    async fn check_http(
        &self,
        cx: &mut nest_rs_core::UnitContext<'_>,
    ) -> Result<(), nest_rs_guards::Denial> {
        let address = cx.handler().address();
        ADDRESSES
            .lock()
            .expect("only this guard writes it")
            .push(address);
        Ok(())
    }

    async fn check(
        &self,
        _cx: &mut nest_rs_core::UnitContext<'_>,
    ) -> Result<(), nest_rs_guards::Denial> {
        Ok(())
    }
}

impl nest_rs_guards::GuardFor<nest_rs_http::HttpView> for AddressWitness {}

/// The two paths, gated: their requests run the pool.
#[module(providers = [AlphaTool, BetaTool, OtherTool, AddressWitness])]
struct WitnessedTwoPathApp;

#[module(imports = [WitnessedTwoPathApp], providers = [GlobalGuards<(AddressWitness,)>])]
struct EachEndpointRunsItsRequestsAsItsOwnPathApp;

/// A guard keying on the site's address tells two endpoints apart.
#[tokio::test]
async fn each_endpoint_runs_its_requests_as_its_own_path() {
    let app = TestApp::builder()
        .module::<EachEndpointRunsItsRequestsAsItsOwnPathApp>()
        .build()
        .await
        .expect("two paths boot under a global pool");

    for path in [SHARED, OTHER] {
        app.http().post(path).send().await;
    }
    assert_eq!(
        *ADDRESSES.lock().expect("only the witness writes it"),
        [SHARED, OTHER],
    );
}

/// `BetaTool` is linked into this binary but its module is not imported.
#[module(imports = [AlphaMcpModule])]
struct AlphaOnlyApp;

#[tokio::test]
async fn an_unimported_host_contributes_nothing() {
    let app = TestApp::for_module::<AlphaOnlyApp>()
        .await
        .expect("one host boots");

    let names: Vec<&str> = hosts_on(app.container(), SHARED)
        .iter()
        .map(|meta| meta.host())
        .collect();
    assert_eq!(names, ["AlphaTool"]);

    let session = open_session(app.http(), SHARED, None).await;
    let body = call_method(app.http(), SHARED, &session, None, "tools/list", json!({})).await;
    assert!(
        !body.contains("beta_ping"),
        "a host whose module the app does not import stays inert: {body}",
    );
}

#[mcp(path = "/clash")]
#[derive(Clone)]
struct FirstClashingTool;

#[tool_router]
impl FirstClashingTool {
    #[tool(description = "First owner of the name.")]
    async fn shared_name(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("first")]))
    }
}

#[tool_handler]
impl ServerHandler for FirstClashingTool {}

#[mcp(path = "/clash")]
#[derive(Clone)]
struct SecondClashingTool;

#[tool_router]
impl SecondClashingTool {
    #[tool(description = "Second owner of the same name.")]
    async fn shared_name(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("second")]))
    }
}

#[tool_handler]
impl ServerHandler for SecondClashingTool {}

#[module(providers = [FirstClashingTool, SecondClashingTool])]
struct ClashingModule;

#[tokio::test]
async fn a_duplicate_tool_name_on_one_path_fails_boot() {
    let err = match TestApp::for_module::<ClashingModule>().await {
        Ok(_) => panic!("two hosts claiming one tool name must not boot"),
        Err(err) => format!("{err:#}"),
    };

    assert!(
        err.contains("shared_name"),
        "the failure names the contested tool: {err}",
    );
    assert!(
        err.contains("FirstClashingTool") && err.contains("SecondClashingTool"),
        "…and both owning providers: {err}",
    );
}

prompt_host!(
    FirstClashingPrompt,
    "/prompt-clash",
    shared_prompt,
    opening_note()
);
prompt_host!(
    SecondClashingPrompt,
    "/prompt-clash",
    shared_prompt,
    opening_note()
);

#[module(providers = [FirstClashingPrompt, SecondClashingPrompt])]
struct ClashingPromptModule;

/// A prompt is routed to the host declaring it, so a second claim would be
/// unreachable: the boot refuses it, as it refuses a tool's.
#[tokio::test]
async fn a_duplicate_prompt_name_on_one_path_fails_boot() {
    let err = match TestApp::for_module::<ClashingPromptModule>().await {
        Ok(_) => panic!("two hosts claiming one prompt name must not boot"),
        Err(err) => format!("{err:#}"),
    };

    assert!(
        err.contains("duplicate MCP prompt name") && err.contains("shared_prompt"),
        "the failure names the contested prompt: {err}",
    );
    assert!(
        err.contains("FirstClashingPrompt") && err.contains("SecondClashingPrompt"),
        "…and both owning providers: {err}",
    );
}

/// A host reading notes through one template on a shared path.
macro_rules! note_host {
    ($host:ident, $text:literal) => {
        #[mcp(path = "/template-clash")]
        #[derive(Clone, Default)]
        struct $host;

        #[tools]
        impl $host {
            /// A note.
            #[resource(template = "note://{id}")]
            #[public]
            async fn note(&self, id: u32) -> Result<String, McpError> {
                Ok(format!("{} {id}", $text))
            }
        }
    };
}

note_host!(FirstNotesTool, "first");
note_host!(SecondNotesTool, "second");

#[module(providers = [FirstNotesTool, SecondNotesTool])]
struct ClashingTemplateModule;

/// The first host to find a row would answer for every URI the template
/// writes, the second's never read: the boot refuses it, as it refuses a
/// tool's name.
#[tokio::test]
async fn a_duplicate_resource_template_on_one_path_fails_boot() {
    let err = match TestApp::for_module::<ClashingTemplateModule>().await {
        Ok(_) => panic!("two hosts reading one template must not boot"),
        Err(err) => format!("{err:#}"),
    };

    assert!(
        err.contains("duplicate MCP resource template name") && err.contains("note://{id}"),
        "the failure names the contested template: {err}",
    );
    assert!(
        err.contains("FirstNotesTool") && err.contains("SecondNotesTool"),
        "…and both owning providers: {err}",
    );
}

#[tokio::test]
async fn a_bare_host_serves_the_default_endpoint() {
    let app = TestApp::for_module::<AlphaOnlyApp>()
        .await
        .expect("an app with no McpModule import boots");

    assert_eq!(mcp_mount_paths(&app), [DEFAULT_PATH]);
    assert_eq!(
        DEFAULT_PATH, SHARED,
        "the suite's own constant and the crate's cannot drift",
    );

    let body = call_tool(app.http(), DEFAULT_PATH, "alpha_ping", None).await;
    assert!(
        body.contains("alpha here"),
        "the default endpoint answers on the wire, not just in the meta: {body}",
    );
}

#[tokio::test]
async fn a_declared_path_is_served_verbatim() {
    let app = TestApp::for_module::<TwoPathApp>()
        .await
        .expect("two paths boot");

    let paths = mcp_mount_paths(&app);
    assert!(
        paths.contains(&SHARED.to_owned()) && paths.contains(&OTHER.to_owned()),
        "each host lands exactly where it said: {paths:?}",
    );
}

fn mcp_mount_paths(app: &TestApp) -> Vec<String> {
    Discovery::new(app.container())
        .meta::<HttpEndpointMeta>()
        .into_iter()
        .filter(|discovered| discovered.meta.label() == "mcp")
        .map(|discovered| discovered.meta.path().to_owned())
        .collect()
}

const VERSIONS: &str = "/mcp/versions";

#[mcp(path = "/mcp/versions")]
#[derive(Clone)]
struct LegacyVersionsTool;

#[tool_router]
impl LegacyVersionsTool {
    #[tool(description = "A tool from a host built against the older protocol.")]
    async fn legacy_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("legacy")]))
    }
}

#[tool_handler]
impl ServerHandler for LegacyVersionsTool {
    fn supported_protocol_versions(&self) -> std::borrow::Cow<'static, [ProtocolVersion]> {
        std::borrow::Cow::Borrowed(&[ProtocolVersion::V_2024_11_05, ProtocolVersion::V_2025_06_18])
    }
}

/// Overlaps `LegacyVersionsTool` in exactly one version.
#[mcp(path = "/mcp/versions")]
#[derive(Clone)]
struct ModernVersionsTool;

#[tool_router]
impl ModernVersionsTool {
    #[tool(description = "A tool from a host built against the newer protocol.")]
    async fn modern_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("modern")]))
    }
}

#[tool_handler]
impl ServerHandler for ModernVersionsTool {
    fn supported_protocol_versions(&self) -> std::borrow::Cow<'static, [ProtocolVersion]> {
        std::borrow::Cow::Borrowed(&[ProtocolVersion::V_2025_06_18, ProtocolVersion::V_2025_11_25])
    }
}

#[module(imports = [crate::open_mcp()], providers = [LegacyVersionsTool])]
struct LegacyVersionsModule;

#[module(providers = [ModernVersionsTool])]
struct ModernVersionsModule;

#[module(imports = [LegacyVersionsModule, ModernVersionsModule])]
struct DisagreeingVersionsApp;

#[tokio::test]
async fn hosts_that_disagree_on_the_protocol_boot_on_their_intersection_and_say_so() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<DisagreeingVersionsApp>()
        .await
        .expect("an overlapping pair still negotiates one version");

    let event = logs.expect_one(
        "nest_rs::mcp",
        "mcp hosts on one path declare different protocol versions — the endpoint \
         advertises their intersection",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(event.field("path").as_deref(), Some(VERSIONS));
    let hosts = event.field("hosts").unwrap_or_default();
    assert!(
        hosts.contains("LegacyVersionsTool") && hosts.contains("ModernVersionsTool"),
        "the event names both hosts sharing the endpoint, got {hosts:?}",
    );

    // rmcp exempts `initialize` from the `supported_protocol_versions` check, so
    // it answers the version asked for, not the intersection.
    let handshake = initialize(app.http(), VERSIONS, None).await;
    assert!(
        result(&handshake)["result"]["capabilities"].is_object(),
        "the endpoint that warned still serves: {handshake}",
    );
}

#[module(providers = [ModernVersionsTool])]
struct LoneVersionModule;

#[tokio::test]
async fn a_host_alone_on_its_path_narrows_nothing() {
    let logs = LogCapture::install();
    let _app = TestApp::for_module::<LoneVersionModule>()
        .await
        .expect("one host boots");

    assert!(
        logs.events()
            .iter()
            .all(|e| e.field("reason").as_deref() != Some("protocol_version_disagreement")),
        "{:#?}",
        logs.events(),
    );
}

#[mcp(path = "/mcp/incompatible")]
#[derive(Clone)]
struct AncientOnlyTool;

#[tool_router]
impl AncientOnlyTool {
    #[tool(description = "A tool from a host that speaks only the first protocol.")]
    async fn ancient_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("ancient")]))
    }
}

#[tool_handler]
impl ServerHandler for AncientOnlyTool {
    fn supported_protocol_versions(&self) -> std::borrow::Cow<'static, [ProtocolVersion]> {
        std::borrow::Cow::Borrowed(&[ProtocolVersion::V_2024_11_05])
    }
}

#[mcp(path = "/mcp/incompatible")]
#[derive(Clone)]
struct FutureOnlyTool;

#[tool_router]
impl FutureOnlyTool {
    #[tool(description = "A tool from a host that speaks only the latest protocol.")]
    async fn future_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("future")]))
    }
}

#[tool_handler]
impl ServerHandler for FutureOnlyTool {
    fn supported_protocol_versions(&self) -> std::borrow::Cow<'static, [ProtocolVersion]> {
        std::borrow::Cow::Borrowed(&[ProtocolVersion::V_2026_07_28])
    }
}

#[module(providers = [AncientOnlyTool])]
struct AncientOnlyModule;

#[module(providers = [FutureOnlyTool])]
struct FutureOnlyModule;

#[module(imports = [AncientOnlyModule, FutureOnlyModule])]
struct IncompatibleVersionsApp;

#[tokio::test]
async fn hosts_with_no_protocol_in_common_fail_boot_naming_both() {
    let err = match TestApp::for_module::<IncompatibleVersionsApp>().await {
        Ok(_) => panic!("an endpoint no client can handshake with must not boot"),
        Err(err) => format!("{err:#}"),
    };

    assert!(
        err.contains("AncientOnlyTool") && err.contains("FutureOnlyTool"),
        "the failure names both hosts: {err}",
    );
    assert!(
        err.contains("/mcp/incompatible"),
        "…and the endpoint they share: {err}",
    );
}

const PAGED: &str = "/mcp/paged";

#[mcp(path = "/mcp/paged")]
#[derive(Clone)]
struct PagedResourcesTool;

#[tool_router]
impl PagedResourcesTool {
    #[tool(description = "A tool beside a paginated resource listing.")]
    async fn paged_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("paged")]))
    }
}

#[tool_handler]
impl ServerHandler for PagedResourcesTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult {
            resources: vec![Resource::new("paged://one", "Paged one")],
            next_cursor: Some("page-2".to_owned()),
            ..ListResourcesResult::default()
        })
    }
}

#[mcp(path = "/mcp/paged")]
#[derive(Clone)]
struct UnpagedResourcesTool;

#[tool_router]
impl UnpagedResourcesTool {
    #[tool(description = "A tool beside a complete resource listing.")]
    async fn unpaged_ping(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text("unpaged")]))
    }
}

#[tool_handler]
impl ServerHandler for UnpagedResourcesTool {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult {
            resources: vec![Resource::new("plain://one", "Plain one")],
            ..ListResourcesResult::default()
        })
    }
}

#[module(imports = [crate::open_mcp()], providers = [PagedResourcesTool])]
struct PagedResourcesModule;

#[module(providers = [UnpagedResourcesTool])]
struct UnpagedResourcesModule;

#[module(imports = [PagedResourcesModule, UnpagedResourcesModule])]
struct PagedEndpointApp;

#[tokio::test]
async fn a_dropped_cursor_names_the_host_whose_listing_is_truncated() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<PagedEndpointApp>()
        .await
        .expect("a paginating host boots beside a peer");
    let session = open_session(app.http(), PAGED, None).await;

    let body = call_method(
        app.http(),
        PAGED,
        &session,
        None,
        "resources/list",
        json!({}),
    )
    .await;
    let listed = &result(&body)["result"];
    // Distinct schemes: `"unpaged://one".contains("paged://one")` would pass vacuously.
    assert!(
        body.contains("paged://one"),
        "the paginating host's entries reach the merged page: {body}",
    );
    assert!(
        body.contains("plain://one"),
        "…and so do its peer's: {body}",
    );
    assert!(
        listed
            .get("nextCursor")
            .is_none_or(serde_json::Value::is_null),
        "and the cursor is dropped rather than handed back pointing into one \
         host's listing: {body}",
    );

    let event = logs.expect_one(
        "nest_rs::mcp",
        "an MCP host on a shared path returned a pagination cursor — the merged page drops it",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(event.field("path").as_deref(), Some(PAGED));
    assert_eq!(
        event.field("host").as_deref(),
        Some("PagedResourcesTool"),
        "the truncated listing belongs to one host, and it is the one named: {:?}",
        event.fields,
    );
    assert_eq!(
        event.field("mcp_method").as_deref(),
        Some("resources/list"),
        "…on the listing method that truncated: {:?}",
        event.fields,
    );
}

#[module(imports = [crate::open_mcp()], providers = [PagedResourcesTool])]
struct LonePagedModule;

#[tokio::test]
async fn a_lone_host_keeps_the_cursor_it_returned() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<LonePagedModule>()
        .await
        .expect("one paginating host boots");
    let session = open_session(app.http(), PAGED, None).await;

    let body = call_method(
        app.http(),
        PAGED,
        &session,
        None,
        "resources/list",
        json!({}),
    )
    .await;
    assert_eq!(
        result(&body)["result"]["nextCursor"].as_str(),
        Some("page-2"),
        "an unmerged listing paginates exactly as its host wrote it: {body}",
    );
    logs.expect_none(
        "nest_rs::mcp",
        "an MCP host on a shared path returned a pagination cursor — the merged page drops it",
    );
}

/// A value whose expression hides its type from `#[tools]`.
struct Tag;

impl Tag {
    fn new() -> Self {
        Self
    }
}

#[mcp(path = "/mcp/tagged")]
#[derive(Clone, Default)]
struct TaggedTwiceTool;

#[tools]
impl TaggedTwiceTool {
    /// Answer with a constant.
    #[tool]
    #[public]
    #[meta(Tag::new())]
    #[meta(Tag::new())]
    async fn ping(&self) -> Result<String, McpError> {
        Ok("pong".to_owned())
    }
}

#[module(imports = [crate::open_mcp()], providers = [TaggedTwiceTool])]
struct TaggedTwiceModule;

/// Every operation's site is composed at the boot's wiring step, so one that
/// would run with a value read by nothing refuses the app, not its first call.
#[tokio::test]
async fn two_values_of_one_hidden_type_on_a_tool_fail_the_boot_naming_it_and_the_operation() {
    let Err(refused) = nest_rs_core::App::builder()
        .module::<TaggedTwiceModule>()
        .build()
        .await
    else {
        panic!("the operation would run with a value read by nothing");
    };
    let duplicate = refused
        .chain()
        .find_map(|cause| cause.downcast_ref::<nest_rs_core::DuplicateMetaError>())
        .unwrap_or_else(|| panic!("the site's own refusal: {refused:#}"));
    assert_eq!(duplicate.type_name, std::any::type_name::<Tag>());
    assert_eq!(duplicate.declared_on, "TaggedTwiceTool::ping");
}

/// A host the boot never served over HTTP still has its endpoint checked: two
/// hosts naming one tool on one path refuse the app whatever it serves.
#[tokio::test]
async fn an_endpoints_checks_run_in_an_app_serving_no_http() {
    let Err(refused) = nest_rs_core::App::builder()
        .module::<ClashingModule>()
        .build()
        .await
    else {
        panic!("two tools under one name on one path would leave one unreachable");
    };
    let said = format!("{refused:#}");
    assert!(said.contains("duplicate MCP tool name"), "{said}");
}

/// Each prompt a host serves is a `mounted` line of its own, naming the host,
/// the method and the prompt, never a list joined into one field.
#[tokio::test]
async fn each_operation_mounts_on_a_line_of_its_own() {
    let logs = LogCapture::install();
    let _app = TestApp::for_module::<PromptsApp>()
        .await
        .expect("two prompt hosts on one path boot");

    let mounted: Vec<(Option<String>, Option<String>, Option<String>)> = logs
        .find(nest_rs_http::target::ROUTES, "mounted")
        .into_iter()
        .filter(|line| line.field("path").as_deref() == Some(PROMPTS))
        .map(|line| {
            (
                line.field("host"),
                line.field("method"),
                line.field("prompt"),
            )
        })
        .collect();
    for (host, method) in [
        ("OpeningPromptTool", "opening"),
        ("ClosingPromptTool", "closing"),
    ] {
        assert!(
            mounted.contains(&(
                Some(host.to_owned()),
                Some(method.to_owned()),
                Some(method.to_owned())
            )),
            "{mounted:?}"
        );
    }
    assert!(
        logs.find(nest_rs_http::target::ROUTES, "mounted mcp host")
            .is_empty()
    );
}

/// What the boot says of an endpoint's operations: HTTP's grammar where the
/// endpoint authenticates before any operation runs, the posture mandatory
/// where the app opened it.
mod posture {
    use nest_rs_core::{Layer, Module, UnitContext, async_trait, injectable, module};
    use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor, GuardPhase};
    use nest_rs_http::{EndpointGuards, HttpView};
    use nest_rs_mcp::rmcp::{self, tool_handler, tool_router};
    use nest_rs_mcp::{McpError, McpView, ServerHandler, mcp, tools};
    use nest_rs_testing::TestApp;
    use nest_rs_testing::mcp::call_tool;

    /// Admits every request and decides nothing about who is calling, as a rate
    /// limit does.
    #[injectable]
    #[derive(Default, Layer)]
    struct Throttle;

    #[async_trait]
    impl Guard for Throttle {
        async fn check_http(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            nest_rs_core::__private::set_actor_id("throttled");
            Ok(())
        }

        async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            Ok(())
        }
    }

    impl GuardFor<HttpView> for Throttle {}
    impl GuardFor<McpView> for Throttle {}

    /// Declares it establishes who the caller is.
    #[injectable]
    #[derive(Default, Layer)]
    struct Authenticate;

    #[async_trait]
    impl Guard for Authenticate {
        async fn check_http(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            nest_rs_core::__private::set_actor_id("authenticated");
            Ok(())
        }

        async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            Ok(())
        }

        fn phase(&self) -> GuardPhase {
            GuardPhase::Authentication
        }
    }

    impl GuardFor<HttpView> for Authenticate {}

    /// A tool stating no posture, a prompt and a resource stating none, on a
    /// path of its own.
    #[mcp(path = "/mcp/undeclared")]
    #[derive(Clone, Default)]
    struct UndeclaredTool;

    #[tools]
    impl UndeclaredTool {
        /// Answer.
        #[tool]
        async fn answer(&self) -> Result<String, McpError> {
            Ok("answered".to_owned())
        }

        /// Draft.
        #[prompt]
        async fn draft(&self) -> Result<nest_rs_mcp::model::GetPromptResult, McpError> {
            Ok(nest_rs_mcp::model::GetPromptResult::new(vec![]))
        }

        /// A file.
        #[resource(template = "file://{name}")]
        async fn file(&self, name: String) -> Result<String, McpError> {
            Ok(name)
        }

        /// Stated, so the refusal leaves it out.
        #[tool]
        #[public]
        async fn stated(&self) -> Result<String, McpError> {
            Ok("stated".to_owned())
        }

        /// A guard beside it decides nothing about a visitor here: only the
        /// posture says what an opened endpoint admits.
        #[tool]
        #[use_guards(Throttle)]
        async fn guarded(&self) -> Result<String, McpError> {
            Ok("guarded".to_owned())
        }
    }

    #[module(imports = [crate::open_mcp()], providers = [Throttle, UndeclaredTool])]
    struct OpenedUndeclaredModule;

    async fn refusal<M: Module + 'static>() -> String {
        match TestApp::for_module::<M>().await {
            Ok(_) => panic!("the app must not boot"),
            Err(err) => format!("{err:#}"),
        }
    }

    async fn answers<M: Module + 'static>(path: &str, tool: &str, said: &str) {
        let app = TestApp::for_module::<M>().await.expect("the app boots");
        let body = call_tool(app.http(), path, tool, None).await;
        assert!(body.contains(said), "{body}");
    }

    #[tokio::test]
    async fn an_operation_of_an_opened_endpoint_declaring_no_posture_refuses_the_boot() {
        let said = refusal::<OpenedUndeclaredModule>().await;
        for named in ["answer", "draft", "file://{name}", "guarded"] {
            assert!(said.contains(named), "names every such unit: {said}");
        }
        assert!(!said.contains("stated"), "{said}");
        assert!(
            said.contains("McpAccess::Public")
                && said.contains("#[authorize")
                && said.contains("#[public]"),
            "says why and names both postures: {said}",
        );
    }

    #[module(imports = [OpenedUndeclaredPoolModule], providers = [GlobalGuards<(Throttle,)>])]
    struct OpenedUndeclaredPooledApp;

    #[module(imports = [crate::open_mcp()], providers = [Throttle, UndeclaredTool])]
    struct OpenedUndeclaredPoolModule;

    #[tokio::test]
    async fn the_pool_covers_nothing_on_an_opened_endpoint() {
        let said = refusal::<OpenedUndeclaredPooledApp>().await;
        assert!(
            said.contains("answer"),
            "no guard runs at its request: {said}"
        );
    }

    /// The same operations under an authenticating pool: `stated` says `#[public]`,
    /// which refuses the boot there, so it stands apart.
    #[mcp(path = "/mcp/covered")]
    #[derive(Clone, Default)]
    struct CoveredTool;

    #[tools]
    impl CoveredTool {
        /// Answer.
        #[tool]
        async fn answer(&self) -> Result<String, McpError> {
            Ok("answered".to_owned())
        }
    }

    #[module(providers = [Authenticate, CoveredTool])]
    struct PooledModule;

    #[module(imports = [PooledModule], providers = [GlobalGuards<(Authenticate,)>])]
    struct PooledApp;

    #[tokio::test]
    async fn an_operation_under_the_pool_needs_no_posture() {
        answers::<PooledApp>("/mcp/covered", "answer", "answered").await;
    }

    #[module(providers = [Authenticate, CoveredTool, EndpointGuards<McpView, (Authenticate,)>])]
    struct DeclaredModule;

    #[tokio::test]
    async fn an_operation_under_the_endpoint_guards_needs_no_posture() {
        answers::<DeclaredModule>("/mcp/covered", "answer", "answered").await;
    }

    #[module(providers = [Throttle, UndeclaredTool])]
    struct LimitedByThePoolModule;

    #[module(imports = [LimitedByThePoolModule], providers = [GlobalGuards<(Throttle,)>])]
    struct LimitedByThePoolApp;

    /// A rate limit identifies no one, so an operation under it alone is an opening
    /// nothing says.
    #[tokio::test]
    async fn an_operation_under_a_pool_that_identifies_no_one_refuses_the_boot_naming_each() {
        let said = refusal::<LimitedByThePoolApp>().await;
        for named in ["answer", "draft", "file://{name}", "guarded"] {
            assert!(said.contains(named), "names every such unit: {said}");
        }
        assert!(!said.contains("stated"), "that one opened itself: {said}");
        assert!(
            said.contains("phase()") && said.contains("GuardPhase::Authentication"),
            "a guard of one's own declaring no phase is told: {said}",
        );
    }

    #[module(providers = [Throttle, UndeclaredTool, EndpointGuards<McpView, (Throttle,)>])]
    struct LimitedByTheEndpointModule;

    #[tokio::test]
    async fn endpoint_guards_that_identify_no_one_cover_no_operation() {
        let said = refusal::<LimitedByTheEndpointModule>().await;
        assert!(said.contains("answer"), "{said}");
    }

    /// Writes rmcp's handler by hand: it declares no operation, so no posture of its
    /// own answers for it.
    #[mcp(path = "/mcp/limited/by-hand")]
    #[derive(Clone)]
    struct ByHandTool;

    #[tool_router(allow_empty)]
    impl ByHandTool {}

    #[tool_handler]
    impl ServerHandler for ByHandTool {}

    #[module(providers = [Throttle, ByHandTool])]
    struct ByHandUnderALimitModule;

    #[module(imports = [ByHandUnderALimitModule], providers = [GlobalGuards<(Throttle,)>])]
    struct ByHandUnderALimitApp;

    /// Under a rate limit alone any caller would reach such a host with no line
    /// saying so: the boot names it, and what opens it on purpose.
    #[tokio::test]
    async fn a_hand_written_host_under_a_pool_that_identifies_no_one_refuses_the_boot_naming_it() {
        let said = refusal::<ByHandUnderALimitApp>().await;
        assert!(said.contains("ByHandTool"), "names the host: {said}");
        assert!(
            said.contains("McpModule::for_root(McpAccess::Public)"),
            "says what opens it: {said}",
        );
    }

    /// Under a rate limit, a guard of its own covers an operation: its `check`
    /// runs there, and fails closed for a caller its request never identified.
    #[mcp(path = "/mcp/limited/own-guard")]
    #[derive(Clone, Default)]
    struct OwnGuardTool;

    #[tools]
    impl OwnGuardTool {
        /// Guarded.
        #[tool]
        #[use_guards(Policy)]
        async fn guarded(&self) -> Result<String, McpError> {
            Ok("guarded".to_owned())
        }
    }

    /// Decides who may call, on the operation.
    #[injectable]
    #[derive(Default, Layer)]
    struct Policy;

    #[async_trait]
    impl Guard for Policy {
        async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            Ok(())
        }

        fn phase(&self) -> GuardPhase {
            GuardPhase::Authorization
        }
    }

    impl GuardFor<McpView> for Policy {}

    #[module(providers = [Throttle, Policy, OwnGuardTool])]
    struct OwnGuardModule;

    #[module(imports = [OwnGuardModule], providers = [GlobalGuards<(Throttle,)>])]
    struct OwnGuardApp;

    #[tokio::test]
    async fn a_guard_of_its_own_covers_an_operation_under_a_limit() {
        answers::<OwnGuardApp>("/mcp/limited/own-guard", "guarded", "guarded").await;
    }

    #[mcp(path = "/mcp/public")]
    #[derive(Clone, Default)]
    struct PublicTool;

    #[tools]
    impl PublicTool {
        /// Open.
        #[tool]
        #[public]
        async fn open(&self) -> Result<String, McpError> {
            Ok("a visitor reads this".to_owned())
        }

        /// Stated none.
        #[tool]
        async fn covered(&self) -> Result<String, McpError> {
            Ok("covered".to_owned())
        }
    }

    #[module(providers = [Authenticate, PublicTool, EndpointGuards<McpView, (Authenticate,)>])]
    struct BehindAuthenticationModule;

    #[tokio::test]
    async fn public_behind_an_authenticating_endpoint_refuses_the_boot_it_can_open_nothing() {
        let said = refusal::<BehindAuthenticationModule>().await;
        assert!(
            said.contains("open") && said.contains("Authenticate"),
            "names the operation and the guard: {said}",
        );
        assert!(!said.contains("covered"), "{said}");
        assert!(said.contains("drop `#[public]`"), "{said}");
        assert!(said.contains("McpAccess::Public"), "{said}");
    }

    #[module(providers = [Authenticate, PublicTool])]
    struct PoolAuthenticatesModule;

    #[module(imports = [PoolAuthenticatesModule], providers = [GlobalGuards<(Authenticate,)>])]
    struct PoolAuthenticatesApp;

    #[tokio::test]
    async fn the_pools_authentication_refuses_a_public_operation_as_endpoint_guards_do() {
        let said = refusal::<PoolAuthenticatesApp>().await;
        assert!(said.contains("Authenticate"), "{said}");
    }

    #[module(providers = [PublicTool])]
    struct ClosedModule;

    #[tokio::test]
    async fn public_on_an_endpoint_denying_every_request_refuses_the_boot() {
        let said = refusal::<ClosedModule>().await;
        assert!(
            said.contains("open") && said.contains("McpAccess::Public"),
            "the opening is the endpoint's: {said}",
        );
    }

    #[module(providers = [SecondUndeclaredTool])]
    struct ClosedUndeclaredModule;

    #[mcp(path = "/mcp/closed")]
    #[derive(Clone, Default)]
    struct SecondUndeclaredTool;

    #[tools]
    impl SecondUndeclaredTool {
        /// Stated none.
        #[tool]
        async fn covered(&self) -> Result<String, McpError> {
            Ok("covered".to_owned())
        }
    }

    /// Closed, so nothing it says could open it: the boot says so once, and every
    /// request is refused.
    #[tokio::test]
    async fn a_gated_endpoint_with_no_guard_stays_deny_all_for_a_unit_declaring_nothing() {
        let app = TestApp::for_module::<ClosedUndeclaredModule>()
            .await
            .expect("it boots");
        app.http()
            .post("/mcp/closed")
            .send()
            .await
            .assert_status(nest_rs_http::StatusCode::UNAUTHORIZED);
    }

    #[module(imports = [crate::open_mcp()], providers = [SecondPublicTool])]
    struct OpenedPublicModule;

    #[mcp(path = "/mcp/opened")]
    #[derive(Clone, Default)]
    struct SecondPublicTool;

    #[tools]
    impl SecondPublicTool {
        /// Open.
        #[tool]
        #[public]
        async fn open(&self) -> Result<String, McpError> {
            Ok("a visitor reads this".to_owned())
        }
    }

    #[mcp(path = "/mcp/throttled")]
    #[derive(Clone, Default)]
    struct ThrottledPublicTool;

    #[tools]
    impl ThrottledPublicTool {
        /// Open.
        #[tool]
        #[public]
        async fn open(&self) -> Result<String, McpError> {
            Ok("a visitor reads this, throttled".to_owned())
        }
    }

    #[module(providers = [Throttle, ThrottledPublicTool])]
    struct ThrottledPublicModule;

    #[module(imports = [ThrottledPublicModule], providers = [GlobalGuards<(Throttle,)>])]
    struct ThrottledPublicApp;

    #[tokio::test]
    async fn public_on_an_opened_endpoint_admits_a_visitor() {
        answers::<OpenedPublicModule>("/mcp/opened", "open", "a visitor reads this").await;
    }

    #[tokio::test]
    async fn public_behind_a_guard_that_identifies_no_one_stays_an_opening() {
        answers::<ThrottledPublicApp>("/mcp/throttled", "open", "a visitor reads this, throttled")
            .await;
    }
}
