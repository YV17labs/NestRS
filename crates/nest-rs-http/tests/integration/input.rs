//! `#[input]` carries every derive an HTTP wire DTO needs.

use std::collections::{BTreeMap, HashMap};

use nest_rs_core::{Secret, input, module};
use nest_rs_http::{IntoResponse, Json, StatusCode, controller, routes};
use nest_rs_pipes::validation_details;
use schemars::JsonSchema;
use serde_json::{Value, json};
use validator::{Validate, ValidationErrors};

#[input]
#[derive(Debug)]
struct CreateUser {
    #[validate(length(min = 1))]
    name: String,
}

fn assert_bounds<T: serde::de::DeserializeOwned + Validate + JsonSchema>() {}

#[test]
fn input_derives_deserialize_validate_and_json_schema() {
    assert_bounds::<CreateUser>();
    let schema = serde_json::to_value(schemars::schema_for!(CreateUser)).expect("schema");
    assert!(
        schema["properties"].get("name").is_some(),
        "the generated schema describes the DTO's fields: {schema}",
    );
}

#[test]
fn input_rejects_an_unknown_field_at_parse_time() {
    let err = serde_json::from_str::<CreateUser>(r#"{"name":"ada","is_admin":true}"#)
        .expect_err("an unknown field is refused");
    assert!(
        err.to_string().contains("is_admin"),
        "the error names the offending field: {err}",
    );
}

#[test]
fn input_derives_serialize_so_a_dto_can_be_returned_as_json() {
    fn assert_returnable<T: serde::Serialize>()
    where
        Json<T>: IntoResponse,
    {
    }
    assert_returnable::<CreateUser>();

    let reply = CreateUser {
        name: "ada".to_owned(),
    };
    let body = serde_json::to_value(&reply).expect("an `#[input]` DTO serializes");
    assert_eq!(body["name"], "ada");
}

#[test]
fn input_validation_rules_still_apply() {
    let parsed: CreateUser = serde_json::from_str(r#"{"name":""}"#).expect("parses");
    assert!(
        parsed.validate().is_err(),
        "`#[validate(length(min = 1))]` is live on an `#[input]` DTO",
    );
}

#[input]
struct SignIn {
    #[validate(length(min = 8))]
    #[schemars(with = "String")]
    password: Secret<String>,
}

#[test]
fn input_holds_a_secret_its_rules_judge_its_schema_names_and_no_output_prints() {
    let signed_in: SignIn = serde_json::from_str(r#"{"password":"longenough"}"#).expect("parses");
    assert_eq!(signed_in.password.expose_secret(), "longenough");
    assert!(signed_in.validate().is_ok());
    let written = serde_json::to_string(&signed_in).expect("serializes");
    assert!(!written.contains("longenough"), "{written}");

    let schema = serde_json::to_value(schemars::schema_for!(SignIn)).expect("schema");
    assert_eq!(
        schema["properties"]["password"],
        serde_json::json!({ "type": "string", "minLength": 8 }),
        "the document reads as a `String` under the same rule would",
    );

    let too_short: SignIn = serde_json::from_str(r#"{"password":"hunter2"}"#).expect("parses");
    let refusal = too_short.validate().expect_err("seven characters");
    let refusal = serde_json::to_string(&refusal).expect("serializes");
    assert!(!refusal.contains("hunter2"), "{refusal}");
}

#[input]
struct Address {
    #[validate(length(equal = 2))]
    country: String,
}

/// Methods of the app's own, which the expansion never calls.
#[expect(dead_code, reason = "declared for the expansion to pass by")]
impl Address {
    fn run(&self) {
        unreachable!("the app's own")
    }

    fn check(&self) {
        unreachable!("the app's own")
    }
}

#[input]
struct OrderDto {
    shipping: Address,
    others: Vec<Option<Address>>,
    by_name: HashMap<String, Address>,
    #[validate(skip)]
    draft: Option<Address>,
}

#[controller(path = "/orders")]
struct OrdersController;

#[routes]
impl OrdersController {
    #[post("/")]
    #[public]
    async fn create(&self, Json(order): Json<OrderDto>) -> String {
        let draft = order.draft.map(|draft| draft.country);
        draft.unwrap_or(order.shipping.country)
    }
}

#[module(providers = [OrdersController])]
struct OrdersModule;

/// What a country is refused for.
fn no_country() -> Value {
    json!({ "country": [{ "code": "length", "message": "length must be 2" }] })
}

#[tokio::test]
async fn a_field_is_held_to_the_rules_of_its_type() {
    let client = crate::boot::<OrdersModule>().await;
    let sent = |country: &str| {
        let here = json!({ "country": country });
        let order = json!({
            "shipping": here, "others": [{ "country": "FR" }, here, null],
            "by_name": { "home": here }, "draft": { "country": "FRA" },
        });
        client
            .post("/orders")
            .content_type("application/json")
            .body(order.to_string().into_bytes())
            .send()
    };
    let refused = sent("FRA").await;
    refused.assert_status(StatusCode::BAD_REQUEST);
    let refused = refused.0.into_body().into_string().await.expect("a body");
    let refused: Value = serde_json::from_str(&refused).expect("a problem");
    let expected = json!({
        "shipping": no_country(), "others": { "1": no_country() }, "by_name": { "0": no_country() },
    });
    assert_eq!(refused["errors"], expected);
    sent("FR").await.assert_text("FRA").await;
}

/// Written by hand, as a tagged union's rules are.
#[derive(serde::Serialize, serde::Deserialize, JsonSchema)]
enum Payment {
    Card(Address),
    Cash,
}

impl Validate for Payment {
    fn validate(&self) -> Result<(), ValidationErrors> {
        match self {
            Self::Card(address) => address.validate(),
            Self::Cash => Ok(()),
        }
    }
}

#[input]
#[derive(Default)]
struct Comment {
    #[validate(length(max = 3))]
    body: String,
    #[validate(length(max = 2))]
    replies: Vec<Comment>,
    quoted: Option<Box<Comment>>,
}

#[input]
struct EveryShapeDto {
    by_country: BTreeMap<String, Vec<Address>>,
    pair: (u8, Address),
    boxed: Box<Address>,
    paid: Vec<Payment>,
    r#type: Address,
    unruled: Vec<String>,
    any: Value,
    #[schemars(with = "String")]
    kept: Secret<String>,
    #[cfg(windows)]
    absent: Address,
}

fn said(refused: &impl Validate) -> Value {
    validation_details(&refused.validate().expect_err("refused"))
}

#[test]
fn every_shape_an_argument_is_held_through_a_field_is_too() {
    let far = || Address {
        country: "FRA".to_owned(),
    };
    let refused = EveryShapeDto {
        by_country: BTreeMap::from([("home".to_owned(), vec![far()])]),
        pair: (1, far()),
        boxed: Box::new(far()),
        paid: vec![Payment::Cash, Payment::Card(far())],
        r#type: far(),
        unruled: vec![String::new()],
        any: json!({ "country": "FRA" }),
        kept: Secret::new("FRA".to_owned()),
        #[cfg(windows)]
        absent: far(),
    };
    let expected = json!({
        "by_country": { "0": { "0": no_country() } },
        "pair": { "1": no_country() },
        "boxed": no_country(),
        "paid": { "1": no_country() },
        "r#type": no_country(),
    });
    assert_eq!(said(&refused), expected);
}

fn comment(body: &str, replies: Vec<Comment>) -> Comment {
    let body = body.to_owned();
    Comment {
        body,
        replies,
        ..Comment::default()
    }
}

#[test]
fn a_type_that_holds_itself_is_held_at_each_level() {
    let long = json!([{ "code": "length", "message": "length must be at most 3" }]);
    let sent = Comment {
        quoted: Some(Box::new(comment("quoted", vec![]))),
        ..comment("a", vec![comment("b", vec![comment("nested", vec![])])])
    };
    let expected = json!({
        "replies": { "0": { "replies": { "0": { "body": long } } } },
        "quoted": { "body": long },
    });
    assert_eq!(said(&sent), expected);
}

#[test]
fn a_list_too_long_names_its_length_and_what_it_holds_is_not_looked_at() {
    let sent = comment("a", (0..3).map(|_| comment("too long", vec![])).collect());
    let long = json!([{ "code": "length", "message": "length must be at most 2" }]);
    assert_eq!(said(&sent), json!({ "replies": long }));
}

#[input]
struct Page<T: Validate> {
    items: Vec<T>,
}

#[test]
fn a_generic_input_is_held_to_the_rules_of_what_it_is_given() {
    let country = "FRA".to_owned();
    let page = Page {
        items: vec![Address { country }],
    };
    assert_eq!(said(&page), json!({ "items": { "0": no_country() } }));
}
