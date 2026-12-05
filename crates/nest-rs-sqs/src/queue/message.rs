//! What a message carries beside its body, and the send every filing goes
//! through.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_sdk_sqs::types::{MessageAttributeValue, SendMessageBatchRequestEntry};
use nest_rs_core::Instance;

use crate::{SqsClient, SqsError};

/// The instant, in Unix milliseconds, a job filed with a delay is due at.
pub(crate) const DUE_AT: &str = "nestrs-due-at";
/// The instant, in Unix milliseconds, a job was first filed back unread for a
/// newer release.
pub(crate) const DEFERRED_AT: &str = "nestrs-deferred-at";
/// Why a dead letter ended, as the port's line rendered it.
pub(crate) const REASON: &str = "nestrs-reason";

/// The longest `DelaySeconds` SQS takes.
pub(crate) const LONGEST_DELAY: Duration = Duration::from_secs(15 * 60);

/// The most entries one `SendMessageBatch` takes.
const BATCH_MOST: usize = 10;

/// The most bytes of bodies one `SendMessageBatch` is given: SQS's oldest
/// limit on a batch's payload, which every server speaking its API keeps.
const BATCH_BYTES: usize = 256 * 1024;

/// How far ahead of its instant a delayed job is handed over rather than
/// filed again: the drift between this host's clock and SQS's.
pub(crate) const DUE_SLACK: Duration = Duration::from_secs(1);

/// The body SQS is sent for a dead letter whose record the backend refused:
/// SQS refuses an empty body.
const NO_RECORD: &str = "null";

/// Codes SQS answers a receipt handle no longer current with: the message was
/// received again, deleted, or its visibility lapsed.
const STALE: &[&str] = &[
    "ReceiptHandleIsInvalid",
    "InvalidReceiptHandle",
    "MessageNotInflight",
    "AWS.SimpleQueueService.MessageNotInflight",
    "InvalidParameterValue",
];

/// Whether `code` says a receipt handle is no longer current.
pub(crate) fn stale(code: Option<&str>) -> bool {
    code.is_some_and(|code| STALE.contains(&code))
}

/// Unix milliseconds of `at`.
pub(crate) fn millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

/// The `DelaySeconds` a job due at `due` is sent with at `now`: what remains,
/// rounded up, at most [`LONGEST_DELAY`].
pub(crate) fn delay_secs(due: Option<u64>, now: u64) -> i32 {
    let Some(due) = due else { return 0 };
    let remaining = Duration::from_millis(due.saturating_sub(now));
    let secs = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
    i32::try_from(secs.min(LONGEST_DELAY.as_secs())).unwrap_or(0)
}

/// One message to send.
#[derive(Debug, Default)]
pub(crate) struct Outgoing {
    /// The record, as the port sealed it.
    pub(crate) body: String,
    /// When it is due, in Unix milliseconds, if not at once.
    pub(crate) due_at: Option<u64>,
    /// When it was first filed back for a newer release.
    pub(crate) deferred_at: Option<u64>,
    /// Why it was dead-lettered.
    pub(crate) reason: Option<String>,
}

impl Outgoing {
    /// A message whose body is `record`, refused when it is not UTF-8 — a
    /// record the port sealed always is.
    pub(crate) fn of(record: &[u8]) -> Result<Self, SqsError> {
        let body = if record.is_empty() {
            NO_RECORD.to_owned()
        } else {
            #[expect(
                clippy::map_err_ignore,
                reason = "the conversion's error carries the record's bytes, a payload value"
            )]
            String::from_utf8(record.to_vec()).map_err(|_| SqsError::Call {
                call: "SendMessage",
                reason: "the record is not UTF-8, which a message body must be".to_owned(),
                code: None,
            })?
        };
        Ok(Self {
            body,
            ..Self::default()
        })
    }

    fn attributes(&self) -> Result<Option<HashMap<String, MessageAttributeValue>>, SqsError> {
        let mut attributes = HashMap::new();
        for (name, value) in [(DUE_AT, self.due_at), (DEFERRED_AT, self.deferred_at)] {
            if let Some(value) = value {
                attributes.insert(name.to_owned(), attribute("Number", value.to_string())?);
            }
        }
        if let Some(reason) = self.reason.as_deref().filter(|reason| !reason.is_empty()) {
            attributes.insert(REASON.to_owned(), attribute("String", reason.to_owned())?);
        }
        Ok((!attributes.is_empty()).then_some(attributes))
    }
}

fn attribute(data_type: &str, value: String) -> Result<MessageAttributeValue, SqsError> {
    MessageAttributeValue::builder()
        .data_type(data_type)
        .string_value(value)
        .build()
        .map_err(|error| SqsError::Call {
            call: "SendMessage",
            reason: error.to_string(),
            code: None,
        })
}

/// Send `messages` to the queue at `url`, in batches SQS takes: in order,
/// and not atomic across batches — a failure leaves the batches before it
/// sent.
pub(crate) async fn send<I: Instance>(
    client: &SqsClient<I>,
    url: &str,
    messages: Vec<Outgoing>,
) -> Result<(), SqsError> {
    let now = millis(SystemTime::now());
    let mut batch: Vec<SendMessageBatchRequestEntry> = Vec::new();
    let mut bytes = 0;
    for message in messages {
        let size = message.body.len();
        if !batch.is_empty() && (batch.len() == BATCH_MOST || bytes + size > BATCH_BYTES) {
            send_batch(client, url, std::mem::take(&mut batch)).await?;
            bytes = 0;
        }
        let entry = SendMessageBatchRequestEntry::builder()
            .id(batch.len().to_string())
            .delay_seconds(delay_secs(message.due_at, now))
            .set_message_attributes(message.attributes()?)
            .message_body(message.body)
            .build()
            .map_err(|error| SqsError::Call {
                call: "SendMessageBatch",
                reason: error.to_string(),
                code: None,
            })?;
        batch.push(entry);
        bytes += size;
    }
    if !batch.is_empty() {
        send_batch(client, url, batch).await?;
    }
    Ok(())
}

async fn send_batch<I: Instance>(
    client: &SqsClient<I>,
    url: &str,
    entries: Vec<SendMessageBatchRequestEntry>,
) -> Result<(), SqsError> {
    let sent = client
        .sdk()
        .send_message_batch()
        .queue_url(url)
        .set_entries(Some(entries))
        .send()
        .await
        .map_err(|error| SqsError::call("SendMessageBatch", &error))?;
    match sent.failed().first() {
        None => Ok(()),
        Some(failed) => Err(SqsError::Call {
            call: "SendMessageBatch",
            reason: format!(
                "{} of the batch's messages refused: {}{}",
                sent.failed().len(),
                failed.code(),
                failed
                    .message()
                    .map(|message| format!(": {message}"))
                    .unwrap_or_default(),
            ),
            code: Some(failed.code().to_owned()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delay_is_rounded_up_and_capped_at_fifteen_minutes() {
        assert_eq!(delay_secs(None, 1_000), 0);
        assert_eq!(delay_secs(Some(500), 1_000), 0, "a past instant is now");
        assert_eq!(delay_secs(Some(1_001), 1_000), 1);
        assert_eq!(delay_secs(Some(3_000), 1_000), 2);
        assert_eq!(delay_secs(Some(1_000 + 3_600_000), 1_000), 900);
    }

    #[test]
    fn only_a_handle_no_longer_current_is_stale() {
        assert!(stale(Some("ReceiptHandleIsInvalid")));
        assert!(stale(Some("AWS.SimpleQueueService.MessageNotInflight")));
        assert!(!stale(Some("AccessDenied")));
        assert!(!stale(None));
    }

    #[test]
    fn an_empty_record_is_sent_as_a_placeholder_and_attributes_are_set_when_held() {
        let message = Outgoing::of(&[]).expect("an empty record");
        assert_eq!(message.body, NO_RECORD);
        assert!(message.attributes().expect("built").is_none());
        let message = Outgoing {
            due_at: Some(7),
            reason: Some("boom".to_owned()),
            ..Outgoing::of(b"{}").expect("a record")
        };
        let attributes = message.attributes().expect("built").expect("some");
        assert_eq!(
            attributes.get(DUE_AT).and_then(|a| a.string_value()),
            Some("7")
        );
        assert_eq!(
            attributes.get(REASON).and_then(|a| a.string_value()),
            Some("boom")
        );
        assert!(Outgoing::of(&[0xff]).is_err());
    }
}
