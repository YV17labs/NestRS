//! A `Piped<P, E>` refusal is the edge's `400` problem, and its `detail` says
//! what the value had to be, never the value. Every extracted argument whose
//! type declares rules is validated there, whatever extractor carries it, a
//! pipe's source before the pipe runs, once the guards admitted the caller; a
//! map body answers for each value it holds, an optional or a grouped one
//! for what it holds, a list body for each item and a tuple for each element,
//! by its position.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use nest_rs_core::{input, module};
use nest_rs_http::StatusCode;
use nest_rs_http::{Form, Json, Path, Query, controller, routes};
use nest_rs_pipes::{ParseArray, Pipe, PipeError, Piped};

use crate::Refuse;

#[input]
struct Charge {
    #[validate(range(min = 1))]
    amount: u64,
}

/// What `amount` is refused for.
fn too_low() -> serde_json::Value {
    serde_json::json!({ "code": "range", "message": "must be at least 1" })
}

/// Counts the bodies a handler reached, so a refusal is seen to run before it.
static CHARGED: AtomicU32 = AtomicU32::new(0);

/// Counts the charges the pipe read, so a refusal is seen to run before it.
static DOUBLED: AtomicU32 = AtomicU32::new(0);

/// A pipe over a body whose type declares rules.
struct Doubled;

impl Pipe for Doubled {
    type In = Charge;
    type Out = u64;
    fn transform(charge: Charge) -> Result<u64, PipeError> {
        DOUBLED.fetch_add(1, Ordering::SeqCst);
        Ok(charge.amount * 2)
    }
}

/// A pipe over a pair whose second element declares rules.
struct PairDoubled;

impl Pipe for PairDoubled {
    type In = (String, Charge);
    type Out = u64;
    fn transform((_, charge): (String, Charge)) -> Result<u64, PipeError> {
        DOUBLED.fetch_add(1, Ordering::SeqCst);
        Ok(charge.amount * 2)
    }
}

/// A pipe over a boxed list whose items declare rules.
struct Summed;

impl Pipe for Summed {
    type In = Box<[Charge]>;
    type Out = u64;
    fn transform(charges: Box<[Charge]>) -> Result<u64, PipeError> {
        DOUBLED.fetch_add(1, Ordering::SeqCst);
        Ok(charges.iter().map(|charge| charge.amount).sum())
    }
}

#[controller(path = "/pipe")]
struct PipeController;

#[routes]
impl PipeController {
    #[get("/ids/{ids}")]
    #[public]
    async fn ids(&self, ids: Piped<ParseArray<u64>, Path<String>>) -> String {
        format!("{:?}", ids.into_inner())
    }

    #[post("/charge")]
    #[public]
    async fn charge(&self, Json(charge): Json<Charge>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        charge.amount.to_string()
    }

    #[post("/charges")]
    #[public]
    async fn charges(&self, Json(charges): Json<HashMap<String, Charge>>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        charges.len().to_string()
    }

    #[post("/charge/optional")]
    #[public]
    async fn charge_optional(&self, Json(charge): Json<Option<Charge>>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        charge.map_or(0, |charge| charge.amount).to_string()
    }

    #[post("/charges/grouped")]
    #[public]
    async fn charges_grouped(&self, Json(groups): Json<Vec<HashMap<String, Charge>>>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        groups.len().to_string()
    }

    #[post("/charges/listed")]
    #[public]
    async fn charges_listed(&self, Json(charges): Json<Vec<Charge>>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        charges.len().to_string()
    }

    #[post("/charges/paired")]
    #[public]
    async fn charges_paired(&self, Json(pairs): Json<Vec<(String, Charge)>>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        pairs.len().to_string()
    }

    #[post("/charges/boxed")]
    #[public]
    async fn charges_boxed(&self, Json(charges): Json<Box<[Charge]>>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        charges.len().to_string()
    }

    #[post("/charge/paired")]
    #[public]
    async fn charge_paired(&self, Json((_, charge)): Json<(String, Charge)>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        charge.amount.to_string()
    }

    #[post("/charge/paired/doubled")]
    #[public]
    async fn charge_paired_doubled(
        &self,
        Piped(doubled): Piped<PairDoubled, Json<(String, Charge)>>,
    ) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        doubled.to_string()
    }

    #[post("/charges/boxed/summed")]
    #[public]
    async fn charges_boxed_summed(
        &self,
        Piped(summed): Piped<Summed, Json<Box<[Charge]>>>,
    ) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        summed.to_string()
    }

    #[get("/charge")]
    #[public]
    async fn charge_by_query(&self, charge: Query<Charge>) -> String {
        charge.amount.to_string()
    }

    #[post("/charge/form")]
    #[public]
    async fn charge_by_form(&self, charge: Form<Charge>) -> String {
        charge.amount.to_string()
    }

    #[post("/charge/doubled")]
    #[public]
    async fn charge_doubled(&self, Piped(doubled): Piped<Doubled, Json<Charge>>) -> String {
        CHARGED.fetch_add(1, Ordering::SeqCst);
        doubled.to_string()
    }
}

#[module(providers = [PipeController])]
struct PipeModule;

#[tokio::test]
async fn a_refused_list_item_is_never_quoted_in_the_problem() {
    let client = crate::boot::<PipeModule>().await;

    let resp = client
        .get("/pipe/ids/1,sk_live_51HsecretTOKEN,3")
        .send()
        .await;

    let (problem, body) = problem_of(resp).await;
    assert!(
        !body.contains("sk_live"),
        "the problem quotes the item: {body}"
    );
    assert!(
        problem["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("u64")),
        "the refusal names what an item must be: {problem}",
    );
}

/// The `400` problem a refusal answers, parsed, beside the body it was read from.
async fn problem_of(resp: nest_rs_testing::TestResponse) -> (serde_json::Value, String) {
    resp.assert_status(StatusCode::BAD_REQUEST);
    resp.assert_content_type("application/problem+json");
    let body = resp
        .0
        .into_body()
        .into_string()
        .await
        .expect("a readable body");
    let problem = serde_json::from_str(&body).expect("a problem document");
    (problem, body)
}

/// The `400` an argument breaking its type's rules answers: the field named,
/// the submitted value never.
async fn refused_for_its_rules(resp: nest_rs_testing::TestResponse) {
    let (problem, _) = problem_of(resp).await;
    assert_eq!(problem["detail"], "validation failed", "{problem}");
    assert_eq!(problem["errors"]["amount"][0]["code"], "range", "{problem}");
}

#[tokio::test]
async fn a_bare_body_whose_type_declares_rules_is_refused_before_the_handler() {
    let client = crate::boot::<PipeModule>().await;
    let before = CHARGED.load(Ordering::SeqCst);

    refused_for_its_rules(
        client
            .post("/pipe/charge")
            .content_type("application/json")
            .body(br#"{"amount":0}"#.to_vec())
            .send()
            .await,
    )
    .await;

    assert_eq!(CHARGED.load(Ordering::SeqCst), before, "the handler ran");
    client
        .post("/pipe/charge")
        .content_type("application/json")
        .body(br#"{"amount":5}"#.to_vec())
        .send()
        .await
        .assert_text("5")
        .await;
}

#[tokio::test]
async fn a_map_body_whose_values_declare_rules_is_refused_before_the_handler() {
    let client = crate::boot::<PipeModule>().await;
    let before = CHARGED.load(Ordering::SeqCst);

    let resp = client
        .post("/pipe/charges")
        .content_type("application/json")
        .body(br#"{"draft":{"amount":0}}"#.to_vec())
        .send()
        .await;

    let (problem, body) = problem_of(resp).await;
    assert_eq!(problem["detail"], "validation failed", "{problem}");
    assert_eq!(
        problem["errors"],
        serde_json::json!({ "0": { "amount": [too_low()] } }),
    );
    assert!(
        !body.contains("draft"),
        "the problem quotes the key: {body}"
    );
    assert_eq!(CHARGED.load(Ordering::SeqCst), before, "the handler ran");
    client
        .post("/pipe/charges")
        .content_type("application/json")
        .body(br#"{"draft":{"amount":5}}"#.to_vec())
        .send()
        .await
        .assert_text("1")
        .await;
}

#[tokio::test]
async fn an_optional_body_whose_value_declares_rules_is_refused_before_the_handler() {
    let client = crate::boot::<PipeModule>().await;
    let before = CHARGED.load(Ordering::SeqCst);

    refused_for_its_rules(
        client
            .post("/pipe/charge/optional")
            .content_type("application/json")
            .body(br#"{"amount":0}"#.to_vec())
            .send()
            .await,
    )
    .await;

    assert_eq!(CHARGED.load(Ordering::SeqCst), before, "the handler ran");
    for (body, answer) in [(&br#"null"#[..], "0"), (&br#"{"amount":5}"#[..], "5")] {
        client
            .post("/pipe/charge/optional")
            .content_type("application/json")
            .body(body.to_vec())
            .send()
            .await
            .assert_text(answer)
            .await;
    }
}

#[tokio::test]
async fn a_body_of_grouped_maps_is_refused_by_position_before_the_handler() {
    let client = crate::boot::<PipeModule>().await;
    let before = CHARGED.load(Ordering::SeqCst);

    let resp = client
        .post("/pipe/charges/grouped")
        .content_type("application/json")
        .body(br#"[{},{"draft":{"amount":0}}]"#.to_vec())
        .send()
        .await;

    let (problem, body) = problem_of(resp).await;
    assert_eq!(problem["detail"], "validation failed", "{problem}");
    assert_eq!(
        problem["errors"],
        serde_json::json!({ "1": { "0": { "amount": [too_low()] } } }),
    );
    assert!(
        !body.contains("draft"),
        "the problem quotes the key: {body}"
    );
    assert_eq!(CHARGED.load(Ordering::SeqCst), before, "the handler ran");
    client
        .post("/pipe/charges/grouped")
        .content_type("application/json")
        .body(br#"[{"draft":{"amount":5}}]"#.to_vec())
        .send()
        .await
        .assert_text("1")
        .await;
}

#[tokio::test]
async fn a_list_body_is_refused_by_the_position_of_each_failing_item() {
    let client = crate::boot::<PipeModule>().await;
    let before = CHARGED.load(Ordering::SeqCst);

    let resp = client
        .post("/pipe/charges/listed")
        .content_type("application/json")
        .body(br#"[{"amount":5},{"amount":0},{"amount":0}]"#.to_vec())
        .send()
        .await;

    let (problem, _) = problem_of(resp).await;
    assert_eq!(problem["detail"], "validation failed", "{problem}");
    assert_eq!(
        problem["errors"],
        serde_json::json!({
            "1": { "amount": [too_low()] },
            "2": { "amount": [too_low()] },
        }),
    );
    assert_eq!(CHARGED.load(Ordering::SeqCst), before, "the handler ran");
    client
        .post("/pipe/charges/listed")
        .content_type("application/json")
        .body(br#"[{"amount":5}]"#.to_vec())
        .send()
        .await
        .assert_text("1")
        .await;
}

#[tokio::test]
async fn a_body_of_pairs_is_refused_by_the_position_of_the_failing_element() {
    let client = crate::boot::<PipeModule>().await;
    let before = CHARGED.load(Ordering::SeqCst);

    let resp = client
        .post("/pipe/charges/paired")
        .content_type("application/json")
        .body(br#"[["kept",{"amount":5}],["draft",{"amount":0}]]"#.to_vec())
        .send()
        .await;

    let (problem, body) = problem_of(resp).await;
    assert_eq!(problem["detail"], "validation failed", "{problem}");
    assert_eq!(
        problem["errors"],
        serde_json::json!({ "1": { "1": { "amount": [too_low()] } } }),
    );
    assert!(
        !body.contains("draft"),
        "the problem quotes the pair's element 0: {body}"
    );
    assert_eq!(CHARGED.load(Ordering::SeqCst), before, "the handler ran");
    client
        .post("/pipe/charges/paired")
        .content_type("application/json")
        .body(br#"[["kept",{"amount":5}]]"#.to_vec())
        .send()
        .await
        .assert_text("1")
        .await;
}

/// Posts `body` to `path`, as JSON.
async fn posted(client: &crate::Client, path: &str, body: &[u8]) -> nest_rs_testing::TestResponse {
    client
        .post(path)
        .content_type("application/json")
        .body(body.to_vec())
        .send()
        .await
}

#[tokio::test]
async fn a_boxed_list_or_a_pair_bare_or_piped_is_refused_by_position_before_the_pipe_and_the_handler()
 {
    let client = crate::boot::<PipeModule>().await;
    let second_out_of_range = serde_json::json!({ "1": { "amount": [too_low()] } });

    for (path, refused, kept, answer) in [
        (
            "/pipe/charges/boxed",
            &br#"[{"amount":5},{"amount":0}]"#[..],
            &br#"[{"amount":5}]"#[..],
            "1",
        ),
        (
            "/pipe/charge/paired",
            &br#"["draft",{"amount":0}]"#[..],
            &br#"["draft",{"amount":5}]"#[..],
            "5",
        ),
        (
            "/pipe/charges/boxed/summed",
            &br#"[{"amount":5},{"amount":0}]"#[..],
            &br#"[{"amount":5},{"amount":2}]"#[..],
            "7",
        ),
        (
            "/pipe/charge/paired/doubled",
            &br#"["draft",{"amount":0}]"#[..],
            &br#"["draft",{"amount":4}]"#[..],
            "8",
        ),
    ] {
        let (piped, charged) = (
            DOUBLED.load(Ordering::SeqCst),
            CHARGED.load(Ordering::SeqCst),
        );
        let (problem, body) = problem_of(posted(&client, path, refused).await).await;
        assert_eq!(problem["detail"], "validation failed", "{path}: {problem}");
        assert_eq!(problem["errors"], second_out_of_range, "{path}");
        assert!(!body.contains("draft"), "{path} quotes the scalar: {body}");
        assert_eq!(DOUBLED.load(Ordering::SeqCst), piped, "{path}'s pipe ran");
        assert_eq!(
            CHARGED.load(Ordering::SeqCst),
            charged,
            "{path}'s handler ran"
        );
        posted(&client, path, kept).await.assert_text(answer).await;
    }
}

#[tokio::test]
async fn every_extractor_carrying_a_type_with_rules_is_validated() {
    let client = crate::boot::<PipeModule>().await;

    refused_for_its_rules(client.get("/pipe/charge?amount=0").send().await).await;
    refused_for_its_rules(
        client
            .post("/pipe/charge/form")
            .content_type("application/x-www-form-urlencoded")
            .body(b"amount=0".to_vec())
            .send()
            .await,
    )
    .await;
    client
        .get("/pipe/charge?amount=3")
        .send()
        .await
        .assert_text("3")
        .await;
}

#[tokio::test]
async fn a_piped_source_breaking_its_rules_is_refused_before_the_pipe_and_the_handler() {
    let client = crate::boot::<PipeModule>().await;
    let (piped, charged) = (
        DOUBLED.load(Ordering::SeqCst),
        CHARGED.load(Ordering::SeqCst),
    );

    refused_for_its_rules(
        client
            .post("/pipe/charge/doubled")
            .content_type("application/json")
            .body(br#"{"amount":0}"#.to_vec())
            .send()
            .await,
    )
    .await;

    assert_eq!(DOUBLED.load(Ordering::SeqCst), piped, "the pipe ran");
    assert_eq!(CHARGED.load(Ordering::SeqCst), charged, "the handler ran");
    client
        .post("/pipe/charge/doubled")
        .content_type("application/json")
        .body(br#"{"amount":4}"#.to_vec())
        .send()
        .await
        .assert_text("8")
        .await;
}

#[controller(path = "/gated")]
#[use_guards(Refuse)]
struct GatedController;

#[routes]
impl GatedController {
    #[post("/charge")]
    async fn charge(&self, charge: Json<Charge>) -> String {
        charge.amount.to_string()
    }
}

#[module(providers = [Refuse, GatedController])]
struct GatedModule;

#[tokio::test]
async fn a_refused_caller_is_answered_before_its_input_is_validated() {
    let client = crate::boot::<GatedModule>().await;

    client
        .post("/gated/charge")
        .content_type("application/json")
        .body(br#"{"amount":0}"#.to_vec())
        .send()
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

/// The same route written by hand on the vocabulary's extractors: what
/// `#[routes]` answers, case for case. `Piped` is no extractor, so the route
/// extracts the source, then runs the pipe over its value.
async fn on_the_vocabulary() -> crate::Client {
    crate::vocabulary_route(
        nest_rs_http::Method::GET,
        "/pipe/ids/{ids}",
        |req, mut body| async move {
            let raw =
                <Path<String> as nest_rs_http::FromRequest>::from_request(&req, &mut body).await?;
            let ids = Piped::<ParseArray<u64>, Path<String>>::apply(raw.into_inner())
                .map_err(|refused| nest_rs_http::pipe_error(&refused))?;
            Ok(nest_rs_http::IntoResponse::into_response(format!(
                "{:?}",
                ids.into_inner()
            )))
        },
    )
    .await
}

#[tokio::test]
async fn the_vocabulary_answers_each_case_as_6x_did() {
    let six = crate::boot::<PipeModule>().await;
    let seven = on_the_vocabulary().await;
    for path in [
        "/pipe/ids/1,2,3",
        "/pipe/ids/1,sk_live_51HsecretTOKEN,3",
        "/pipe/ids/%2C%2C",
    ] {
        assert_eq!(
            crate::answered(seven.get(path).send().await).await,
            crate::answered(six.get(path).send().await).await,
            "{path}",
        );
    }
}
