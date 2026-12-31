//! The pipes a DTO's field names run as each edge decodes it, before its rules, and leave its
//! refusals, its schema and every other field as they were.

use nest_rs_core::{Container, Secret, injectable, input, module};
use nest_rs_http::{Form, Json, Query, StatusCode, controller, routes};
use nest_rs_mcp::{McpAccess, McpError, McpModule, Parameters, mcp, tools};
use nest_rs_pipes::validator::Validate;
use nest_rs_pipes::{FieldPipe, Lowercase, Trim};
use nest_rs_queue::__private::consume::{self, AttemptOutcome, Delivery};
use nest_rs_queue::{Capabilities, ProcessMethod, QueueBackend, QueueName, processor, queue};
use nest_rs_testing::TestApp;
use nest_rs_testing::mcp::{call_tool_statelessly, result};
use nest_rs_ws::{Gateway, WsClient, WsModule, WsReply, gateway, messages};
use schemars::schema_for;
use serde_json::{Value, json};

/// Told apart from [`Trim`] whichever of the two runs first.
struct Slug;

impl FieldPipe for Slug {
    type Value = String;
    fn normalize(value: &mut String) {
        *value = value.replace(' ', "-");
    }
}

fn nobody() -> String {
    " nobody ".to_owned()
}

#[input]
#[derive(Clone)]
struct SignUpDto {
    #[pipe(Trim, Lowercase)]
    #[validate(email)]
    email: String,
    #[pipe(Trim)]
    #[validate(length(min = 2))]
    nickname: Option<String>,
    #[pipe(Trim, Slug)]
    #[serde(default = "nobody")]
    handle: String,
    #[schemars(with = "String")]
    password: Secret<String>,
}

impl SignUpDto {
    fn read(&self) -> String {
        let Self {
            email,
            nickname,
            handle,
            password,
        } = self;
        format!("{email}|{nickname:?}|{handle}|{}", password.expose_secret())
    }
}

/// A value padded wherever a client may pad one, and what the handler reads of it.
fn padded() -> Value {
    json!({ "email": " Ada@X.com ", "nickname": " ada ", "handle": " a b ", "password": " p " })
}
const NORMALIZED: &str = r#"ada@x.com|Some("ada")|a-b| p "#;

#[controller(path = "/sign-up")]
struct SignUpController;

#[routes]
impl SignUpController {
    #[post("/json")]
    #[public]
    async fn json(&self, Json(dto): Json<SignUpDto>) -> String {
        dto.read()
    }

    #[post("/form")]
    #[public]
    async fn form(&self, Form(dto): Form<SignUpDto>) -> String {
        dto.read()
    }

    #[get("/query")]
    #[public]
    async fn query(&self, Query(dto): Query<SignUpDto>) -> String {
        dto.read()
    }
}

#[gateway(path = "/sign-up-ws")]
struct SignUpGateway;

#[messages]
impl SignUpGateway {
    #[subscribe_message("sign_up")]
    #[public]
    async fn sign_up(&self, dto: SignUpDto) -> String {
        dto.read()
    }
}

#[mcp(path = "/mcp/sign-up")]
#[derive(Clone, Default)]
struct SignUpTool;

#[tools]
impl SignUpTool {
    /// Sign a caller up.
    #[tool]
    #[public]
    async fn sign_up(&self, Parameters(dto): Parameters<SignUpDto>) -> Result<String, McpError> {
        Ok(dto.read())
    }
}

#[queue(name = "field-pipes", job = SignUpDto)]
struct SignUpQueue;

#[injectable]
#[derive(Default)]
struct SignUpProcessor;

#[processor]
impl SignUpProcessor {
    #[process(queue = SignUpQueue)]
    async fn sign_up(&self, dto: SignUpDto) -> anyhow::Result<()> {
        anyhow::ensure!(dto.read() == NORMALIZED, "the worker read {}", dto.read());
        Ok(())
    }
}

#[module(imports = [WsModule, McpModule::for_root(McpAccess::Public)], providers = [SignUpController, SignUpGateway, SignUpTool])]
struct SignUpModule;

async fn app() -> TestApp {
    TestApp::for_module::<SignUpModule>()
        .await
        .expect("the app boots")
}

#[tokio::test]
async fn an_http_body_a_form_and_a_query_are_normalized_before_their_rules() {
    let app = app().await;
    let http = app.http();
    let mut query = http.get("/sign-up/query");
    for (name, value) in padded().as_object().expect("an object") {
        query = query.query(name, &value.as_str());
    }
    for sent in [
        http.post("/sign-up/json").body_json(&padded()),
        http.post("/sign-up/form").form(&padded()),
        query,
    ] {
        let answered = sent.send().await;
        answered.assert_status_is_ok();
        answered.assert_text(NORMALIZED).await;
    }
}

#[tokio::test]
async fn a_rule_refuses_what_the_pipes_leave_in_the_words_it_had() {
    let sent = json!({ "email": " ada ", "nickname": " a ", "password": "p" });
    let app = app().await;
    let sent = app.http().post("/sign-up/json").body_json(&sent);
    let answered = sent.send().await;
    answered.assert_status(StatusCode::BAD_REQUEST);
    let body = answered.json().await.value().deserialize::<Value>();
    assert_eq!(body["errors"]["email"][0]["code"], "email", "{body}");
    assert_eq!(body["errors"]["nickname"][0]["code"], "length", "{body}");
    assert!(!body.to_string().contains("ada"), "{body}");
}

#[tokio::test]
async fn a_message_a_tools_parameters_and_a_job_are_normalized_before_their_rules() {
    let client = WsClient::for_test();
    let reply = SignUpGateway.dispatch(&client, "sign_up", padded()).await;
    let WsReply::Reply(read) = reply else {
        panic!("expected a reply, got {reply:?}");
    };
    assert_eq!(read, NORMALIZED);

    let app = app().await;
    let path = "/mcp/sign-up";
    let body = call_tool_statelessly(app.http(), path, "sign_up", None, &[], padded()).await;
    let read = &result(&body)["result"]["content"][0]["text"];
    assert_eq!(read, NORMALIZED, "{body}");

    static IN_PROCESS: QueueBackend = QueueBackend::new("in-process", Capabilities::NONE);
    let method = nest_rs_core::inventory::iter::<ProcessMethod>()
        .find(|method| method.name() == "SignUpProcessor::sign_up")
        .expect("the #[process] method is discovered");
    let container = Container::builder().provide(SignUpProcessor).build();
    let job = json!({ "v": nest_rs_queue::WIRE_FORMAT_VERSION, "payload": padded() });
    let queue = QueueName::new(method.queue()).expect("the decorator checked the name");
    let mut delivery = Delivery::new(&IN_PROCESS, queue, job);
    let container = container.expect("the container builds");
    let outcome = consume::attempt(method, &mut delivery, container, None).await;
    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
}

#[test]
fn a_default_and_a_value_a_service_builds_are_left_as_written() {
    let sent = json!({ "email": "ada@x.com", "nickname": null, "password": "p" });
    let read: SignUpDto = serde_json::from_value(sent).expect("decoded");
    assert_eq!(read.read(), "ada@x.com|None| nobody |p");

    let built = SignUpDto {
        email: " ada@x.com ".to_owned(),
        ..read
    };
    assert!(built.validate().is_err());
}

#[input]
struct TeamDto {
    lead: SignUpDto,
    members: Vec<SignUpDto>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Entry {
    SignUp(SignUpDto),
}

#[test]
fn an_input_held_by_another_or_by_a_tagged_enum_is_normalized() {
    let team = json!({ "lead": padded(), "members": [padded()] });
    let team: TeamDto = serde_json::from_value(team).expect("the team decodes");
    assert_eq!(team.lead.read(), NORMALIZED);
    assert_eq!(team.members[0].read(), NORMALIZED);

    let mut entry = padded();
    entry["kind"] = "sign_up".into();
    let Entry::SignUp(sent) = serde_json::from_value(entry).expect("the entry decodes");
    assert_eq!(sent.read(), NORMALIZED);
}

#[input]
#[serde(default)]
struct PlaceDto {
    #[pipe(Trim)]
    city: Option<String>,
}

impl Default for PlaceDto {
    fn default() -> Self {
        let city = Some(" Lyon ".to_owned());
        Self { city }
    }
}

/// An `Option` a macro hands over is wrapped in a group of its own.
macro_rules! nicknamed {
    ($held:ty) => {
        #[input]
        struct NicknamedDto {
            #[pipe(Trim)]
            nickname: $held,
        }
    };
}
nicknamed!(Option<String>);

#[test]
fn an_absent_option_is_the_default_its_struct_gives_and_none_where_it_gives_none() {
    let place = |sent| {
        serde_json::from_value::<PlaceDto>(sent)
            .expect("decoded")
            .city
    };
    assert_eq!(place(json!({})).as_deref(), Some(" Lyon "));
    assert_eq!(place(json!({ "city": " Nice " })).as_deref(), Some("Nice"));
    assert_eq!(place(json!({ "city": null })), None);

    let absent: NicknamedDto = serde_json::from_value(json!({})).expect("decoded");
    assert_eq!(absent.nickname, None);
}

/// The same fields twice, the first normalized.
mod piped {
    use super::*;

    #[input]
    pub(super) struct Dto<T: Validate> {
        #[pipe(Trim)]
        pub name: String,
        /// Where they live.
        #[pipe(Trim)]
        pub city: Option<String>,
        #[pipe(Trim)]
        #[serde(default, alias = "labels")]
        pub tags: Vec<String>,
        #[pipe(Trim)]
        pub r#type: String,
        #[cfg(any())]
        #[pipe(Trim)]
        pub compiled_out: Nowhere,
        pub held: Option<T>,
    }
}

mod unpiped {
    use super::*;

    #[input]
    pub(super) struct Dto<T: Validate> {
        pub name: String,
        /// Where they live.
        pub city: Option<String>,
        #[serde(default, alias = "labels")]
        pub tags: Vec<String>,
        pub r#type: String,
        pub held: Option<T>,
    }
}

#[test]
fn a_field_naming_a_pipe_keeps_its_schema_and_what_its_decoding_refuses() {
    type Piped = piped::Dto<SignUpDto>;
    type Unpiped = unpiped::Dto<SignUpDto>;
    assert_eq!(schema_for!(Piped), schema_for!(Unpiped));

    for sent in [
        json!({ "name": "a", "type": "b" }),
        json!({ "name": "a", "type": "b", "city": null, "labels": [] }),
        json!({ "name": 3, "type": "b" }),
        json!({ "type": "b" }),
        json!({ "name": "a", "type": "b", "city": 3 }),
        json!({ "name": "a", "type": "b", "tags": [3] }),
        json!({ "name": "a", "type": "b", "town": "c" }),
    ] {
        let piped = serde_json::from_value::<Piped>(sent.clone());
        let unpiped = serde_json::from_value::<Unpiped>(sent);
        assert_eq!(
            piped
                .map(|read| (read.city, read.tags))
                .map_err(|refused| refused.to_string()),
            unpiped
                .map(|read| (read.city, read.tags))
                .map_err(|refused| refused.to_string()),
        );
    }
}
