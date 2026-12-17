//! `GraphqlConfig.max_depth` / `max_complexity` translate into validation
//! limits on every incoming query — too-deep or too-complex queries get
//! rejected during async-graphql's validation pass, before any resolver runs.

use async_graphql::SimpleObject;
use async_graphql::futures_util::stream::{self, Stream};
use nest_rs_core::{Module, module};
use nest_rs_graphql::{GraphqlConfig, GraphqlModule, operations, resolver};
use nest_rs_testing::{CapturedEvent, LogCapture, TestApp};

#[derive(SimpleObject)]
struct NestedNode {
    label: String,
}

/// A type nesting as deep as a document asks.
struct Chain;

#[async_graphql::Object]
impl Chain {
    async fn next(&self) -> Chain {
        Chain
    }

    async fn end(&self) -> bool {
        true
    }
}

#[resolver]
struct LimitsResolver;

#[operations]
impl LimitsResolver {
    #[query]
    #[public]
    async fn root(&self) -> NestedNode {
        NestedNode {
            label: "root".into(),
        }
    }

    #[query]
    #[public]
    async fn chain(&self) -> Chain {
        Chain
    }

    #[subscription]
    #[public]
    fn roots(&self) -> impl Stream<Item = NestedNode> {
        stream::iter([NestedNode {
            label: "root".into(),
        }])
    }
}

#[module(providers = [LimitsResolver])]
struct LimitsFeatureModule;

#[module(imports = [
    GraphqlModule::for_root(GraphqlConfig {
        max_depth: Some(1),
        ..Default::default()
    }),
    LimitsFeatureModule,
])]
struct AppDepthLimited;

#[module(imports = [
    GraphqlModule::for_root(GraphqlConfig {
        max_complexity: Some(1),
        ..Default::default()
    }),
    LimitsFeatureModule,
])]
struct AppComplexityLimited;

#[module(imports = [
    GraphqlModule::for_root(GraphqlConfig {
        max_depth: Some(10),
        max_complexity: Some(100),
        ..Default::default()
    }),
    LimitsFeatureModule,
])]
struct AppGenerousLimits;

#[module(imports = [
    GraphqlModule::for_root(GraphqlConfig {
        max_depth: None,
        max_complexity: None,
        ..Default::default()
    }),
    LimitsFeatureModule,
])]
struct AppNoDepthLimit;

async fn boot<M: Module + 'static>(context: &str) -> TestApp {
    TestApp::builder()
        .module::<M>()
        .build()
        .await
        .unwrap_or_else(|e| panic!("schema boots ({context}): {e:?}"))
}

/// POST `query` and return the body.
async fn submit(app: &TestApp, query: &str) -> serde_json::Value {
    let resp = app
        .http()
        .post("/graphql")
        .body_json(&serde_json::json!({ "query": query }))
        .send()
        .await;
    resp.assert_status_is_ok();
    resp.json().await.value().deserialize::<serde_json::Value>()
}

fn errors(body: &serde_json::Value) -> &[serde_json::Value] {
    body.get("errors")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[])
}

/// Every line filed so far for `unit`.
fn filed(logs: &LogCapture, unit: nest_rs_core::operation_log::Unit) -> Vec<CapturedEvent> {
    logs.find(nest_rs_core::operation_log::TARGET, unit.name())
}

#[tokio::test]
async fn depth_limit_rejects_too_deep_query() {
    let app = boot::<AppDepthLimited>("max_depth = 1").await;
    // depth 2 (`root` → `label`) exceeds max_depth = 1.
    let body = submit(&app, "{ root { label } }").await;
    assert!(
        !errors(&body).is_empty(),
        "expected at least one validation error for over-depth query, body = {body}",
    );
    assert!(
        body.get("data").is_some_and(serde_json::Value::is_null),
        "data must be null when validation rejects (rejection runs before resolution)",
    );
}

#[tokio::test]
async fn complexity_limit_rejects_too_complex_query() {
    let app = boot::<AppComplexityLimited>("max_complexity = 1").await;
    // Complexity 2 (`root` + `label`, default 1 per field) exceeds 1.
    let body = submit(&app, "{ root { label } }").await;
    assert!(
        !errors(&body).is_empty(),
        "expected at least one validation error for over-complex query, body = {body}",
    );
    assert!(
        body.get("data").is_some_and(serde_json::Value::is_null),
        "data must be null when validation rejects",
    );
}

#[tokio::test]
async fn a_document_past_a_limit_files_a_failed_operation_and_no_field() {
    let logs = LogCapture::install();
    let app = boot::<AppComplexityLimited>("max_complexity = 1").await;
    submit(&app, "{ root { label } }").await;

    let operations = filed(&logs, nest_rs_graphql::unit::OPERATION);
    assert_eq!(operations.len(), 1);
    assert_eq!(operations[0].field("outcome").as_deref(), Some("error"));
    assert!(filed(&logs, nest_rs_graphql::unit::FIELD).is_empty());
}

/// The line cannot say what refused: a document validation refuses, and one sent
/// without a variable it requires, file it by the names a limit's refusal files it
/// by, and no line quotes what any of the three was answered.
#[tokio::test]
async fn a_document_no_limit_refuses_files_the_line_a_limit_files() {
    let logs = LogCapture::install();
    let app = boot::<AppGenerousLimits>("max_depth = 10").await;
    let too_deep = nested(11);
    let unknown_field = "{ root { nickname } }";
    let variable_left_out = "query ($on: Boolean!) { root @include(if: $on) { label } }";

    let mut said = Vec::new();
    for document in [too_deep.as_str(), unknown_field, variable_left_out] {
        let body = submit(&app, document).await;
        assert!(
            body.get("data").is_some_and(serde_json::Value::is_null),
            "`{document}` is refused before anything runs: {body}",
        );
        let message = errors(&body)
            .first()
            .and_then(|error| error["message"].as_str())
            .unwrap_or_else(|| panic!("`{document}` answers an error: {body}"));
        said.push(message.to_owned());
    }
    assert!(
        said[1].starts_with("Unknown field"),
        "validation refused it, no limit: {said:?}",
    );
    assert_eq!(
        said[2],
        r#"Variable "$on" of required type "Boolean!" was not provided."#,
    );

    let named: Vec<_> = filed(&logs, nest_rs_graphql::unit::OPERATION)
        .into_iter()
        .map(|line| {
            let mut fields = line.fields;
            fields.remove(nest_rs_core::operation_log::DURATION_MS);
            fields
        })
        .collect();
    assert_eq!(named.len(), 3, "one line a document: {named:#?}");
    assert_eq!(named[0].get("outcome").map(String::as_str), Some("error"));
    assert_eq!(
        named[1], named[0],
        "validation's refusal files the limit's line"
    );
    assert_eq!(
        named[2], named[0],
        "a variable's refusal files the limit's line"
    );
    assert!(filed(&logs, nest_rs_graphql::unit::FIELD).is_empty());
    for message in &said {
        assert!(
            !logs.quotes(message),
            "the reason reaches the client alone: {message}",
        );
    }
}

/// On a socket the operation line is a query's or a mutation's: a subscription a
/// limit refuses there files none, so no count of lines says one was refused.
#[tokio::test]
async fn a_subscription_past_a_limit_files_no_operation_line() {
    let logs = LogCapture::install();
    let app = boot::<AppComplexityLimited>("max_complexity = 1").await;
    let mut socket = app.graphql_socket().open();
    socket.connect().await;

    for (id, document, lines) in [
        ("1", "subscription { roots { label } }", 0),
        ("2", "{ root { label } }", 1),
    ] {
        socket.subscribe(id, document);
        let answer = socket.next_item(id).await.expect("the refusal is answered");
        assert!(!errors(&answer).is_empty(), "`{document}`: {answer}");
        let operations = filed(&logs, nest_rs_graphql::unit::OPERATION);
        assert_eq!(operations.len(), lines, "`{document}`: {operations:#?}");
    }
}

/// What a client is answered is the one reading a socket's subscription shares
/// with its query, the first filing no line: each limit refuses both in its own
/// sentence.
#[tokio::test]
async fn a_limit_refuses_a_subscription_in_the_sentence_it_refuses_a_query_in() {
    let refused = [
        (
            "Query is nested too deep.",
            boot::<AppDepthLimited>("max_depth = 1").await,
        ),
        (
            "Query is too complex.",
            boot::<AppComplexityLimited>("max_complexity = 1").await,
        ),
    ];
    for (sentence, app) in refused {
        let mut socket = app.graphql_socket().open();
        socket.connect().await;
        for (id, document) in [
            ("1", "subscription { roots { label } }"),
            ("2", "{ root { label } }"),
        ] {
            socket.subscribe(id, document);
            let answer = socket.next_item(id).await.expect("the refusal is answered");
            assert_eq!(
                answer["errors"][0]["message"], sentence,
                "`{document}`: {answer}",
            );
        }
    }
}

#[tokio::test]
async fn within_limits_still_resolves() {
    let app = boot::<AppGenerousLimits>("generous limits").await;
    let body = submit(&app, "{ root { label } }").await;
    assert!(
        errors(&body).is_empty(),
        "generous limits should not reject, got errors = {:?}",
        errors(&body),
    );
    let label = body
        .pointer("/data/root/label")
        .and_then(|v| v.as_str())
        .expect("data.root.label present");
    assert_eq!(label, "root");
}

/// A document nesting `depth` fields: `chain`, then `next`s, then `end`.
fn nested(depth: usize) -> String {
    let opened = "next { ".repeat(depth - 2);
    let closed = " }".repeat(depth - 2);
    format!("{{ chain {{ {opened}end{closed} }} }}")
}

/// async-graphql refuses a document past its own recursion bound whatever
/// `max_depth` says, which is why `MAX_DEPTH`'s ceiling is the deepest document
/// that bound admits: past it, a limit limits nothing.
#[tokio::test]
async fn no_depth_limit_reaches_past_the_librarys_recursion_bound() {
    let app = boot::<AppNoDepthLimit>("no depth limit").await;
    let ceiling = nest_rs_graphql::GraphqlConfig::MAX_DEPTH
        .bounds()
        .most()
        .count;
    let ceiling = usize::try_from(ceiling).expect("a depth fits");
    let deepest = submit(&app, &nested(ceiling)).await;
    assert!(
        errors(&deepest).is_empty(),
        "the ceiling itself is a document async-graphql serves, got {deepest}",
    );
    let past = submit(&app, &nested(ceiling + 1)).await;
    assert!(
        past.to_string().contains("recursion depth"),
        "one field deeper is refused with no limit set, got {past}",
    );
}
