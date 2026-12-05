//! [`ForeignMessage`] — one message a listener hands its handler: the body as
//! the sender wrote it, and what SQS says about it.

use std::collections::HashMap;

use aws_sdk_sqs::types::{Message, MessageAttributeValue, MessageSystemAttributeName};
use nest_rs_core::DecodeError;
use serde::de::DeserializeOwned;

/// One message received from a listener's queue. Its `Debug` prints the
/// body's length, never the body.
pub struct ForeignMessage {
    body: String,
    message_id: String,
    receive_count: u32,
    attributes: HashMap<String, MessageAttributeValue>,
}

/// A message body that is not what its handler reads. It names where and what
/// kind of failure, never a byte of the body.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ForeignMessageError {
    /// The body is not the JSON the type expects.
    #[error("the SQS message's body is not the JSON `{expected}` reads: {decode}")]
    Json {
        /// The type the body was read as.
        expected: String,
        /// What did not decode, without the value.
        decode: DecodeError,
    },
    /// An S3 event record names an object key that is not URL-encoded UTF-8.
    #[error("an S3 event record's object key is not URL-encoded UTF-8")]
    S3Key,
    /// The body holds neither S3's records nor its test event.
    #[error(
        "the SQS message's body is no S3 event notification: it holds neither `Records` nor \
         S3's test event"
    )]
    NotS3Notification,
    /// The body is an SNS message other than a notification — a subscription's
    /// confirmation, for one — so it wraps no S3 event.
    #[error("the SQS message's body is an SNS message other than a `Notification`")]
    NotSnsNotification,
}

/// `text` read as the JSON `T`, a failure naming the type and where, never the
/// value.
pub(crate) fn decode<T: DeserializeOwned>(text: &str) -> Result<T, ForeignMessageError> {
    serde_json::from_str(text).map_err(|error| ForeignMessageError::Json {
        expected: nest_rs_core::__private::short_type_name::<T>(),
        decode: DecodeError::new(&error),
    })
}

impl ForeignMessage {
    /// The message `message` SQS handed over.
    pub(crate) fn received(message: Message) -> Self {
        let receive_count = message
            .attributes()
            .and_then(|attributes| {
                attributes.get(&MessageSystemAttributeName::ApproximateReceiveCount)
            })
            .and_then(|count| count.parse::<u32>().ok())
            .unwrap_or(1);
        Self {
            body: message.body.unwrap_or_default(),
            message_id: message.message_id.unwrap_or_default(),
            receive_count,
            attributes: message.message_attributes.unwrap_or_default(),
        }
    }

    /// A message built by hand, for a handler's own tests.
    pub fn new(body: impl Into<String>, message_id: impl Into<String>, receive_count: u32) -> Self {
        Self {
            body: body.into(),
            message_id: message_id.into(),
            receive_count,
            attributes: HashMap::new(),
        }
    }

    /// The body, as the sender wrote it.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// The body read as the JSON `T`.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, ForeignMessageError> {
        decode(&self.body)
    }

    /// SQS's id of the message, the same on every delivery of it.
    pub fn message_id(&self) -> &str {
        &self.message_id
    }

    /// How many times SQS has handed the message over, this time included
    /// (`ApproximateReceiveCount`): `1` on the first delivery.
    pub fn receive_count(&self) -> u32 {
        self.receive_count
    }

    /// The string value of the message attribute `name`, a `String` or
    /// `Number` one.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .get(name)
            .and_then(MessageAttributeValue::string_value)
    }

    /// Every message attribute the sender set, by name.
    pub fn attributes(&self) -> &HashMap<String, MessageAttributeValue> {
        &self.attributes
    }
}

impl std::fmt::Debug for ForeignMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForeignMessage")
            .field("message_id", &self.message_id)
            .field("receive_count", &self.receive_count)
            .field("body_bytes", &self.body.len())
            .field("attributes", &self.attributes.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, serde::Deserialize)]
    struct Upload {
        size: u64,
    }

    #[test]
    fn the_body_reads_as_json_and_a_failure_quotes_none_of_it() {
        let message = ForeignMessage::new(r#"{"size": 7}"#, "m-1", 1);
        assert_eq!(message.json::<Upload>().expect("decodes").size, 7);
        let refused = ForeignMessage::new(r#"{"size": "sk_live_secret"}"#, "m-2", 1)
            .json::<Upload>()
            .expect_err("a string is no size");
        let said = refused.to_string();
        assert!(said.contains("Upload"), "{said}");
        assert!(!said.contains("sk_live_secret"), "{said}");
    }

    #[test]
    fn debug_prints_no_body() {
        let message = ForeignMessage::new("sk_live_secret", "m-1", 3);
        let printed = format!("{message:?}");
        assert!(!printed.contains("sk_live_secret"), "{printed}");
        assert!(printed.contains("m-1"), "{printed}");
    }

    #[test]
    fn a_received_message_reads_its_count_and_attributes() {
        let message = Message::builder()
            .body("{}")
            .message_id("m-9")
            .attributes(MessageSystemAttributeName::ApproximateReceiveCount, "4")
            .message_attributes(
                "origin",
                MessageAttributeValue::builder()
                    .data_type("String")
                    .string_value("ledger")
                    .build()
                    .expect("built"),
            )
            .build();
        let message = ForeignMessage::received(message);
        assert_eq!(message.receive_count(), 4);
        assert_eq!(message.message_id(), "m-9");
        assert_eq!(message.attribute("origin"), Some("ledger"));
        assert_eq!(message.attribute("absent"), None);
    }
}
