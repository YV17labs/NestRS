//! `Parameters<T>` refuses arguments that do not decode without quoting the
//! value into the model's transcript, as rmcp's own extractor does.

use nest_rs_core::{input, module};
use nest_rs_mcp::model::{GetPromptResult, PromptMessage, Role};
use nest_rs_mcp::rmcp::serde_json::json;
use nest_rs_mcp::{McpError, Parameters, mcp, tools};
use nest_rs_testing::TestApp;
use nest_rs_testing::mcp::{call_method, call_tool_with, open_session, result};

const PATH: &str = "/mcp/charges";

const SECRET: &str = "sk_live_51HsecretTOKEN";

#[input]
struct ChargeArgs {
    amount: u64,
}

#[input]
struct Address {
    #[validate(length(equal = 2))]
    country: String,
}

#[input]
struct ShipArgs {
    to: Address,
    or: Vec<Option<Address>>,
}

#[mcp(path = "/mcp/charges")]
#[derive(Clone, Default)]
struct ChargeTool;

#[tools]
impl ChargeTool {
    /// Charge an amount.
    #[tool]
    #[public]
    async fn charge(&self, Parameters(args): Parameters<ChargeArgs>) -> Result<String, McpError> {
        Ok(args.amount.to_string())
    }

    /// Ship to an address.
    #[tool]
    #[public]
    async fn ship(&self, Parameters(args): Parameters<ShipArgs>) -> Result<String, McpError> {
        Ok(args.to.country)
    }

    /// Draft a receipt for an amount.
    #[prompt]
    #[public]
    async fn receipt(
        &self,
        Parameters(args): Parameters<ChargeArgs>,
    ) -> Result<GetPromptResult, McpError> {
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(
            Role::User,
            args.amount.to_string(),
        )]))
    }
}

#[module(imports = [crate::open_mcp()], providers = [ChargeTool])]
struct ChargeModule;

async fn boot() -> TestApp {
    TestApp::for_module::<ChargeModule>()
        .await
        .expect("a host taking typed arguments boots")
}

/// `isError` is the form the MCP specification gives an input error. An unknown
/// key is the client's value too.
#[tokio::test]
async fn a_tool_s_arguments_that_do_not_decode_are_refused_without_their_value() {
    let app = boot().await;
    for (arguments, said) in [
        (
            json!({ "amount": SECRET }),
            "failed to deserialize parameters: argument `amount`: invalid type: a string, expected u64",
        ),
        (
            json!({ "amount": 1, SECRET: 1 }),
            "failed to deserialize parameters: unknown field, expected `amount`",
        ),
    ] {
        let body = call_tool_with(app.http(), PATH, "charge", None, arguments).await;
        let answer = result(&body);
        assert_eq!(answer["result"]["isError"], json!(true), "{answer}");
        assert_eq!(
            answer["result"]["content"][0]["text"],
            json!(said),
            "{answer}"
        );
        assert!(!body.contains(SECRET), "{body}");
    }

    let body = call_tool_with(app.http(), PATH, "charge", None, json!({ "amount": 7 })).await;
    assert_eq!(result(&body)["result"]["content"][0]["text"], json!("7"));
}

#[tokio::test]
async fn a_field_of_a_tool_s_arguments_is_held_to_the_rules_of_its_type() {
    let app = boot().await;
    let ship = |country: &str| {
        let to = json!({ "country": country });
        let arguments = json!({ "to": to, "or": [null, to] });
        async { call_tool_with(app.http(), PATH, "ship", None, arguments).await }
    };
    let body = ship("FRA").await;
    let refused = result(&body);
    let far = json!({ "country": [{ "code": "length", "message": "length must be 2" }] });
    assert_eq!(refused["error"]["message"], "validation failed", "{body}");
    assert_eq!(
        refused["error"]["data"]["errors"],
        json!({ "to": far, "or": { "1": far } }),
        "{body}"
    );
    assert_eq!(
        result(&ship("FR").await)["result"]["content"][0]["text"],
        json!("FR")
    );
}

#[tokio::test]
async fn a_prompt_s_arguments_that_do_not_decode_are_refused_without_their_value() {
    let app = boot().await;
    let session = open_session(app.http(), PATH, None).await;
    let body = call_method(
        app.http(),
        PATH,
        &session,
        None,
        "prompts/get",
        json!({ "name": "receipt", "arguments": { "amount": SECRET } }),
    )
    .await;
    let answer = result(&body);
    assert_eq!(answer["error"]["code"], json!(-32602), "{answer}");
    assert_eq!(
        answer["error"]["message"],
        json!(
            "failed to deserialize parameters: argument `amount`: invalid type: a string, expected u64"
        ),
    );
    assert_eq!(
        answer["error"]["data"],
        json!({ "code": "INVALID_ARGUMENT" }),
        "the class HTTP's 400 names for a body that does not decode: {answer}",
    );
    assert!(!body.contains(SECRET), "{body}");
}
