//! What SQS answers a receipt handle that no longer holds its message.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_handle_no_longer_current_is_stale() {
        assert!(stale(Some("ReceiptHandleIsInvalid")));
        assert!(stale(Some("AWS.SimpleQueueService.MessageNotInflight")));
        assert!(!stale(Some("AccessDenied")));
        assert!(!stale(None));
    }
}
