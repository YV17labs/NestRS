//! Covers `src/token_endpoint.rs`, against an endpoint served over TLS by an
//! in-process double that keeps what it was asked.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nest_rs_core::error_message;
use nest_rs_oauth_client::__private::{TokenEndpoint, TokenRequest};
use nest_rs_oauth_client::OAuthClient;
use nest_rs_testing::{TestAuthority, printed};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

const CLIENT_SECRET: &str = "Client-secret-marked";
const REFRESH_TOKEN: &str = "Refresh-token-marked";

/// What the endpoint was asked: the `Authorization` header and the form.
#[derive(Clone, Debug)]
struct Asked {
    authorization: String,
    form: Vec<(String, String)>,
}

impl Asked {
    fn field(&self, name: &str) -> Option<&str> {
        let field = self.form.iter().find(|(key, _)| key == name);
        field.map(|(_, value)| value.as_str())
    }
}

/// A token endpoint answering what it is scripted, one answer a connection.
struct Served {
    port: u16,
    authority: TestAuthority,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Served {
    async fn answering(answers: impl IntoIterator<Item = String>) -> Self {
        let authority = TestAuthority::new();
        let acceptor = authority.server(&["localhost"]).acceptor(None);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&asked);
        let mut answers: VecDeque<String> = answers.into_iter().collect();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Ok(mut tls) = acceptor.accept(stream).await else {
                    continue;
                };
                let mut request = Vec::new();
                let mut chunk = [0; 4096];
                while !is_whole(&request) {
                    match tls.read(&mut chunk).await {
                        Ok(read) if read > 0 => request.extend_from_slice(&chunk[..read]),
                        _ => break,
                    }
                }
                kept.lock().expect("lock").push(read(&request));
                let answer = answers.pop_front().expect("an answer is scripted");
                let _ = tls.write_all(answer.as_bytes()).await;
                let _ = tls.shutdown().await;
            }
        });
        Self {
            port,
            authority,
            asked,
        }
    }

    fn request(&self, refresh_token: Option<&str>) -> TokenRequest {
        TokenRequest {
            token_url: format!("https://localhost:{}/token", self.port),
            client_id: "mailer".to_owned(),
            client_secret: CLIENT_SECRET.into(),
            scopes: vec!["mail.send".to_owned(), "offline_access".to_owned()],
            refresh_token: refresh_token.map(Into::into),
            tls: self.authority.client_tls(),
        }
    }

    fn endpoint(&self, refresh_token: Option<&str>) -> TokenEndpoint {
        TokenEndpoint::new(self.request(refresh_token)).expect("a client")
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().expect("lock").clone()
    }
}

/// Whether `request` holds its head and its body to its `content-length`.
fn is_whole(request: &[u8]) -> bool {
    let request = String::from_utf8_lossy(request);
    let Some((head, body)) = request.split_once("\r\n\r\n") else {
        return false;
    };
    let length = header(head, "content-length").and_then(|length| length.parse().ok());
    body.len() >= length.unwrap_or(0)
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().to_owned())
}

fn read(request: &[u8]) -> Asked {
    let request = String::from_utf8_lossy(request);
    let (head, body) = request.split_once("\r\n\r\n").expect("a whole request");
    Asked {
        authorization: header(head, "authorization").unwrap_or_default(),
        form: body
            .split('&')
            .filter_map(|field| field.split_once('='))
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect(),
    }
}

fn answer(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

fn issued(rest: &str) -> String {
    let body = format!(r#"{{"access_token":"Token-marked","token_type":"Bearer"{rest}}}"#);
    answer("200 OK", "", &body)
}

#[tokio::test]
async fn a_client_asks_for_itself_by_its_credentials() {
    // A refresh token it is sent unasked never has it refresh.
    let first = r#","expires_in":3600,"refresh_token":"second""#;
    let served = Served::answering([issued(first), issued("")]).await;
    let endpoint = served.endpoint(None);
    for expires_in in [Some(Duration::from_hours(1)), None] {
        let token = endpoint.token().await.expect("issued");
        assert_eq!(token.access_token.expose_secret(), "Token-marked");
        assert_eq!(token.expires_in, expires_in);
    }
    for asked in served.asked() {
        assert_eq!(asked.field("grant_type"), Some("client_credentials"));
        assert_eq!(asked.field("scope"), Some("mail.send+offline_access"));
        // `mailer:Client-secret-marked`, form-encoded first (RFC 6749 §2.3.1).
        assert_eq!(
            asked.authorization,
            "Basic bWFpbGVyOkNsaWVudC1zZWNyZXQtbWFya2Vk"
        );
        for elsewhere in ["client_id", "client_secret", "refresh_token"] {
            assert_eq!(asked.field(elsewhere), None);
        }
    }
}

#[tokio::test]
async fn a_refresh_token_issued_beside_a_token_replaces_the_one_held() {
    let served = Served::answering([
        issued(r#","refresh_token":"second""#),
        issued(""),
        issued(r#","refresh_token":"third""#),
        issued(""),
    ])
    .await;
    let endpoint = served.endpoint(Some(REFRESH_TOKEN));
    for _ in 0..4 {
        endpoint.token().await.expect("issued");
    }
    let asked = served.asked();
    let sent: Vec<_> = asked
        .iter()
        .map(|asked| {
            assert_eq!(asked.field("grant_type"), Some("refresh_token"));
            asked.field("refresh_token").expect("sent")
        })
        .collect();
    assert_eq!(sent, [REFRESH_TOKEN, "second", "second", "third"]);
}

#[tokio::test]
async fn an_answer_that_is_no_token_is_said_without_a_word_of_it() {
    let words = format!("{CLIENT_SECRET} {REFRESH_TOKEN} Token-marked");
    let refused = |code: &str| format!(r#"{{"error":"{code}","error_description":"{words}"}}"#);
    let long = "Token-marked".repeat(OAuthClient::ANSWER_MAX_BYTES / 12 + 1);
    for (answered, said, retry_after) in [
        (
            answer("400 Bad Request", "", &refused("invalid_client")),
            "refused the request: invalid_client",
            None,
        ),
        (
            answer("400 Bad Request", "", &refused("Token-marked")),
            "an unregistered error code",
            None,
        ),
        (
            answer("503 Service Unavailable", "retry-after: 7\r\n", &words),
            "answered 503",
            Some(7),
        ),
        (
            answer("200 OK", "", &long),
            "answered more than 65536 bytes",
            None,
        ),
        (
            answer("200 OK", "", r#"{"access_token":["Token-marked"]}"#),
            "a body that does not parse",
            None,
        ),
    ] {
        let served = Served::answering([answered]).await;
        let endpoint = served.endpoint(Some(REFRESH_TOKEN));
        let refused = endpoint.token().await.expect_err(said);
        let line = error_message(&refused);
        assert!(line.contains(said), "{line}");
        assert!(line.contains("token endpoint"), "{line}");
        assert_eq!(refused.retry_after_secs(), retry_after, "{line}");
        let printed = format!("{} {endpoint:?}", printed(&refused));
        assert!(!printed.contains("marked"), "{printed}");
    }
}
