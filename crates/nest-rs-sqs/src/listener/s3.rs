//! [`S3EventNotification`] — the body Amazon S3 sends a queue its bucket
//! notifies, read: each record's bucket and object key, the key URL-decoded,
//! and the `s3:TestEvent` S3 sends when the notification is configured —
//! whether S3 sent it to the queue or SNS fanned it out there in its envelope.

use serde::Deserialize;

use super::message::decode;
use super::{ForeignMessage, ForeignMessageError};

/// What one S3 event notification says.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum S3EventNotification {
    /// The `s3:TestEvent` S3 sends once a bucket's notification is set up: it
    /// names no object, and a handler answers it `Ok` so it is deleted.
    Test {
        /// The bucket whose notification was set up.
        bucket: String,
    },
    /// The events, one record each.
    Records(Vec<S3EventRecord>),
}

/// One event an S3 notification carries.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct S3EventRecord {
    /// The event, as S3 names it without its `s3:` prefix
    /// (`ObjectCreated:Put`, `ObjectRemoved:Delete`).
    pub event_name: String,
    /// When the event happened, as S3 wrote it (ISO 8601).
    pub event_time: String,
    /// The bucket's region.
    pub aws_region: String,
    /// The bucket's name.
    pub bucket: String,
    /// The object's key, URL-decoded: `+` read as a space, `%XX` as its byte.
    pub key: String,
    /// The object's size in bytes, on a creation.
    pub size: Option<u64>,
    /// The object's ETag, on a creation.
    pub e_tag: Option<String>,
    /// The object's version, on a versioned bucket.
    pub version_id: Option<String>,
    /// S3's ordering of events on one key: a later event's is greater, as a
    /// hexadecimal string compared after padding to equal length.
    pub sequencer: Option<String>,
}

/// The test event's name.
const TEST_EVENT: &str = "s3:TestEvent";

/// The `Type` of the SNS envelope that wraps a notification.
const SNS_NOTIFICATION: &str = "Notification";

/// What the body said, before its keys are decoded: S3's notification, or the
/// SNS envelope a subscription without raw delivery wraps it in.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct S3NotificationBody {
    records: Option<Vec<RawRecord>>,
    event: Option<String>,
    bucket: Option<String>,
    /// The SNS envelope's kind.
    r#type: Option<String>,
    /// The SNS envelope's message: S3's notification, as a JSON string.
    message: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRecord {
    event_name: String,
    #[serde(default)]
    event_time: String,
    #[serde(default)]
    aws_region: String,
    s3: RawS3,
}

#[derive(Deserialize)]
struct RawS3 {
    bucket: RawBucket,
    object: RawObject,
}

#[derive(Deserialize)]
struct RawBucket {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawObject {
    key: String,
    size: Option<u64>,
    e_tag: Option<String>,
    version_id: Option<String>,
    sequencer: Option<String>,
}

impl S3EventNotification {
    /// Read `message`'s body as an S3 event notification: sent straight to the
    /// queue, or fanned out by SNS in its envelope (`{"Type": "Notification",
    /// "Message": "<the notification>"}`), which a subscription without raw
    /// message delivery wraps it in. A body holding neither, or an SNS message
    /// other than a notification, is refused.
    pub fn parse(message: &ForeignMessage) -> Result<Self, ForeignMessageError> {
        let mut raw = message.json::<S3NotificationBody>()?;
        if raw.records.is_none() && raw.event.is_none() && raw.r#type.is_some() {
            // An SNS subscription without raw message delivery wraps the
            // notification; the queue's access policy, which let SNS write,
            // is what vouches for it, as for any message on the queue.
            raw = match (raw.r#type.as_deref(), raw.message.as_deref()) {
                (Some(SNS_NOTIFICATION), Some(inner)) => decode::<S3NotificationBody>(inner)?,
                _ => return Err(ForeignMessageError::NotSnsNotification),
            };
        }
        if raw.event.as_deref() == Some(TEST_EVENT) {
            return Ok(Self::Test {
                bucket: raw.bucket.unwrap_or_default(),
            });
        }
        let Some(records) = raw.records else {
            return Err(ForeignMessageError::NotS3Notification);
        };
        records
            .into_iter()
            .map(|record| {
                Ok(S3EventRecord {
                    event_name: record.event_name,
                    event_time: record.event_time,
                    aws_region: record.aws_region,
                    bucket: record.s3.bucket.name,
                    key: decode_key(&record.s3.object.key)?,
                    size: record.s3.object.size,
                    e_tag: record.s3.object.e_tag,
                    version_id: record.s3.object.version_id,
                    sequencer: record.s3.object.sequencer,
                })
            })
            .collect::<Result<_, _>>()
            .map(Self::Records)
    }
}

/// An object key as S3 encodes it in a notification — form-style: `+` for a
/// space, `%XX` for any other byte — decoded.
fn decode_key(encoded: &str) -> Result<String, ForeignMessageError> {
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'+' => decoded.push(b' '),
            b'%' => {
                let hex = bytes
                    .get(at + 1..at + 3)
                    .and_then(|hex| std::str::from_utf8(hex).ok())
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                    .ok_or(ForeignMessageError::S3Key)?;
                decoded.push(hex);
                at += 2;
            }
            other => decoded.push(other),
        }
        at += 1;
    }
    #[expect(
        clippy::map_err_ignore,
        reason = "the conversion's error carries the key's bytes, a payload value"
    )]
    String::from_utf8(decoded).map_err(|_| ForeignMessageError::S3Key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A notification as S3 sends it for a `PutObject`, verbatim from AWS's
    /// documented event message structure.
    const PUT: &str = r#"{
      "Records": [
        {
          "eventVersion": "2.1",
          "eventSource": "aws:s3",
          "awsRegion": "us-west-2",
          "eventTime": "1970-01-01T00:00:00.000Z",
          "eventName": "ObjectCreated:Put",
          "userIdentity": { "principalId": "AIDAJDPLRKLG7UEXAMPLE" },
          "requestParameters": { "sourceIPAddress": "127.0.0.1" },
          "responseElements": {
            "x-amz-request-id": "C3D13FE58DE4C810",
            "x-amz-id-2": "FMyUVURIY8/IgAtTv8xRjskZQpcIZ9KG4V5Wp6S7S/JRWeUWerMUE5JgHvANOjpD"
          },
          "s3": {
            "s3SchemaVersion": "1.0",
            "configurationId": "testConfigRule",
            "bucket": {
              "name": "ledger-uploads",
              "ownerIdentity": { "principalId": "A3NL1KOZZKExample" },
              "arn": "arn:aws:s3:::ledger-uploads"
            },
            "object": {
              "key": "statements/2026/Q4+report%C3%A9+%2B1.csv",
              "size": 1024,
              "eTag": "d41d8cd98f00b204e9800998ecf8427e",
              "versionId": "096fKKXTRTtl3on89fVO.nfljtsv6qko",
              "sequencer": "0055AED6DCD90281E5"
            }
          }
        }
      ]
    }"#;

    const TEST: &str = r#"{"Service":"Amazon S3","Event":"s3:TestEvent","Time":"2026-12-05T10:00:00.000Z","Bucket":"ledger-uploads","RequestId":"5582815E1AEA5ADF","HostId":"8cLeGAmw098X5cv4Zkwcmo8vvZa3eH3eKxsPzbB9wrR+YstdA6Knx4Ip8EXAMPLE"}"#;

    #[test]
    fn a_put_notification_reads_its_bucket_and_decoded_key() {
        let parsed =
            S3EventNotification::parse(&ForeignMessage::new(PUT, "m-1", 1)).expect("parses");
        let S3EventNotification::Records(records) = parsed else {
            panic!("records expected");
        };
        let [record] = records.as_slice() else {
            panic!("one record expected");
        };
        assert_eq!(record.event_name, "ObjectCreated:Put");
        assert_eq!(record.bucket, "ledger-uploads");
        assert_eq!(record.key, "statements/2026/Q4 reporté +1.csv");
        assert_eq!(record.size, Some(1024));
        assert_eq!(record.aws_region, "us-west-2");
        assert_eq!(record.sequencer.as_deref(), Some("0055AED6DCD90281E5"));
    }

    #[test]
    fn the_test_event_is_recognised() {
        let parsed =
            S3EventNotification::parse(&ForeignMessage::new(TEST, "m-1", 1)).expect("parses");
        assert_eq!(
            parsed,
            S3EventNotification::Test {
                bucket: "ledger-uploads".into()
            }
        );
    }

    #[test]
    fn a_key_that_is_not_url_encoded_utf8_is_refused() {
        assert_eq!(decode_key("a+b%2Fc").expect("decodes"), "a b/c");
        assert!(matches!(
            decode_key("bad%2"),
            Err(ForeignMessageError::S3Key)
        ));
        assert!(matches!(
            decode_key("bad%zz"),
            Err(ForeignMessageError::S3Key)
        ));
        assert!(matches!(decode_key("%FF"), Err(ForeignMessageError::S3Key)));
    }

    /// `notification` in the envelope SNS delivers to a queue subscribed
    /// without raw message delivery, as AWS documents it.
    fn sns(notification: &str) -> String {
        let message = serde_json::to_string(notification).expect("a JSON string");
        format!(
            r#"{{"Type":"Notification","MessageId":"22b80b92-fdea-4c2c-8f9d-bdfb0c7bf324","TopicArn":"arn:aws:sns:us-west-2:123456789012:uploads","Subject":"Amazon S3 Notification","Message":{message},"Timestamp":"2026-12-05T10:00:00.000Z","SignatureVersion":"1","Signature":"EXAMPLE","SigningCertURL":"https://sns.us-west-2.amazonaws.com/SimpleNotificationService-EXAMPLE.pem","UnsubscribeURL":"https://sns.us-west-2.amazonaws.com/?Action=Unsubscribe"}}"#
        )
    }

    #[test]
    fn a_notification_sns_wrapped_reads_as_one_sent_straight() {
        for body in [PUT, TEST] {
            let straight =
                S3EventNotification::parse(&ForeignMessage::new(body, "m-1", 1)).expect("parses");
            let wrapped = S3EventNotification::parse(&ForeignMessage::new(sns(body), "m-1", 1))
                .expect("the envelope is unwrapped");
            assert_eq!(wrapped, straight);
        }
    }

    #[test]
    fn an_sns_message_that_is_no_notification_or_wraps_none_is_refused() {
        let confirmation = r#"{"Type":"SubscriptionConfirmation","Message":"You have chosen to subscribe","Token":"secret-token"}"#;
        let refused = S3EventNotification::parse(&ForeignMessage::new(confirmation, "m-1", 1))
            .expect_err("a confirmation wraps no S3 event");
        assert!(matches!(refused, ForeignMessageError::NotSnsNotification));
        assert!(!refused.to_string().contains("secret-token"));
        let wrapping_garbage = sns("not json");
        assert!(matches!(
            S3EventNotification::parse(&ForeignMessage::new(wrapping_garbage, "m-1", 1)),
            Err(ForeignMessageError::Json { .. })
        ));
    }

    #[test]
    fn a_body_that_is_no_notification_is_refused() {
        assert!(S3EventNotification::parse(&ForeignMessage::new("not json", "m-1", 1)).is_err());
        assert!(matches!(
            S3EventNotification::parse(&ForeignMessage::new(r#"{"other":1}"#, "m-1", 1)),
            Err(ForeignMessageError::NotS3Notification)
        ));
    }
}
