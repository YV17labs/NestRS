//! Test doubles shared by the crate's unit tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use object_store::ClientOptions;
use object_store::client::{
    HttpClient, HttpConnector, HttpError, HttpRequest, HttpResponse, HttpService,
};

/// A reader answering `set`'s values by name, and nothing else: the
/// deployment's variables, as a test names them.
pub(crate) fn vars(set: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let set: Vec<(String, String)> = set
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    move |name| {
        set.iter()
            .find(|(set, _)| set == name)
            .map(|(_, value)| value.clone())
    }
}

/// A file holding `contents`, removed on drop — the value a `_FILE`
/// variable names.
pub(crate) struct SecretFile(std::path::PathBuf);

impl SecretFile {
    pub(crate) fn new(name: &str, contents: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("nest-rs-storage-{name}-{}", std::process::id()));
        std::fs::write(&path, contents).expect("write the fixture");
        Self(path)
    }

    pub(crate) fn path(&self) -> &str {
        self.0.to_str().expect("a UTF-8 path")
    }
}

impl Drop for SecretFile {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "the test tears down its temp file best-effort"
    )]
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A credential endpoint answering every request `status`, and keeping
/// each request's method and URI.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub(crate) status: http::StatusCode,
    pub(crate) heard: Arc<Mutex<Vec<(http::Method, http::Uri)>>>,
    /// The `traceparent` each request carried.
    pub(crate) traced: Arc<Mutex<Vec<Option<String>>>>,
    /// How long each answer takes once its request is heard.
    pub(crate) after: Duration,
}

impl Endpoint {
    pub(crate) fn answering(status: u16) -> Self {
        Self {
            status: http::StatusCode::from_u16(status).expect("a status"),
            heard: Arc::default(),
            traced: Arc::default(),
            after: Duration::ZERO,
        }
    }

    pub(crate) fn after(mut self, after: Duration) -> Self {
        self.after = after;
        self
    }

    pub(crate) fn heard(&self) -> Vec<(http::Method, http::Uri)> {
        self.heard.lock().expect("heard").clone()
    }
}

impl HttpConnector for Endpoint {
    fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
        Ok(HttpClient::new(self.clone()))
    }
}

#[async_trait::async_trait]
impl HttpService for Endpoint {
    async fn call(&self, request: HttpRequest) -> std::result::Result<HttpResponse, HttpError> {
        self.heard
            .lock()
            .expect("heard")
            .push((request.method().clone(), request.uri().clone()));
        self.traced.lock().expect("traced").push(
            request
                .headers()
                .get("traceparent")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        );
        tokio::time::sleep(self.after).await;
        let mut answer = HttpResponse::new(String::new().into());
        *answer.status_mut() = self.status;
        Ok(answer)
    }
}
