use std::fmt::{self, Display};

use crate::Mailbox;

/// A mail's identifier, RFC 5322's `Message-ID`: `<id@domain>`, the domain its
/// sender's.
///
/// A queued mail's is read off its job's id, so each attempt at it says the same
/// one, and a mailbox that drops duplicates keeps a mail sent twice once. It names
/// no one, so it may stand on a line.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MessageId(String);

impl MessageId {
    pub(crate) fn of(id: impl Display, sender: &Mailbox) -> Self {
        Self(format!("<{id}@{}>", sender.domain()))
    }
}

impl Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stands_at_the_sender_s_domain() {
        let sender: Mailbox = "Acme <no-reply@Acmé.test>".parse().expect("an address");
        assert_eq!(
            MessageId::of("0190", &sender).to_string(),
            "<0190@xn--acm-dma.test>"
        );
    }
}
