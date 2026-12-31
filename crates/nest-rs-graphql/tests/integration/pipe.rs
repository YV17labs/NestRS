//! Per-argument pipes on GraphQL operations: a `Piped<P>` parameter exposes
//! the pipe's input on the wire, runs the pipe before the body, and surfaces a
//! rejection as a GraphQL error. An argument whose type declares rules is
//! validated there unasked, an optional one when it is given, and so is a
//! `#[field_resolver]`'s, and one async-graphql carries as a `MaybeUndefined`
//! or a `Json` for the value it holds, and one behind a pointer async-graphql
//! decodes. A field of an input object is normalized by the pipes it names.

use std::sync::atomic::{AtomicU32, Ordering};

use async_graphql::{
    EmptyMutation, EmptySubscription, InputObject, InputObjectType, MaybeUndefined, Schema,
    SimpleObject,
};
use nest_rs_core::{input, module};
use nest_rs_graphql::{GraphqlModule, operations, resolver};
use nest_rs_pipes::{Lowercase, ParseArray, Pipe, PipeError, Piped, Trim};
use nest_rs_testing::TestApp;
use validator::Validate;

/// A pipe that always rejects.
struct Reject;

impl Pipe for Reject {
    type In = String;
    type Out = String;
    fn transform(_: String) -> Result<String, PipeError> {
        Err(PipeError::new("bad input"))
    }
}

#[derive(InputObject, Validate)]
struct NameInput {
    #[validate(length(min = 1))]
    name: String,
}

/// Its wire traits by `#[input]`, which holds each field to the rules of its type.
#[input]
#[derive(InputObject)]
struct AuthorInput {
    #[validate(length(min = 1))]
    pen_name: String,
}

#[input]
#[derive(InputObject)]
struct PostInput {
    author: AuthorInput,
    co_authors: Vec<Option<AuthorInput>>,
}

// No doc comment on either: a schema holds it.
// Each field normalized by the pipes it names, whatever async-graphql decodes it from.
#[input]
#[derive(InputObject)]
struct SignUpInput {
    #[pipe(Trim, Lowercase)]
    #[validate(email)]
    email: String,
    #[pipe(Trim)]
    nickname: Option<String>,
    #[pipe(Trim)]
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    city: MaybeUndefined<String>,
    #[pipe(Trim)]
    #[graphql(default)]
    tags: Vec<String>,
}

#[input]
#[derive(InputObject)]
struct TeamInput {
    members: Vec<SignUpInput>,
}

// The same fields, none naming a pipe.
#[input]
#[derive(InputObject)]
#[graphql(name = "SignUpInput")]
struct UnpipedInput {
    email: String,
    nickname: Option<String>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    city: MaybeUndefined<String>,
    #[graphql(default)]
    tags: Vec<String>,
}

#[derive(
    nest_rs_core::__private::serde::Deserialize, nest_rs_core::__private::serde::Serialize, Validate,
)]
#[serde(crate = "nest_rs_core::__private::serde")]
struct Label {
    #[validate(length(min = 1))]
    text: String,
}

#[resolver]
struct PipeResolver;

#[operations]
impl PipeResolver {
    /// `Piped<Trim>`: the SDL arg is `String`; the body sees it trimmed.
    #[query]
    #[public]
    async fn trimmed(&self, raw: Piped<Trim>) -> async_graphql::Result<String> {
        Ok(raw.into_inner())
    }

    /// A rejecting pipe surfaces as a GraphQL error, never reaching the body.
    #[query]
    #[public]
    async fn checked(&self, raw: Piped<Reject>) -> async_graphql::Result<String> {
        Ok(raw.into_inner())
    }

    /// The same rejection from a bare-return operation: the wrapper answers a
    /// `Result` whatever the method returns, so the pipe needs nothing of it.
    #[query]
    #[public]
    async fn checked_bare(&self, raw: Piped<Reject>) -> String {
        raw.into_inner()
    }

    /// A list whose items must parse: a refused item is said, never quoted.
    #[query]
    #[public]
    async fn ids(&self, raw: Piped<ParseArray<u64>>) -> async_graphql::Result<String> {
        Ok(format!("{:?}", raw.into_inner()))
    }

    /// A bare input object whose type declares rules.
    #[query]
    #[public]
    async fn named(&self, input: NameInput) -> async_graphql::Result<String> {
        Ok(input.name)
    }

    /// An input whose fields hold others.
    #[query]
    #[public]
    async fn posted(&self, input: PostInput) -> async_graphql::Result<String> {
        Ok(input.author.pen_name)
    }

    /// An input whose fields name their pipes.
    #[query]
    #[public]
    async fn signed_up(&self, input: SignUpInput) -> async_graphql::Result<String> {
        Ok(format!(
            "{}|{:?}|{:?}|{}",
            input.email,
            input.nickname,
            input.city,
            input.tags.join(",")
        ))
    }

    /// An input holding others whose fields name their pipes.
    #[query]
    #[public]
    async fn first_member(&self, team: TeamInput) -> Option<String> {
        team.members.into_iter().next().map(|member| member.email)
    }

    /// The same input, optional: validated when it is given.
    #[query]
    #[public]
    async fn maybe_named(&self, input: Option<NameInput>) -> async_graphql::Result<String> {
        Ok(input.map_or_else(|| "nobody".to_owned(), |input| input.name))
    }

    /// The same input, possibly undefined: validated when it holds a value.
    #[query]
    #[public]
    async fn undefined_named(
        &self,
        input: MaybeUndefined<NameInput>,
    ) -> async_graphql::Result<String> {
        Ok(match input {
            MaybeUndefined::Value(input) => input.name,
            MaybeUndefined::Null => "null".to_owned(),
            MaybeUndefined::Undefined => "nobody".to_owned(),
        })
    }

    /// A value taken as JSON whose type declares rules.
    #[query]
    #[public]
    async fn labelled(&self, label: async_graphql::Json<Label>) -> async_graphql::Result<String> {
        Ok(label.0.text)
    }

    /// The same JSON value in a list: each item is held to its rules.
    #[query]
    #[public]
    async fn labelled_each(
        &self,
        labels: Vec<async_graphql::Json<Label>>,
    ) -> async_graphql::Result<String> {
        Ok(labels.len().to_string())
    }

    /// The same input in a boxed slice: each item is validated.
    #[query]
    #[public]
    async fn named_each(&self, inputs: Box<[NameInput]>) -> async_graphql::Result<String> {
        Ok(inputs.len().to_string())
    }

    /// The same input, shared.
    #[query]
    #[public]
    async fn named_shared(
        &self,
        input: std::sync::Arc<NameInput>,
    ) -> async_graphql::Result<String> {
        Ok(input.name.clone())
    }
}

#[derive(SimpleObject)]
#[graphql(complex)]
struct Shelf {
    id: i32,
}

/// Counts the field resolver bodies that ran, so a refusal is seen to run
/// before it.
static LABELLED: AtomicU32 = AtomicU32::new(0);

#[resolver]
struct ShelfResolver;

#[operations]
impl ShelfResolver {
    #[query]
    #[public]
    async fn shelf(&self) -> Shelf {
        Shelf { id: 1 }
    }

    /// A field resolver's argument whose type declares rules.
    #[field_resolver]
    async fn label(&self, parent: &Shelf, input: NameInput) -> String {
        LABELLED.fetch_add(1, Ordering::SeqCst);
        format!("{}:{}", parent.id, input.name)
    }
}

#[module(providers = [PipeResolver, ShelfResolver])]
struct PipeFeatureModule;

#[module(imports = [GraphqlModule, PipeFeatureModule])]
struct AppWithPipes;

async fn boot() -> TestApp {
    TestApp::builder()
        .module::<AppWithPipes>()
        .build()
        .await
        .expect("the schema boots and mounts at /graphql")
}

#[tokio::test]
async fn a_piped_arg_runs_the_pipe_before_the_body() {
    let app = boot().await;
    let resp = app
        .http()
        .post("/graphql")
        .body_json(&serde_json::json!({ "query": "{ trimmed(raw: \"  hi  \") }" }))
        .send()
        .await;
    resp.assert_status_is_ok();
    let json = resp.json().await;
    let trimmed = json
        .value()
        .object()
        .get("data")
        .object()
        .get("trimmed")
        .string();
    assert_eq!(trimmed, "hi");
}

/// The first error's message for `query`.
async fn first_error(query: &str) -> String {
    let app = boot().await;
    let resp = app
        .http()
        .post("/graphql")
        .body_json(&serde_json::json!({ "query": query }))
        .send()
        .await;
    resp.assert_status_is_ok();
    let json = resp.json().await;
    let errors = json.value().object().get("errors").array();
    let first = errors.iter().next().expect("the query yields an error");
    first.object().get("message").string().to_owned()
}

#[tokio::test]
async fn a_rejecting_pipe_surfaces_a_graphql_error() {
    assert_eq!(
        first_error("{ checked(raw: \"whatever\") }").await,
        "bad input"
    );
}

#[tokio::test]
async fn a_rejecting_pipe_surfaces_from_a_bare_return_operation() {
    assert_eq!(
        first_error("{ checkedBare(raw: \"whatever\") }").await,
        "bad input"
    );
}

#[tokio::test]
async fn an_optional_input_is_validated_when_it_is_given() {
    assert_eq!(
        first_error("{ maybeNamed(input: { name: \"\" }) }").await,
        "validation failed"
    );

    let app = boot().await;
    let resp = app
        .http()
        .post("/graphql")
        .body_json(&serde_json::json!({ "query": "{ maybeNamed }" }))
        .send()
        .await;
    resp.assert_status_is_ok();
    let json = resp.json().await;
    let named = json
        .value()
        .object()
        .get("data")
        .object()
        .get("maybeNamed")
        .string();
    assert_eq!(named, "nobody");
}

#[tokio::test]
async fn a_field_of_an_input_is_held_to_the_rules_of_its_type() {
    let app = boot().await;
    let query = "query($input: PostInput!) { posted(input: $input) }";
    let post = |names: [&str; 2]| {
        let [author, co_author] = names.map(|name| serde_json::json!({ "penName": name }));
        let input = serde_json::json!({ "author": author, "coAuthors": [null, co_author] });
        let asked = serde_json::json!({ "query": query, "variables": { "input": input } });
        let sent = app.http().post("/graphql").body_json(&asked).send();
        async {
            sent.await
                .json()
                .await
                .value()
                .deserialize::<serde_json::Value>()
        }
    };
    let refused = post(["", ""]).await;
    let message = "length must be at least 1";
    let blank = serde_json::json!({ "penName": [{ "code": "length", "message": message }] });
    assert_eq!(
        refused["errors"][0]["extensions"]["errors"],
        serde_json::json!({ "author": blank, "coAuthors": { "1": blank } }),
        "{refused}",
    );
    let kept = post(["ada", "grace"]).await;
    assert_eq!(kept["data"]["posted"], "ada", "{kept}");
}

#[tokio::test]
async fn a_field_naming_a_pipe_is_normalized_from_a_literal_and_from_a_variable() {
    let app = boot().await;
    let literal = r#"{ signedUp(input: { email: " Ada@X.com ", nickname: " a ", city: " b ", tags: [" c "] }) }"#;
    let normalized = r#"ada@x.com|Some("a")|Value("b")|c"#;
    let answered = crate::graphql_answer(&app, literal).await;
    assert_eq!(answered["data"]["signedUp"], normalized, "{answered}");

    let asked = serde_json::json!({
        "query": "query($input: SignUpInput!) { signedUp(input: $input) }",
        "variables": { "input": {
            "email": " Ada@X.com ", "nickname": " a ", "city": " b ", "tags": [" c "],
        } },
    });
    let sent = app.http().post("/graphql").body_json(&asked).send().await;
    let answered = sent.json().await.value().deserialize::<serde_json::Value>();
    assert_eq!(answered["data"]["signedUp"], normalized, "{answered}");

    let nested = r#"{ firstMember(team: { members: [{ email: " Ada@X.com " }] }) }"#;
    let answered = crate::graphql_answer(&app, nested).await;
    assert_eq!(answered["data"]["firstMember"], "ada@x.com", "{answered}");

    let absent = r#"{ signedUp(input: { email: "ada@x.com", nickname: null }) }"#;
    let answered = crate::graphql_answer(&app, absent).await;
    let read = "ada@x.com|None|Undefined|";
    assert_eq!(answered["data"]["signedUp"], read, "{answered}");
}

#[test]
fn a_field_naming_a_pipe_keeps_its_place_in_the_schema() {
    fn written<T: InputObjectType + 'static>() -> String {
        struct Asked<T>(std::marker::PhantomData<T>);

        #[async_graphql::Object(name = "Query")]
        impl<T: InputObjectType + 'static> Asked<T> {
            async fn asked(&self, input: T) -> bool {
                drop(input);
                true
            }
        }

        let query = Asked::<T>(std::marker::PhantomData);
        Schema::new(query, EmptyMutation, EmptySubscription).sdl()
    }
    let piped = written::<SignUpInput>();
    assert!(piped.contains("input SignUpInput {"), "{piped}");
    assert_eq!(piped, written::<UnpipedInput>());
}

#[tokio::test]
async fn an_input_under_maybe_undefined_is_validated_when_it_holds_a_value() {
    assert_eq!(
        first_error("{ undefinedNamed(input: { name: \"\" }) }").await,
        "validation failed"
    );

    let app = boot().await;
    for (query, answer) in [
        ("{ undefinedNamed }", "nobody"),
        ("{ undefinedNamed(input: null) }", "null"),
        ("{ undefinedNamed(input: { name: \"ok\" }) }", "ok"),
    ] {
        let answered = crate::graphql_answer(&app, query).await;
        assert_eq!(answered["data"]["undefinedNamed"], answer, "{answered}");
    }
}

#[tokio::test]
async fn an_input_behind_a_pointer_is_validated() {
    let app = boot().await;
    let refused = crate::graphql_answer(
        &app,
        "{ namedEach(inputs: [{ name: \"ok\" }, { name: \"\" }]) }",
    )
    .await;
    let error = &refused["errors"][0];
    assert_eq!(error["message"], "validation failed", "{refused}");
    assert_eq!(
        error["extensions"]["errors"],
        serde_json::json!({ "1": { "name": [{ "code": "length" }] } }),
        "{refused}",
    );
    let refused = crate::graphql_answer(&app, "{ namedShared(input: { name: \"\" }) }").await;
    assert_eq!(
        refused["errors"][0]["message"], "validation failed",
        "{refused}"
    );

    let kept = crate::graphql_answer(&app, "{ namedEach(inputs: [{ name: \"ok\" }]) }").await;
    assert_eq!(kept["data"]["namedEach"], "1", "{kept}");
    let kept = crate::graphql_answer(&app, "{ namedShared(input: { name: \"ok\" }) }").await;
    assert_eq!(kept["data"]["namedShared"], "ok", "{kept}");
}

#[tokio::test]
async fn a_json_argument_whose_type_declares_rules_is_refused_before_the_body() {
    let app = boot().await;
    let ask = |text: &'static str| {
        let app = &app;
        async move {
            let resp = app
                .http()
                .post("/graphql")
                .body_json(&serde_json::json!({
                    "query": "query($label: JSON!) { labelled(label: $label) }",
                    "variables": { "label": { "text": text } },
                }))
                .send()
                .await;
            resp.assert_status_is_ok();
            resp.json().await.value().deserialize::<serde_json::Value>()
        }
    };

    let refused = ask("").await;
    let error = &refused["errors"][0];
    assert_eq!(error["message"], "validation failed", "{refused}");
    assert_eq!(
        error["extensions"]["code"],
        nest_rs_core::code::INVALID_ARGUMENT.as_str(),
        "{refused}",
    );
    assert_eq!(
        error["extensions"]["errors"],
        serde_json::json!({ "text": [{ "code": "length" }] }),
        "{refused}",
    );

    let kept = ask("ok").await;
    assert_eq!(kept["data"]["labelled"], "ok", "{kept}");
}

#[tokio::test]
async fn a_json_argument_inside_a_list_is_refused_by_its_position() {
    let app = boot().await;
    let ask = |labels: serde_json::Value| {
        let app = &app;
        async move {
            let resp = app
                .http()
                .post("/graphql")
                .body_json(&serde_json::json!({
                    "query": "query($labels: [JSON!]!) { labelledEach(labels: $labels) }",
                    "variables": { "labels": labels },
                }))
                .send()
                .await;
            resp.assert_status_is_ok();
            resp.json().await.value().deserialize::<serde_json::Value>()
        }
    };

    let refused = ask(serde_json::json!([{ "text": "ok" }, { "text": "" }])).await;
    let error = &refused["errors"][0];
    assert_eq!(error["message"], "validation failed", "{refused}");
    assert_eq!(
        error["extensions"]["code"],
        nest_rs_core::code::INVALID_ARGUMENT.as_str(),
        "{refused}",
    );
    assert_eq!(
        error["extensions"]["errors"],
        serde_json::json!({ "1": { "text": [{ "code": "length" }] } }),
        "{refused}",
    );

    let kept = ask(serde_json::json!([{ "text": "ok" }])).await;
    assert_eq!(kept["data"]["labelledEach"], "1", "{kept}");
}

#[tokio::test]
async fn an_input_keeping_its_rules_is_accepted() {
    let app = boot().await;
    let resp = app
        .http()
        .post("/graphql")
        .body_json(&serde_json::json!({ "query": "{ named(input: { name: \"ok\" }) }" }))
        .send()
        .await;
    resp.assert_status_is_ok();
    let json = resp.json().await;
    let named = json
        .value()
        .object()
        .get("data")
        .object()
        .get("named")
        .string();
    assert_eq!(named, "ok");
}

#[tokio::test]
async fn an_input_breaking_its_rules_is_refused_before_the_body() {
    assert_eq!(
        first_error("{ named(input: { name: \"\" }) }").await,
        "validation failed"
    );
}

#[tokio::test]
async fn a_field_resolver_argument_breaking_its_rules_is_a_field_error_before_the_body() {
    let app = boot().await;
    let ask = |name: &'static str| {
        let query = format!("{{ shelf {{ id label(input: {{ name: \"{name}\" }}) }} }}");
        let app = &app;
        async move {
            let resp = app
                .http()
                .post("/graphql")
                .body_json(&serde_json::json!({ "query": query }))
                .send()
                .await;
            resp.assert_status_is_ok();
            resp.json().await.value().deserialize::<serde_json::Value>()
        }
    };

    let refused = ask("").await;
    let error = &refused["errors"][0];
    assert_eq!(error["message"], "validation failed", "{refused}");
    assert_eq!(
        error["extensions"]["code"],
        nest_rs_core::code::INVALID_ARGUMENT.as_str(),
        "{refused}",
    );
    assert_eq!(
        error["extensions"]["errors"]["name"][0]["code"], "length",
        "{refused}"
    );
    assert_eq!(error["path"], serde_json::json!(["shelf", "label"]));
    assert_eq!(LABELLED.load(Ordering::SeqCst), 0, "the body ran");

    let kept = ask("ok").await;
    assert_eq!(kept["data"]["shelf"]["label"], "1:ok", "{kept}");
}

#[tokio::test]
async fn a_refused_list_item_is_never_quoted_in_the_error() {
    let logs = nest_rs_testing::LogCapture::install();
    let app = boot().await;

    let resp = app
        .http()
        .post("/graphql")
        .body_json(&serde_json::json!({ "query": "{ ids(raw: \"1,sk_live_51HsecretTOKEN,3\") }" }))
        .send()
        .await;

    resp.assert_status_is_ok();
    let body = resp
        .0
        .into_body()
        .into_string()
        .await
        .expect("a readable body");
    assert!(
        !body.contains("sk_live"),
        "the reply quotes the item: {body}"
    );
    let reply: serde_json::Value = serde_json::from_str(&body).expect("a GraphQL response");
    assert!(
        reply["errors"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("u64")),
        "the refusal names what an item must be: {reply}",
    );
    let quoting: Vec<String> = logs
        .events()
        .into_iter()
        .filter(|event| event.fields.values().any(|value| value.contains("sk_live")))
        .map(|event| format!("{} {:?}", event.message, event.fields))
        .collect();
    assert!(quoting.is_empty(), "lines quoting the item: {quoting:#?}");
}
