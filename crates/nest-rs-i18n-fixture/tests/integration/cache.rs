//! What a cache standing before the app serves again is what each reader would have been
//! answered.

use nest_rs::authn::AuthnGuard;
use nest_rs::http::HeaderValue;
use nest_rs::http::header::{CONTENT_LANGUAGE, VARY};
use nest_rs::prelude::*;
use nest_rs::testing::TestApp;

use super::http::{AddressInterceptor, SavedInterceptor};
use super::principal::AccountStrategy;

#[controller(path = "/{language}/open")]
struct OpenController;

#[routes]
impl OpenController {
    #[get("/")]
    #[public]
    async fn open(&self) -> &'static str {
        t!("orders.greeting")
    }
}

#[controller(path = "/{language}")]
#[use_guards(AuthnGuard<AccountStrategy>)]
struct KnownController;

#[routes]
impl KnownController {
    #[get("/known")]
    #[public]
    async fn known(&self) -> &'static str {
        t!("orders.greeting")
    }

    #[get("/held")]
    async fn held(&self) -> &'static str {
        t!("orders.greeting")
    }
}

#[module(providers = [
    AccountStrategy, AuthnGuard<AccountStrategy>, OpenController, KnownController, AddressInterceptor,
])]
struct AddressedModule;

#[module(imports = [AddressedModule], providers = [SavedInterceptor])]
struct SavedModule;

/// The headers of a request, and what its answer says of itself.
struct Answered {
    sent: Vec<(&'static str, &'static str)>,
    status: u16,
    varies: Vec<String>,
    language: String,
}

impl Answered {
    /// RFC 9111 §4.1: whether a cache keeping this answer serves it to a request for the same
    /// address sending `other`.
    fn is_served_to(&self, other: &[(&str, &str)]) -> bool {
        let sent = |headers: &[(&str, &str)], name: &str| {
            let found = headers.iter().find(|(held, _)| *held == name);
            found.map(|(_, value)| value.to_string())
        };
        let same = |name: &String| name != "*" && sent(&self.sent, name) == sent(other, name);
        self.varies.iter().all(same)
    }
}

/// Every reader the app tells apart: who they are, what they saved, what their client asks.
fn readers() -> Vec<Vec<(&'static str, &'static str)>> {
    let mut readers = Vec::new();
    for account in [
        None,
        Some(("x-account-language", "fr")),
        Some(("x-account-language", "de")),
        Some(("x-anonymous", "1")),
        Some(("x-forged", "1")),
    ] {
        for saved in [None, Some(("x-language", "pl"))] {
            for asked in [
                None,
                Some(("accept-language", "fr")),
                Some(("accept-language", "pl")),
            ] {
                readers.push([account, saved, asked].into_iter().flatten().collect());
            }
        }
    }
    readers
}

async fn answered(app: &TestApp, path: &str) -> Vec<Answered> {
    let mut answers = Vec::new();
    for sent in readers() {
        let request = sent
            .iter()
            .fold(app.http().get(path), |request, (name, value)| {
                request.header(name, value)
            });
        let resp = request.send().await.0;
        let headers = resp.headers();
        let text = |value: &HeaderValue| value.to_str().unwrap().to_owned();
        answers.push(Answered {
            status: resp.status().as_u16(),
            varies: headers.get_all(VARY).iter().map(text).collect(),
            language: headers.get(CONTENT_LANGUAGE).map(text).unwrap(),
            sent,
        });
    }
    answers
}

/// How many times a cache serves an answer of `path` again, each in the language its reader
/// would have been answered in. Another status is a credential's business, no language's.
async fn served_again(app: &TestApp, path: &str) -> usize {
    let answers = answered(app, path).await;
    let mut served = 0;
    for (at, kept) in answers.iter().enumerate() {
        for (_, asked) in answers.iter().enumerate().filter(|(other, _)| *other != at) {
            if kept.status == asked.status && kept.is_served_to(&asked.sent) {
                served += 1;
                let (wanted, got) = (&asked.language, &kept.language);
                assert_eq!(got, wanted, "{path}: {:?} as {:?}", asked.sent, kept.sent);
            }
        }
    }
    served
}

#[tokio::test]
async fn a_cache_serves_no_reader_an_answer_in_a_language_of_anothers() {
    let addressed = TestApp::for_module::<AddressedModule>()
        .await
        .expect("boots");
    let saved = TestApp::for_module::<SavedModule>().await.expect("boots");
    for app in [&addressed, &saved] {
        // Its address decides, whoever reads: one answer for all.
        for path in ["/fr/open", "/fr/known"] {
            assert_eq!(served_again(app, path).await, 30 * 29, "{path}");
        }
        assert!(served_again(app, "/fr/held").await > 0);
        for path in ["/any/known", "/any/held"] {
            assert_eq!(served_again(app, path).await, 0, "{path}");
        }
    }
    // Ten readers for each language asked for.
    assert_eq!(served_again(&addressed, "/any/open").await, 30 * 9);
    assert_eq!(served_again(&saved, "/any/open").await, 0);
}
