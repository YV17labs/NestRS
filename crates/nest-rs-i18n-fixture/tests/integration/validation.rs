//! A validation rule says what it refuses in the reader's language, on every edge, and
//! neither what was sent nor a bound read from it.

use nest_rs::core::__private::in_locale;
use nest_rs::core::ToProblem;
use nest_rs::graphql::async_graphql::InputObject;
use nest_rs::http::Json;
use nest_rs::mcp::{McpAccess, McpError, McpModule, Parameters, mcp, tools};
use nest_rs::pipes::validator::Validate;
use nest_rs::pipes::{PipeError, validation_details};
use nest_rs::prelude::*;
use nest_rs::seaorm::ServiceError;
use nest_rs::testing::mcp::{open_session, post_message_with};
use nest_rs::testing::{LogCapture, TestApp, locale};
use serde_json::{Value, json};

const LONGEST: u64 = 3;

#[input]
struct ParcelDto {
    #[validate(email)]
    email: String,
    #[validate(url)]
    page: String,
    #[validate(ip(v4 = true))]
    host: String,
    #[validate(length(min = 2, max = 4))]
    city: String,
    #[validate(length(max = LONGEST))]
    code: String,
    #[validate(contains(pattern = "-"), length(equal = 3))]
    slot: String,
    #[validate(required)]
    name: Option<String>,
    #[validate(range(exclusive_min = 0, max = 5))]
    weight: i64,
    #[validate(range(min = -1.5))]
    height: f64,
    #[validate(must_match(other = "email"))]
    again: String,
    #[validate(length(max = 5, message = t!("orders.note", max = 5)))]
    note: String,
    #[validate(length(max = 1, message = "one letter"))]
    size: String,
}

fn refused() -> Value {
    json!({
        "email": "sk_live_51", "page": "sk_live_51", "host": "sk_live_51", "city": "sk_live_51",
        "code": "sk_live_51", "slot": "sk_live_51", "name": null, "weight": -77, "height": -77.5,
        "again": "sk_live_52", "note": "sk_live_51", "size": "sk_live_51",
    })
}

#[controller(path = "/parcels")]
struct ParcelsController;

#[routes]
impl ParcelsController {
    #[post("/")]
    #[public]
    async fn send(&self, _parcel: Json<ParcelDto>) {}

    /// What a handler answering by hand reads of a refusal, each way it may.
    #[post("/by-hand")]
    #[public]
    async fn by_hand(&self, Json(note): Json<Value>) -> Json<Vec<Value>> {
        let note = NoteDto {
            note: note.to_string(),
        };
        let errors = note.validate().expect_err("too long");
        let refused = PipeError::from(errors.clone());
        let failed = ServiceError::Validation(errors.clone());
        let read = [
            Some(validation_details(&errors)),
            refused.problem().errors(),
            refused.details(),
            refused.into_details(),
            failed.field_errors(),
        ];
        Json(read.into_iter().flatten().collect())
    }
}

#[input]
struct NoteDto {
    #[validate(length(max = 5, message = t!("orders.note", max = 5)))]
    note: String,
}

#[input]
#[derive(InputObject)]
#[graphql(crate = "nest_rs::graphql::async_graphql")]
struct CityDto {
    #[validate(length(max = 4))]
    city: String,
}

#[resolver]
struct ParcelsResolver;

#[operations]
impl ParcelsResolver {
    #[query]
    #[public]
    async fn parcels(&self, city: CityDto) -> usize {
        city.city.len()
    }
}

#[gateway(path = "/ws")]
struct ParcelsGateway;

#[messages]
impl ParcelsGateway {
    #[subscribe_message("parcels")]
    #[public]
    async fn parcels(&self, city: CityDto) -> usize {
        city.city.len()
    }
}

#[mcp(path = "/mcp")]
#[derive(Clone, Default)]
struct ParcelsTool;

#[tools]
impl ParcelsTool {
    /// How many parcels a city awaits.
    #[tool]
    #[public]
    async fn parcels(&self, Parameters(city): Parameters<CityDto>) -> Result<String, McpError> {
        Ok(city.city.len().to_string())
    }
}

#[module(imports = [McpModule::for_root(McpAccess::Public)], providers = [
    ParcelsController, ParcelsResolver, ParcelsGateway, ParcelsTool,
])]
struct ParcelsModule;

/// Each field's messages, as the route answers a reader of `language`.
async fn said_in(language: &str) -> Value {
    let app = TestApp::for_module::<ParcelsModule>().await.expect("boots");
    let asked = app
        .http()
        .post("/parcels")
        .header("accept-language", language);
    let resp = asked.body_json(&refused()).send().await;
    resp.assert_header("content-language", language);
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert!(!body.contains("sk_live") && !body.contains("-77"), "{body}");
    let mut body: Value = serde_json::from_str(&body).expect("JSON");
    let Value::Object(fields) = body["errors"].take() else {
        panic!("no field map: {body}")
    };
    let said = fields.into_iter().map(|(field, failures)| {
        let failures = failures.as_array().expect("failures").iter();
        let said: Vec<Value> = failures.map(|failure| failure["message"].clone()).collect();
        (field, json!(said))
    });
    Value::Object(said.collect())
}

#[tokio::test]
async fn every_rule_says_its_sentence_in_the_readers_language() {
    assert_eq!(
        said_in("en").await,
        json!({
            "email": ["must be a valid email address"],
            "page": ["must be a valid URL"],
            "host": ["must be a valid IPv4 address"],
            "city": ["length must be between 2 and 4"],
            "code": ["length is out of bounds"],
            "slot": ["length must be 3", "must contain `-`"],
            "name": ["is required"],
            "weight": ["is out of range"],
            "height": ["must be at least -1.5"],
            "again": ["does not match the other field"],
            "note": ["Your note is longer than 5 characters."],
            "size": ["one letter"],
        })
    );
    assert_eq!(
        said_in("fr").await,
        json!({
            "email": ["doit être une adresse e-mail valide"],
            "page": ["doit être une URL valide"],
            "host": ["doit être une adresse IPv4 valide"],
            "city": ["la longueur doit être comprise entre 2 et 4"],
            "code": ["la longueur est hors limites"],
            "slot": ["la longueur doit être de 3", "doit contenir `-`"],
            "name": ["est obligatoire"],
            "weight": ["est hors limites"],
            "height": ["doit être au moins -1,5"],
            "again": ["ne correspond pas à l’autre champ"],
            "note": ["Votre note dépasse 5 caractères."],
            "size": ["one letter"],
        })
    );
}

#[tokio::test]
async fn a_refusal_read_by_hand_says_its_sentence_too() {
    let app = TestApp::for_module::<ParcelsModule>().await.expect("boots");
    let asked = app.http().post("/parcels/by-hand");
    let asked = asked.header(FRENCH.0, FRENCH.1);
    let resp = asked.body_json(&json!("sk_live_51")).send().await;
    resp.assert_header("content-language", "fr");
    let said = json!({ "note": [
        { "code": "length", "message": "Votre note dépasse 5 caractères." },
    ] });
    resp.assert_json(json!([said, said, said, said, said]))
        .await;
}

/// One held past the unit it was raised in: a job's record, a layer's of the app.
#[tokio::test]
async fn a_refusal_is_said_where_it_is_read_and_not_where_it_was_raised() {
    let _app = TestApp::for_module::<ParcelsModule>().await.expect("boots");
    let note = NoteDto {
        note: "sk_live_51".to_owned(),
    };
    let errors = note.validate().expect_err("too long");
    let (refused, failed) = in_locale(locale("fr"), || {
        let failed = ServiceError::Validation(errors.clone()).to_problem();
        (PipeError::from(errors), failed.expect("a client's"))
    });
    let said = in_locale(locale("en"), || (refused.details(), failed.errors()));
    let english = json!({ "note": [
        { "code": "length", "message": "Your note is longer than 5 characters." },
    ] });
    assert_eq!(said, (Some(english.clone()), Some(english)));
}

const FRENCH: (&str, &str) = ("accept-language", "fr");
const TOO_LONG: &str = "la longueur doit être d’au plus 4";

#[tokio::test]
async fn an_argument_a_message_and_a_tools_parameters_are_refused_alike() {
    let app = TestApp::for_module::<ParcelsModule>().await.expect("boots");
    let asked = app.http().post("/graphql").header(FRENCH.0, FRENCH.1);
    let query = json!({ "query": r#"{ parcels(city: { city: "sk_live_51" }) }"# });
    let resp = asked.body_json(&query).send().await;
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert!(
        body.contains(TOO_LONG) && !body.contains("sk_live"),
        "{body}"
    );

    let session = open_session(app.http(), "/mcp", None).await;
    let call = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "parcels", "arguments": { "city": "sk_live_51" } },
    });
    let resp = post_message_with(app.http(), "/mcp", Some(&session), None, &[FRENCH], &call).await;
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert!(
        body.contains(TOO_LONG) && !body.contains("sk_live"),
        "{body}"
    );

    let app = TestApp::builder().module::<ParcelsModule>();
    let app = app.build_ws().await.expect("boots");
    let mut socket = app.socket("/ws").header(FRENCH.0, FRENCH.1).connect().await;
    let logs = LogCapture::install();
    socket
        .send("parcels", json!({ "city": "sk_live_51" }))
        .await;
    let refused = socket.next_envelope().await;
    assert_eq!(refused["data"]["errors"]["city"][0]["message"], TOO_LONG);
    assert!(!logs.quotes("longueur"), "a line is the operator's");
    app.close().await;
}
