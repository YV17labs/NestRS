//! What a mail's headers hold beside its addresses and its subject.

use std::collections::BTreeMap;

use nest_rs_config::__private::is_loopback;
use url::Url;

use crate::MailError;
use crate::mailbox::refuse_control;

/// The longest a header's name may be, in characters.
const NAME_MAX: usize = 76;

/// The longest word a line of a header holds beside its name, in bytes: a line stops at
/// 998 characters (RFC 5322, 2.1.1).
pub(crate) const WORD_MAX: usize = 900;

/// What the rest of a mail writes, or a server that takes it.
const OWN: [&str; 13] = [
    "bcc",
    "cc",
    "date",
    "dkim-signature",
    "from",
    "message-id",
    "mime-version",
    "received",
    "reply-to",
    "return-path",
    "sender",
    "subject",
    "to",
];

/// What `unsubscribe` and `in_reply_to` write, each held to its own form.
const KEYED: [&str; 4] = [
    "in-reply-to",
    "list-unsubscribe",
    "list-unsubscribe-post",
    "references",
];

/// Refuse a header no mail holds as `value` under `name`.
pub(crate) fn check(name: &str, value: &str) -> Result<(), MailError> {
    let is_a_name = (1..=NAME_MAX).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if !is_a_name {
        return Err(MailError::invalid(
            "header",
            "is not named by 1 to 76 letters, digits and `-`",
        ));
    }
    if is_among(&OWN, name) || name.to_ascii_lowercase().starts_with("content-") {
        return Err(MailError::invalid(
            "header",
            "is written by the mail itself or by its server",
        ));
    }
    refuse_control("header", value)
}

/// Refuse `headers`, those a deployment adds to every mail, saying what one of them does
/// wrong.
pub(crate) fn check_added(headers: &BTreeMap<String, String>) -> Result<(), String> {
    let mut known: Vec<&str> = Vec::new();
    for (name, value) in headers {
        check(name, value).map_err(|refused| refused.reason())?;
        let why = if is_among(&KEYED, name) {
            "is written by `unsubscribe` or `in_reply_to` alone"
        } else if is_among(&known, name) {
            "stands twice"
        } else if value.trim().is_empty() {
            "has no value"
        } else {
            known.push(name);
            continue;
        };
        return Err(why.to_owned());
    }
    Ok(())
}

/// Whether a key of `#[mail]` writes `name`, in its own form.
pub(crate) fn is_keyed(name: &str) -> bool {
    is_among(&KEYED, name)
}

/// Whether a reader would decode a part of `text` (RFC 2047, 2).
pub(crate) fn looks_encoded(text: &str) -> bool {
    text.split_once("=?")
        .is_some_and(|(_, rest)| rest.contains("?="))
}

fn is_among(names: &[&str], name: &str) -> bool {
    names.iter().any(|known| known.eq_ignore_ascii_case(name))
}

/// The headers by which a reader leaves in one click, at `url` (RFC 8058, 3.1).
pub(crate) fn one_click(url: &str) -> Result<[(String, String); 2], MailError> {
    refuse_control("unsubscribe", url)?;
    let read = Url::parse(url).ok().filter(|url| {
        let is_secure = url.scheme() == "https"
            || (url.scheme() == "http" && url.host_str().is_some_and(is_loopback));
        is_secure && url.as_str().len() <= WORD_MAX
    });
    let Some(url) = read else {
        return Err(MailError::invalid(
            "unsubscribe",
            "is no `https` URL of 900 characters at most",
        ));
    };
    Ok([
        ("List-Unsubscribe".to_owned(), format!("<{url}>")),
        (
            "List-Unsubscribe-Post".to_owned(),
            "List-Unsubscribe=One-Click".to_owned(),
        ),
    ])
}

/// The headers of an answer to the last of `ids`, in the thread they all stand in; none
/// where `ids` is blank (RFC 5322, 3.6.4).
pub(crate) fn answering(ids: &str) -> Result<Vec<(String, String)>, MailError> {
    let ids: Vec<&str> = ids.split_ascii_whitespace().collect();
    if !ids.iter().all(|id| is_message_id(id)) {
        return Err(MailError::invalid(
            "in_reply_to",
            "holds what is no message id: write each as `<id@domain>`, a space between two",
        ));
    }
    Ok(ids.last().map_or_else(Vec::new, |answered| {
        vec![
            ("In-Reply-To".to_owned(), (*answered).to_owned()),
            ("References".to_owned(), ids.join(" ")),
        ]
    }))
}

fn is_message_id(id: &str) -> bool {
    id.len() <= WORD_MAX
        && id.strip_circumfix('<', '>').is_some_and(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'<' | b'>'))
        })
}
