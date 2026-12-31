//! The framework's own sentences a client reads, said in its language: each is written
//! in English, which is the key a wording of another language is held under.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use serde_json::Value;

use crate::locale;
use crate::opaque::{OPAQUE_CLIENT_MESSAGE, UNAVAILABLE_CLIENT_MESSAGE};

/// `text` in the reader's language where it is one of the framework's sentences, and as
/// it is otherwise: one an app wrote is said already.
///
/// Called where an edge writes its answer, never where a refusal is built, so no log line
/// holds a sentence in the reader's language.
pub fn said<'a>(text: impl Into<Cow<'a, str>>) -> Cow<'a, str> {
    let text = text.into();
    locale::worded(&text).map_or(text, Cow::Borrowed)
}

/// A validation rule's message that is no sentence as written: one holding the rule's
/// bounds, or one standing for an app's `t!`. Submitted by the decorator emitting the rule.
pub struct Message {
    /// What the rule carries, and a log line reads.
    pub written: &'static str,
    /// It in the reader's language.
    pub said: fn() -> String,
}

crate::inventory::collect!(Message);

/// A field map as an edge writes it: each rule's message in the reader's language.
pub fn said_errors(mut errors: Value) -> Value {
    say_messages(&mut errors);
    errors
}

fn say_messages(errors: &mut Value) {
    match errors {
        Value::Array(failures) => failures.iter_mut().for_each(say_messages),
        Value::Object(members) => {
            for (name, member) in members {
                match member {
                    // A field of that name holds its own failures, never a text.
                    Value::String(written) if name == "message" => *written = said_message(written),
                    member => say_messages(member),
                }
            }
        }
        _ => {}
    }
}

fn said_message(written: &str) -> String {
    static MESSAGES: LazyLock<HashMap<&str, &Message>> = LazyLock::new(|| {
        let messages = crate::inventory::iter::<Message>();
        messages.map(|message| (message.written, message)).collect()
    });
    match MESSAGES.get(written) {
        Some(message) => (message.said)(),
        None => said(written).into_owned(),
    }
}

macro_rules! sentences {
    ($($(#[$doc:meta])* $name:ident = $text:literal;)*) => {
        /// Each sentence a crate of the framework answers, by what it refuses.
        pub mod constants {
            $($(#[$doc])* pub const $name: &str = $text;)*
        }

        const SENTENCES: &[&str] = &[$(constants::$name),*];
    };
}

// One a refusal fills holds each value as `%{name}`, as an app's own does.
sentences! {
    /// A credential whose check failed.
    AUTHENTICATION_FAILED = "authentication failed";
    /// What a credential is checked against did not answer.
    AUTHENTICATION_UNAVAILABLE = "authentication unavailable";
    /// A request carrying no credential.
    MISSING_CREDENTIALS = "missing credentials";
    /// A password that is not the account's, or an account that is not there.
    INVALID_CREDENTIALS = "invalid credentials";
    /// A token that does not verify.
    INVALID_TOKEN = "invalid token";
    /// A route served while developing alone.
    DEVELOPMENT_ONLY = "development-only route";
    /// A caller no principal backs.
    UNAUTHENTICATED = "unauthenticated";
    /// A caller holding no grant on what it asks.
    FORBIDDEN = "forbidden";
    /// A token too narrow: RFC 6750 §3.1's description of `insufficient_scope`.
    INSUFFICIENT_SCOPE = "the request requires higher privileges than provided by the access token";
    /// A caller over its limit.
    RATE_LIMITED = "Too Many Requests";
    /// An input a rule refuses.
    VALIDATION_FAILED = "validation failed";
    /// A value `validator`'s `required` misses.
    REQUIRED = "is required";
    /// A text no `type` reads.
    NOT_PARSED = "must be a valid %{type}";
    /// An item of a list no `type` reads.
    ITEM_NOT_PARSED = "item %{position} must be a valid %{type}";
    /// A text that is no UUID.
    NOT_A_UUID = "must be a valid UUID";
    /// A UUID of another variant.
    NOT_AN_RFC_UUID = "must be an RFC 9562 UUID";
    /// A UUID of another version.
    NOT_THE_UUID_VERSION = "must be a UUID v%{version}";
    /// An `id` argument that is no UUID.
    ID_NOT_A_UUID = "id must be a UUID";
    /// A page's start no page issued.
    NOT_A_CURSOR = "not a cursor this endpoint issued";
    /// The same, for a query parameter.
    AFTER_PARAMETER = "query parameter `after`: %{why}";
    /// The same, for a GraphQL argument, as async-graphql words one.
    AFTER_ARGUMENT = r#"Invalid value for argument "after", %{why}"#;
    /// A WebSocket message a pipe refuses.
    MESSAGE_REFUSED = "invalid %{what} for `%{event}`: %{why}";
    /// An uploaded file over the size its route takes.
    FILE_TOO_LARGE = "the file `%{part}` is larger than %{max} bytes";
    /// An uploaded file of no bytes.
    FILE_EMPTY = "the file `%{part}` is empty";
    /// An uploaded file whose bytes show a type its route does not take.
    FILE_TYPE_REFUSED = "the file `%{part}` is none of the types taken here: %{types}";
}

/// Each class of [`code`](crate::code) in words, what a refusal saying nothing more is
/// answered with. The two a server failure answers have a sentence of their own.
const CLASSES: &[&str] = &[
    OPAQUE_CLIENT_MESSAGE,
    UNAVAILABLE_CLIENT_MESSAGE,
    "insufficient scope",
    "rate limited",
    "invalid argument",
    "not found",
    "conflict",
    "method not allowed",
    "not acceptable",
    "request timeout",
    "gone",
    "precondition failed",
    "content too large",
    "unsupported media type",
    "range not satisfiable",
    "upgrade required",
];

/// What a validation rule declaring no message is said to be.
const RULES: &[&str] = nest_rs_core_macros::rule_sentences!();

/// Every sentence of the framework's a wording may hold.
pub fn sentences() -> impl Iterator<Item = &'static str> {
    SENTENCES.iter().chain(CLASSES).chain(RULES).copied()
}

/// A sentence of the framework's holding values, itself in English: a log line and a
/// `Display` read it so, and an edge answers what [`said`](Self::said) makes of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sentence {
    template: &'static str,
    values: Vec<(&'static str, Cow<'static, str>)>,
}

impl Sentence {
    /// `template`, one of this module's, filled with `values`, each the framework's own
    /// or one an answer already named: never what a caller sent and is not told.
    pub fn new<const N: usize>(
        template: &'static str,
        values: [(&'static str, Cow<'static, str>); N],
    ) -> Self {
        Self {
            template,
            values: values.into(),
        }
    }

    /// It in the reader's language, and why it is refused too, a sentence of its own.
    pub fn said(&self) -> String {
        self.saying(|name, value| match name {
            "why" => said(value).into_owned(),
            _ => value.to_owned(),
        })
    }

    /// The same, each value written by `write`: the numbers a rule is bound by.
    pub fn said_writing(&self, write: fn(&str) -> String) -> String {
        self.saying(|_, value| write(value))
    }

    /// Whole in English where the reader's language does not say it.
    fn saying(&self, value: impl Fn(&str, &str) -> String) -> String {
        match locale::worded(self.template) {
            Some(said) => fill(said, |name| Some(value(name, self.value(name)?).into())),
            None => self.to_string(),
        }
    }

    fn value(&self, name: &str) -> Option<&Cow<'static, str>> {
        let (_, value) = self.values.iter().find(|(named, _)| *named == name)?;
        Some(value)
    }
}

impl fmt::Display for Sentence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&fill(self.template, |name| {
            self.value(name).map(|value| Cow::Borrowed(&**value))
        }))
    }
}

/// `template` with each `%{name}` replaced by its value, never searched for names itself.
pub fn fill<'a>(template: &str, value: impl Fn(&str) -> Option<Cow<'a, str>>) -> String {
    let mut filled = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, named)) = rest.split_once("%{") {
        let Some((name, after)) = named.split_once('}') else {
            break;
        };
        filled.push_str(before);
        filled.push_str(&value(name).unwrap_or_default());
        rest = after;
    }
    filled + rest
}

#[cfg(test)]
mod tests {
    use super::constants::*;
    use super::*;
    use crate::__private::speak;
    use crate::{Problem, code};

    /// The app speaks English, upside down.
    fn speak_upside_down() {
        let wordings = [
            (FORBIDDEN, "NEDDIBROF"),
            ("not found", "DNUOF TON"),
            ("internal error", "RORRE"),
            (NOT_A_CURSOR, "ROSRUC ON"),
            (AFTER_PARAMETER, "%{why} :`after`"),
            (NOT_PARSED, "%{type} DILAV A"),
        ];
        let wordings = wordings.map(|(english, said)| (english, [("en", said)].into()));
        speak(vec!["en"], vec![], "en", wordings.into());
    }

    #[test]
    fn a_sentence_of_the_frameworks_is_said_and_any_other_left_as_it_is() {
        assert_eq!(said(FORBIDDEN), "forbidden", "before any boot");
        speak_upside_down();
        assert_eq!(said(FORBIDDEN), "NEDDIBROF");
        assert_eq!(said("not yours"), "not yours");
    }

    #[test]
    fn a_filled_sentence_is_english_until_it_is_said() {
        speak_upside_down();
        let refused = Sentence::new(AFTER_PARAMETER, [("why", NOT_A_CURSOR.into())]);
        assert_eq!(
            refused.to_string(),
            "query parameter `after`: not a cursor this endpoint issued"
        );
        assert_eq!(refused.said(), "ROSRUC ON :`after`");

        let holding_a_name = Sentence::new(NOT_PARSED, [("type", "%{type} %{".into())]);
        assert_eq!(holding_a_name.said(), "%{type} %{ DILAV A");

        let named_as_a_sentence = Sentence::new(NOT_PARSED, [("type", FORBIDDEN.into())]);
        assert_eq!(named_as_a_sentence.said(), "forbidden DILAV A");
        let unworded = Sentence::new(AFTER_ARGUMENT, [("why", NOT_A_CURSOR.into())]);
        assert_eq!(
            unworded.said(),
            unworded.to_string(),
            "whole, never by halves"
        );
    }

    #[test]
    fn a_problem_is_said_to_its_client_and_read_in_english() {
        speak_upside_down();
        let said = |problem: &Problem| problem.client_message().into_owned();
        assert_eq!(said(&Problem::new(404, code::NOT_FOUND)), "DNUOF TON");
        assert_eq!(said(&Problem::new(500, code::INTERNAL)), "RORRE");

        let forbidden = Problem::new(403, code::FORBIDDEN).with_detail(FORBIDDEN);
        assert_eq!(said(&forbidden), "NEDDIBROF");
        assert_eq!(forbidden.detail(), Some(FORBIDDEN));

        let refused = Problem::new(400, code::INVALID_ARGUMENT)
            .__saying(Sentence::new(NOT_PARSED, [("type", "bool".into())]));
        assert_eq!(said(&refused), "bool DILAV A");
        assert_eq!(refused.detail(), Some("must be a valid bool"));
        let reworded = refused.with_detail("true or false");
        assert_eq!(said(&reworded), "true or false");
    }

    crate::inventory::submit! {
        Message { written: "at most 10", said: || String::from("01 TSOM TA") }
    }

    #[test]
    fn a_field_map_is_said_at_every_depth_and_where_it_is_read() {
        speak_upside_down();
        let errors = serde_json::json!({
            "message": [{ "code": "length", "message": "at most 10" }],
            "items": { "1": { "name": [{ "code": "forbidden", "message": "forbidden" }] } },
            "slug": [{ "code": "taken", "message": "already taken" }, { "code": "length" }],
        });
        let problem = Problem::new(400, code::INVALID_ARGUMENT).with_errors(errors.clone());
        assert_eq!(
            problem.errors(),
            Some(serde_json::json!({
                "message": [{ "code": "length", "message": "01 TSOM TA" }],
                "items": { "1": { "name": [{ "code": "forbidden", "message": "NEDDIBROF" }] } },
                "slug": [{ "code": "taken", "message": "already taken" }, { "code": "length" }],
            }))
        );
    }

    #[test]
    fn every_class_the_framework_answers_with_is_in_the_list() {
        for class in [
            code::UNAUTHENTICATED,
            code::FORBIDDEN,
            code::INSUFFICIENT_SCOPE,
            code::RATE_LIMITED,
            code::INVALID_ARGUMENT,
            code::NOT_FOUND,
            code::CONFLICT,
            code::METHOD_NOT_ALLOWED,
            code::NOT_ACCEPTABLE,
            code::REQUEST_TIMEOUT,
            code::GONE,
            code::PRECONDITION_FAILED,
            code::CONTENT_TOO_LARGE,
            code::UNSUPPORTED_MEDIA_TYPE,
            code::RANGE_NOT_SATISFIABLE,
            code::UPGRADE_REQUIRED,
        ] {
            let words = Problem::new(400, class).client_message();
            assert!(sentences().any(|said| said == words), "{words}");
        }
    }
}
