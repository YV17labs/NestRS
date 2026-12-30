//! `#[input]` carries every derive an HTTP wire DTO needs.

use std::collections::{BTreeMap, HashMap};

use nest_rs_core::{Secret, input, module};
use nest_rs_http::{Form, IntoResponse, Json, Query, StatusCode, controller, routes};
use nest_rs_pipes::validation_details;
use schemars::JsonSchema;
use serde_json::{Value, json};
use validator::{Validate, ValidationError, ValidationErrors};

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

/// An app's own methods on every type, which the expansion never calls.
#[expect(dead_code, reason = "declared for the expansion to pass by")]
trait Everywhere {
    fn run(&self) {}
    fn check(&self) {}
    fn whole(&self) {}
}

impl<T: ?Sized> Everywhere for T {}

/// A field its app retires is no warning where the DTO is declared.
mod retired {
    #![deny(deprecated)]

    use super::{Address, input};

    #[input]
    pub(super) struct ShippingDto {
        #[deprecated(note = "send `shipping`")]
        pub(super) address: Option<Address>,
        pub(super) shipping: Address,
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
    #[schemars(with = "Address")]
    sealed: Secret<Address>,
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
        sealed: Secret::new(far()),
        #[cfg(windows)]
        absent: far(),
    };
    let expected = json!({
        "by_country": { "0": { "0": no_country() } },
        "pair": { "1": no_country() },
        "boxed": no_country(),
        "paid": { "1": no_country() },
        "type": no_country(),
        "sealed": no_country(),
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

#[input]
struct GiftDto {
    #[serde(flatten)]
    to: Address,
    card: String,
}

#[test]
fn a_flattened_field_is_held_to_the_rules_of_its_type() {
    let sent = r#"{"country":"FRA","card":"with love"}"#;
    let gift: GiftDto = serde_json::from_str(sent).expect("parses");
    assert_eq!(gift.card, "with love");
    assert_eq!(said(&gift), json!({ "to": no_country() }));
}

#[test]
#[expect(deprecated, reason = "the field under test is one its DTO retires")]
fn a_retired_field_is_held_to_its_rules_as_long_as_it_is_read() {
    let sent = |country: &str| {
        let country = country.to_owned();
        Address { country }
    };
    let refused = retired::ShippingDto {
        address: Some(sent("FRA")),
        shipping: sent("FR"),
    };
    assert_eq!(said(&refused), json!({ "address": no_country() }));
}

/// Slices the country, which its own rule makes safe.
fn abroad(order: &ShippedDto) -> Result<(), ValidationError> {
    if &order.shipping.country[..2] == "FR" {
        return Err(ValidationError::new("not_abroad"));
    }
    Ok(())
}

fn short(order: &ShippedDto) -> Result<(), ValidationError> {
    if order.note.len() > 3 {
        return Err(ValidationError::new("long").with_message("said by the function".into()));
    }
    Ok(())
}

#[input]
#[cfg_attr(all(), validate(schema(function = "abroad")))]
#[cfg_attr(any(), validate(schema(function = "absent")))]
#[validate(schema(
    function = short,
    skip_on_field_errors = false,
    code = "too_long",
    message = "say it in three letters"
))]
struct ShippedDto {
    shipping: Address,
    note: String,
}

#[test]
fn a_schema_judges_the_whole_once_what_the_fields_hold_passed_unless_it_says_otherwise() {
    let sent = |country: &str, note: &str| ShippedDto {
        shipping: Address {
            country: country.to_owned(),
        },
        note: note.to_owned(),
    };
    let long = json!({ "code": "too_long", "message": "say it in three letters" });
    let abroad = json!({ "code": "not_abroad" });
    assert_eq!(
        said(&sent("F", "a long note")),
        json!({ "shipping": no_country(), "__all__": [long] }),
        "the first would slice past the country's end, and the second always judges"
    );
    assert_eq!(said(&sent("FR", "")), json!({ "__all__": [abroad] }));
    assert_eq!(
        said(&sent("FR", "a long note")),
        json!({ "__all__": [abroad, long] })
    );
    assert!(sent("BE", "").validate().is_ok());
}

/// A country a form and a query say in one word.
#[derive(serde::Serialize, serde::Deserialize, JsonSchema)]
#[serde(transparent)]
struct Country(String);

impl Validate for Country {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut errors = ValidationErrors::new();
        if self.0.len() != 2 {
            errors.add("code", ValidationError::new("length"));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[input]
struct SearchDto {
    to: Country,
    from: Option<Country>,
}

#[controller(path = "/search")]
struct SearchController;

#[routes]
impl SearchController {
    #[get("/")]
    #[public]
    async fn asked(&self, Query(search): Query<SearchDto>) -> String {
        search.to.0
    }

    #[post("/")]
    #[public]
    async fn sent(&self, Form(search): Form<SearchDto>) -> String {
        search.to.0
    }
}

#[module(providers = [SearchController])]
struct SearchModule;

#[tokio::test]
async fn a_query_and_a_form_are_held_to_the_rules_of_what_their_fields_hold() {
    let client = crate::boot::<SearchModule>().await;
    let form = |sent: &'static str| {
        let form = "application/x-www-form-urlencoded";
        client.post("/search").content_type(form).body(sent).send()
    };
    let refused = [
        client.get("/search?to=FR&from=FRA").send().await,
        form("to=FR&from=FRA").await,
    ];
    for refused in refused {
        refused.assert_status(StatusCode::BAD_REQUEST);
        let refused = refused.0.into_body().into_string().await.expect("a body");
        let refused: Value = serde_json::from_str(&refused).expect("a problem");
        let code = json!({ "from": { "code": [{ "code": "length" }] } });
        assert_eq!(refused["errors"], code);
    }
    let kept = client.get("/search?to=FR&from=BE").send().await;
    kept.assert_text("FR").await;
    form("to=FR").await.assert_text("FR").await;
}
