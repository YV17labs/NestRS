//! Typed errors for the [`Storage`](crate::Storage) client, and how
//! object_store's own are said without the key or the URL their sentences quote:
//! a call's error holds that sentence, never the library's.

use std::error::Error;
use std::time::Duration;

use http::{Method, StatusCode};
use nest_rs_config::__private::DialedBy;
use nest_rs_config::{ClientTls, ConfigService, Namespaced as _};
use nest_rs_core::{Problem, ToProblem};
use object_store::client::{HttpError, HttpErrorKind};
use thiserror::Error;

use crate::config::StorageConfig;
use crate::signing::Signing;

/// What lies beneath a failure, boxed so no library's release is this crate's
/// API: what the store answered, as a [`SaidFailure`], or what refused the
/// configuration.
type Source = Box<dyn Error + Send + Sync>;

/// A storage failure, tagged by what produced it. Each sentence names the
/// store — its URL's scheme, bucket and prefix, and an S3 endpoint, shown
/// without credentials — and never a key; `Display`, `Debug` and every link of
/// the chain hold neither a key nor a request's URI, so printing one quotes
/// nothing, whoever prints it. [`PutSource`](Self::PutSource) alone hands back an
/// error that is not the store's: the caller's own stream's.
///
/// Answered by an edge, it is opaque, but for a [`Confirm`](Self::Confirm).
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StorageError {
    /// The configuration names no store this client can open: refused before
    /// anything is sent, naming the variables to change.
    #[error("the object store cannot be opened as configured")]
    Init(#[source] Source),
    /// A plaintext endpoint was reached with plain HTTP disallowed — only
    /// through a config built in code, since `StorageConfig` refuses the
    /// pairing at boot.
    #[error(
        "refusing to address {endpoint} over plain HTTP: {allow_http_var} is false, or unset \
         outside a declared development or test profile, so credentials must not travel \
         unencrypted",
        allow_http_var = StorageConfig::ALLOW_HTTP.var(StorageConfig::NAMESPACE),
    )]
    PlaintextEndpoint {
        /// The offending endpoint, as
        /// [`endpoint_shown`](nest_rs_config::endpoint_shown) shows it: no
        /// userinfo, query or fragment.
        endpoint: String,
    },
    /// Opening the store met what every attempt would: a bucket that does not
    /// exist, a certificate the client does not accept, a key the store rejects.
    #[error("the object store {store} cannot be opened: {reason}")]
    Refused {
        /// The store, as its sentences show it.
        store: String,
        /// What to change, naming the variables.
        reason: String,
        /// What the store answered, said by its kind.
        #[source]
        source: Source,
    },
    /// The store did not answer the boot's proof within the operation budget.
    #[error("the object store {store} was not reached within {budget:?}")]
    Unreachable {
        /// The store, as its sentences show it.
        store: String,
        /// The budget the proof was held to.
        budget: Duration,
        /// The last attempt's failure, if one ended before the budget did, said
        /// by its kind.
        #[source]
        source: Option<Source>,
    },
    /// The credentials the store's requests are signed with could not be
    /// obtained from the source the AWS default chain resolved.
    #[error("the credentials the object store {store} signs with were not obtained")]
    Credentials {
        /// The store, as its sentences show it.
        store: String,
        /// What the credential endpoint did, said with the source asked.
        #[source]
        source: Source,
    },
    /// The backend cannot do what was asked: presigning on `memory`.
    #[error("the object store's {backend} backend cannot {operation}")]
    Unsupported {
        /// What was asked (`"presign"`).
        operation: &'static str,
        /// The backend that cannot (`"memory"`).
        backend: &'static str,
    },
    /// A call's argument holds what the store would not hold as written:
    /// refused before anything is sent, naming the argument and never its value.
    #[error("refusing the call: `{argument}` {reason}")]
    InvalidArgument {
        /// The argument refused (`"key"`, `"Put::content_type"`,
        /// `"Put::user_metadata"`, `"expires"`).
        argument: &'static str,
        /// Why it is refused, and what the call takes instead.
        reason: &'static str,
    },
    /// Signing a presigned URL failed.
    #[error("failed to presign a {method} URL for the object store {store}")]
    Presign {
        /// The method the URL was being signed for.
        method: Method,
        /// The store, as its sentences show it.
        store: String,
        /// The signing failure, said by its kind.
        #[source]
        source: Source,
    },
    /// Reading an object's metadata (`head`) failed.
    #[error("failed to read an object's metadata from the object store {store}")]
    Head {
        /// The store, as its sentences show it.
        store: String,
        /// What the store answered, said by its kind.
        #[source]
        source: Source,
    },
    /// A download named a key holding no object, the failure a caller decides
    /// on: [`head`](crate::Storage::head) answers it as `None`, and
    /// [`delete`](crate::Storage::delete) as a success.
    #[error("no object at that key in the object store {store}")]
    NotFound {
        /// The store, as its sentences show it.
        store: String,
    },
    /// Downloading an object's bytes failed.
    #[error("failed to download an object from the object store {store}")]
    Get {
        /// The store, as its sentences show it.
        store: String,
        /// What the store answered, said by its kind.
        #[source]
        source: Source,
    },
    /// Listing the objects under a prefix failed.
    #[error("failed to list the objects of the object store {store}")]
    List {
        /// The store, as its sentences show it.
        store: String,
        /// What the store answered, said by its kind.
        #[source]
        source: Source,
    },
    /// Uploading an object's bytes failed.
    #[error("failed to upload an object to the object store {store}")]
    Put {
        /// The store, as its sentences show it.
        store: String,
        /// What the store answered, said by its kind.
        #[source]
        source: Source,
    },
    /// The stream feeding [`put_stream`](crate::Storage::put_stream) yielded an
    /// error, so the upload was aborted with nothing written.
    #[error("the upload source stream failed")]
    PutSource(#[source] std::io::Error),
    /// The object [`confirm`](crate::Storage::confirm) read is not what its
    /// declaration takes: the `413` or the `415` its client is owed, which
    /// [`ToProblem`] answers.
    #[error("the object is not the file its declaration takes")]
    Confirm(#[source] Problem),
    /// Deleting an object failed.
    #[error("failed to delete an object from the object store {store}")]
    Delete {
        /// The store, as its sentences show it.
        store: String,
        /// What the store answered, said by its kind.
        #[source]
        source: Source,
    },
}

/// Lets a `get_stream` chunk feed what reads a stream of `io::Result`s, such
/// as `tokio_util::io::StreamReader`, which requires `E: Into<std::io::Error>`.
impl From<StorageError> for std::io::Error {
    fn from(error: StorageError) -> Self {
        std::io::Error::other(error)
    }
}

impl ToProblem for StorageError {
    fn to_problem(&self) -> Option<Problem> {
        match self {
            Self::Confirm(problem) => Some(problem.clone()),
            _ => None,
        }
    }
}

/// Result alias for storage operations.
pub type Result<T> = std::result::Result<T, StorageError>;

impl StorageError {
    /// What a download of `store` met: no object at the key, or what `error` says.
    pub(crate) fn download(store: &str, error: &object_store::Error) -> Self {
        match error {
            object_store::Error::NotFound { .. } => Self::NotFound {
                store: store.to_owned(),
            },
            _ => Self::Get {
                store: store.to_owned(),
                source: SaidFailure::of(error),
            },
        }
    }
}

/// What every error keeps of object_store's: the sentence
/// [`error_message`](fn@nest_rs_core::error_message) says it in, and nothing
/// below it. Every reader of a chain but that one prints each link's own
/// `Display` or `Debug` — a `main` returning it, an `anyhow` report, a `{:?}` —
/// and object_store's quote the object's path, the request's URI and whatever
/// document the store answered.
#[derive(Debug, Error)]
#[error("{0}")]
pub(crate) struct SaidFailure(String);

impl SaidFailure {
    /// `error`, as its chain says it, ready to be a [`StorageError`]'s source.
    pub(crate) fn of(error: &object_store::Error) -> Source {
        Box::new(Self(nest_rs_core::error_message(error)))
    }
}

/// A call the operation budget cut, every retry included, keeping what its
/// last attempt met when that attempt failed before the cut.
#[derive(Debug, Error)]
#[error(
    "the call did not end within {budget:?}, every retry included — the budget {} sets",
    StorageConfig::OPERATION_TIMEOUT.var("storage"),
)]
pub(crate) struct CallTimedOut {
    /// The budget that cut the call.
    pub(crate) budget: Duration,
    /// How the call's last attempt failed, if one failed before the cut.
    #[source]
    pub(crate) last: Option<Exchange>,
}

/// How one exchange with the store ended: the status a listing of the boot's
/// proof is read by, and what a call the budget cut names of its last attempt.
#[derive(Debug, Error)]
pub(crate) enum Exchange {
    /// The store answered.
    #[error("the store answered {0}")]
    Answered(StatusCode),
    /// The store answered a `403` naming no rejected key: most often a policy,
    /// and what else S3 says by its code. Its document is never quoted past that
    /// code, as [`KeyRejected`](Self::KeyRejected)'s.
    #[error("the store answered {}{}", StatusCode::FORBIDDEN, said_code(*.code))]
    Forbidden {
        /// S3's code for the refusal, when its document names a known one.
        code: Option<&'static str>,
    },
    /// The store answered that it rejects the credentials the request was signed
    /// with: a `401`, or S3's own code for it — a key it does not know, a
    /// signature, or a session token that lapsed (`ExpiredToken`), that it does
    /// not know (`InvalidToken`) or that must be refreshed
    /// (`TokenRefreshRequired`). Its document is never quoted past that code, for
    /// it echoes the key and the request signed.
    #[error("the store rejected the credentials: {status}{}", said_code(*.code))]
    KeyRejected {
        /// The status it answered.
        status: StatusCode,
        /// S3's code for the rejection, when its document names one.
        code: Option<&'static str>,
    },
    /// No whole answer came: no status, or a refusal cut before its document
    /// ended.
    #[error("{}", http_kind(*.kind))]
    Unanswered {
        /// The HTTP client's kind of failure.
        kind: HttpErrorKind,
        /// The I/O error under it — a refused connection, a TLS certificate.
        #[source]
        cause: Option<std::io::Error>,
    },
}

impl Exchange {
    /// The exchange `failed` ended with no whole answer, said as [`below`] says
    /// it: its kind, and the I/O error under it.
    pub(crate) fn unanswered(failed: &HttpError) -> Self {
        let cause = nest_rs_core::__private::find_in_chain::<std::io::Error>(failed)
            .map(|io| std::io::Error::new(io.kind(), io.to_string()));
        Self::Unanswered {
            kind: failed.kind(),
            cause,
        }
    }

    /// Whether the exchange failed: no answer, or one whose status is not a
    /// success.
    pub(crate) fn failed(&self) -> bool {
        !matches!(self, Self::Answered(status) if status.is_success())
    }
}

/// S3's code for a refusal, said after the status it came with.
fn said_code(code: Option<&str>) -> String {
    code.map_or_else(String::new, |code| format!(", {code}"))
}

/// How object_store's errors are said: its sentences quote the object's path,
/// its retry error the request's URI — the key, a value when keys carry user
/// input — and its HTTP client's the URL. Each link is said by its kind, and
/// what lies below by the links that quote neither.
fn say(error: &object_store::Error) -> Option<String> {
    let kind = match error {
        object_store::Error::Generic { store, .. } => {
            return Some(below(error.source(), (*store).to_owned()));
        }
        object_store::Error::NotFound { .. } => "no object at that key",
        object_store::Error::InvalidPath { .. } => "the key is not a valid path",
        object_store::Error::JoinError { .. } => "the store's task did not finish",
        object_store::Error::NotSupported { .. } => "the store does not support the operation",
        object_store::Error::AlreadyExists { .. } => "an object already exists at that key",
        object_store::Error::Precondition { .. } => "the object's version is not the one asked for",
        object_store::Error::NotModified { .. } => "the object was not modified",
        object_store::Error::NotImplemented { .. } => "the store does not implement the operation",
        object_store::Error::PermissionDenied { .. } => {
            "the store refused the credentials permission"
        }
        object_store::Error::Unauthenticated { .. } => "the store did not accept the credentials",
        object_store::Error::UnknownConfigurationKey { .. } => "an unknown configuration key",
        _ => "the store failed",
    };
    Some(below(error.source(), kind.to_owned()))
}

nest_rs_core::inventory::submit! { nest_rs_core::SafeLink::of(&say) }

/// `said`, followed by what the links from `link` down say without quoting a
/// URL: an I/O error (a refused connection, a TLS certificate, a bound the
/// client holds, and below the budget's cut how the last attempt failed), the
/// HTTP client's kind of failure, and what the store answered — never its
/// body, which may name the key.
fn below(mut link: Option<&(dyn Error + 'static)>, said: String) -> String {
    let mut sentence = said;
    while let Some(current) = link {
        let part = if let Some(io) = current.downcast_ref::<std::io::Error>() {
            sentence.push_str(": ");
            sentence.push_str(&io.to_string());
            if !io.get_ref().is_some_and(|cut| cut.is::<CallTimedOut>()) {
                return sentence;
            }
            None
        } else if let Some(http) = current.downcast_ref::<HttpError>() {
            Some(http_kind(http.kind()).to_owned())
        } else if current.is::<Exchange>() || current.is::<FetchFailed>() {
            Some(current.to_string())
        } else {
            answered(&current.to_string())
        };
        if let Some(part) = part {
            sentence.push_str(": ");
            sentence.push_str(&part);
        }
        link = current.source();
    }
    sentence
}

/// What a credential endpoint did with the last request of a fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fetched {
    /// It answered this status.
    Answered(StatusCode),
    /// It answered a refusal whose document names a failure its service says
    /// may clear: STS's throttling, or the identity provider it could not reach.
    Transient {
        /// The status it answered.
        status: StatusCode,
        /// The code its document names.
        code: &'static str,
    },
    /// It gave no whole answer: the HTTP client's kind of failure, and the I/O
    /// error under it.
    Unanswered {
        kind: HttpErrorKind,
        cause: Option<String>,
    },
    /// Its TLS handshake failed as every attempt would: what to change, and
    /// rustls's reason.
    HandshakeRefused {
        remedy: String,
        cause: Option<String>,
    },
}

impl Fetched {
    /// The request of a fetch that `failed` with no whole answer: a handshake
    /// every attempt would fail, where the source dials over TLS at the address
    /// `dialed_by` names, or the HTTP client's kind of failure.
    pub(crate) fn unanswered(failed: &HttpError, dialed_by: Option<DialedBy<'static>>) -> Self {
        let cause = nest_rs_core::__private::find_in_chain::<std::io::Error>(failed)
            .map(ToString::to_string);
        match dialed_by.filter(|_| ClientTls::negotiation_failed(failed)) {
            Some(dialed_by) => Self::HandshakeRefused {
                remedy: nest_rs_config::__private::handshake_remedy(
                    &ConfigService::for_namespace(StorageConfig::NAMESPACE),
                    "the credential endpoint",
                    dialed_by,
                    crate::config::OBJECT_STORE,
                    failed,
                ),
                cause,
            },
            None => Self::Unanswered {
                kind: failed.kind(),
                cause,
            },
        }
    }
}

/// A credential fetch that failed: the source asked and what its endpoint did,
/// in place of the library's error, which quotes the endpoint's URL and its
/// document.
#[derive(Clone, Debug)]
pub(crate) struct FetchFailed {
    /// The source of the chain that was asked.
    pub(crate) signing: Signing,
    /// What its endpoint did with the fetch's last request, if one was sent.
    pub(crate) met: Option<Fetched>,
    /// The bound the call's wait for its credentials was cut at, when it was.
    pub(crate) cut: Option<Duration>,
}

impl FetchFailed {
    /// Whether every attempt would meet it: an answer that is no failure
    /// clearing, or nothing asked.
    pub(crate) fn permanent(&self) -> bool {
        if self.cut.is_some() {
            return false;
        }
        match &self.met {
            Some(Fetched::Unanswered { .. } | Fetched::Transient { .. }) => false,
            Some(Fetched::HandshakeRefused { .. }) | None => true,
            Some(Fetched::Answered(status)) => !crate::store::may_clear(*status),
        }
    }
}

impl std::fmt::Display for FetchFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let env = ConfigService::for_namespace(StorageConfig::NAMESPACE);
        write!(
            f,
            "signing as {} ({}): ",
            self.signing.as_str(),
            self.signing.shown(&env)
        )?;
        if let Some(bound) = self.cut {
            write!(
                f,
                "the fetch did not end within {bound:?}, every request and retry included"
            )?;
            return match &self.met {
                Some(Fetched::Answered(status)) if !status.is_success() => {
                    write!(f, " — the credential endpoint last answered {status}")
                }
                Some(Fetched::Transient { status, code }) => write!(
                    f,
                    " — the credential endpoint last answered {status}{}",
                    said_code(Some(code))
                ),
                Some(Fetched::Unanswered { kind, cause }) => {
                    write!(
                        f,
                        " — the credential endpoint last did not answer: {}",
                        http_kind(*kind)
                    )?;
                    caused(f, cause.as_deref())
                }
                Some(Fetched::Answered(_) | Fetched::HandshakeRefused { .. }) | None => Ok(()),
            };
        }
        match &self.met {
            Some(Fetched::Answered(status)) if status.is_success() => write!(
                f,
                "the credential endpoint's answer ({status}) did not read as credentials"
            ),
            Some(Fetched::Answered(status)) => {
                write!(f, "the credential endpoint answered {status}")
            }
            Some(Fetched::Transient { status, code }) => write!(
                f,
                "the credential endpoint answered {status}{}, a refusal that may clear",
                said_code(Some(code))
            ),
            Some(Fetched::Unanswered { kind, cause }) => {
                write!(
                    f,
                    "the credential endpoint did not answer: {}",
                    http_kind(*kind)
                )?;
                caused(f, cause.as_deref())
            }
            Some(Fetched::HandshakeRefused { remedy, cause }) => {
                write!(
                    f,
                    "the TLS handshake with the credential endpoint failed, as it would every \
                     attempt: {remedy} — the credential endpoint is verified against the \
                     authorities the store is, so a bundle {} names holds the authority of each",
                    env.spellings("TLS_CA_CERT")
                )?;
                caused(f, cause.as_deref())
            }
            None if matches!(self.signing, Signing::WebIdentity | Signing::ContainerFull) => f
                .write_str(
                    "nothing was asked of the credential endpoint — the token file could not be \
                     read",
                ),
            None => f.write_str("nothing was asked of the credential endpoint"),
        }
    }
}

impl Error for FetchFailed {}

/// `cause`, after the sentence it explains, when there is one.
fn caused(f: &mut std::fmt::Formatter<'_>, cause: Option<&str>) -> std::fmt::Result {
    cause.map_or(Ok(()), |cause| write!(f, ": {cause}"))
}

/// What an HTTP failure of `kind` was, as a link says it.
fn http_kind(kind: HttpErrorKind) -> &'static str {
    match kind {
        HttpErrorKind::Connect => "could not connect",
        HttpErrorKind::Request => "the request failed",
        HttpErrorKind::Timeout => "the request timed out",
        HttpErrorKind::Interrupted => "the answer was interrupted",
        HttpErrorKind::Decode => "the answer could not be decoded",
        _ => "the HTTP exchange failed",
    }
}

/// What a chain says an object's header holds when object_store could not
/// read it.
pub(crate) const UNREAD: &str =
    "holds a value outside visible ASCII, which this client cannot read";

/// The start of object_store's sentence for each header of an object's it
/// still meets and reads as visible ASCII or fails the call on
/// (`client::get::GetResultError`, not reachable;
/// `.claude/upstream/object_store.md`), and what that header holds. The first
/// quotes the entry's name: only its start is read.
const UNREAD_HEADERS: [(&str, &str); 3] = [
    ("Metadata value for ", "user metadata"),
    ("Content-Type header contained ", "Content-Type"),
    ("Cache-Control header contained ", "Cache-Control"),
];

/// What the store answered, read off object_store's sentence for a failed
/// request, whose type (`client::retry::RequestError`) is not reachable: its
/// constant part, a status without the body that follows it, and which of an
/// object's headers it could not read, never that header's name or value.
fn answered(sentence: &str) -> Option<String> {
    if let Some(rest) = sentence.strip_prefix("Server returned non-2xx status code: ") {
        let code = rest.split(':').next().unwrap_or_default().trim();
        return Some(format!("the store answered {code}"));
    }
    if sentence.starts_with("Server returned error response: ") {
        return Some("the store answered an error inside a successful answer".to_owned());
    }
    if let Some((_, what)) = UNREAD_HEADERS
        .iter()
        .find(|(start, _)| sentence.starts_with(start))
    {
        return Some(format!("the object's {what} {UNREAD}"));
    }
    sentence
        .starts_with("Received redirect without LOCATION")
        .then(|| "the store redirected without a location, the sign of a wrong region".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_object_is_the_failure_a_caller_decides_on_and_it_holds_no_key() {
        let missing = StorageError::download(
            "s3://media",
            &object_store::Error::NotFound {
                path: "users/ada@example.com/avatar.png".into(),
                source: "absent".into(),
            },
        );
        assert!(
            matches!(missing, StorageError::NotFound { .. }),
            "{missing}"
        );
        assert_eq!(
            nest_rs_core::error_message(&missing),
            "no object at that key in the object store s3://media"
        );
        let printed = nest_rs_testing::printed(&missing);
        assert!(!printed.contains("ada@example.com"), "{printed}");
    }

    /// `std` makes a pointer to an error an error displaying the one it
    /// holds: an error naming object_store's as its source behind one hands
    /// out the pointer, said as the error it holds.
    #[test]
    fn an_object_store_error_named_as_a_source_behind_a_pointer_is_said_without_the_key() {
        #[derive(Debug, thiserror::Error)]
        #[error("the export failed")]
        struct Naming<S: Error + 'static>(#[source] S);

        let missing = || object_store::Error::NotFound {
            path: "users/ada@example.com/avatar.png".into(),
            source: "absent".into(),
        };
        assert!(missing().to_string().contains("ada@example.com"));
        let said = nest_rs_core::error_message(&Naming(missing()));
        assert!(
            said.starts_with("the export failed: no object at that key"),
            "{said}"
        );
        assert!(!said.contains("ada@example.com"), "{said}");

        assert_eq!(
            nest_rs_core::error_message(&Naming(std::sync::Arc::new(missing()))),
            said
        );
        assert_eq!(
            nest_rs_core::error_message(&Naming(Box::new(missing()))),
            said
        );
    }

    #[test]
    fn a_chain_says_the_store_and_what_it_answered_never_the_key() {
        let key = "users/ada@example.com/avatar.png";
        let refused = StorageError::download(
            "s3://media",
            &object_store::Error::PermissionDenied {
                path: key.into(),
                source: "denied".into(),
            },
        );
        assert_eq!(
            nest_rs_core::error_message(&refused),
            "failed to download an object from the object store s3://media: the store refused \
             the credentials permission"
        );
        let printed = nest_rs_testing::printed(&refused);
        assert!(!printed.contains("ada@example.com"), "{printed}");
    }

    #[test]
    fn an_exchange_failed_unless_the_store_answered_a_success() {
        assert!(!Exchange::Answered(StatusCode::OK).failed());
        assert!(Exchange::Answered(StatusCode::SERVICE_UNAVAILABLE).failed());
        assert!(Exchange::Forbidden { code: None }.failed());
        assert!(
            Exchange::KeyRejected {
                status: StatusCode::UNAUTHORIZED,
                code: None
            }
            .failed()
        );
        assert!(
            Exchange::Unanswered {
                kind: HttpErrorKind::Connect,
                cause: None,
            }
            .failed()
        );
    }

    #[test]
    fn a_generic_failure_says_its_store_and_the_io_error_below() {
        let refused = StorageError::Put {
            store: "s3://media".into(),
            source: SaidFailure::of(&object_store::Error::Generic {
                store: "S3",
                source: Box::new(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the call did not end within 15s",
                )),
            }),
        };
        assert_eq!(
            nest_rs_core::error_message(&refused),
            "failed to upload an object to the object store s3://media: S3: the call did not end \
             within 15s"
        );
    }

    #[test]
    fn a_status_is_read_without_the_body_that_follows() {
        assert_eq!(
            answered("Server returned non-2xx status code: 404 Not Found: <Key>ada</Key>")
                .as_deref(),
            Some("the store answered 404 Not Found")
        );
        assert_eq!(answered("Error performing GET https://s3/bucket/ada"), None);
    }

    #[test]
    fn what_the_store_answered_is_said_by_its_constant_part_never_its_body() {
        assert_eq!(
            answered(
                "Received redirect without LOCATION, this normally indicates an incorrectly \
                 configured region"
            )
            .as_deref(),
            Some("the store redirected without a location, the sign of a wrong region")
        );
        let said = answered("Server returned error response: <Key>ada</Key><Code>SlowDown</Code>")
            .expect("an error inside a successful answer is said");
        assert!(!said.contains("ada"), "{said}");
    }

    #[test]
    fn a_header_object_store_could_not_read_is_said_by_what_it_holds_never_its_name() {
        let sentences = [
            (
                "Metadata value for \"\\\"x-amz-meta-zzqx\\\"\" contained non UTF-8 characters",
                "user metadata",
            ),
            (
                "Content-Type header contained non UTF-8 characters",
                "Content-Type",
            ),
            (
                "Cache-Control header contained non UTF-8 characters",
                "Cache-Control",
            ),
        ];
        for (sentence, what) in sentences {
            let said = answered(sentence);
            assert_eq!(
                said,
                Some(format!("the object's {what} {UNREAD}")),
                "{sentence}"
            );
            assert!(!said.unwrap_or_default().contains("zzqx"), "{sentence}");
        }
    }

    #[test]
    fn a_failed_fetch_says_its_source_and_what_the_endpoint_did() {
        let eks = "signing as container (AWS_CONTAINER_CREDENTIALS_FULL_URI and \
                   AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE): ";
        let answered = |status: u16| {
            Some(Fetched::Answered(
                StatusCode::from_u16(status).expect("a status"),
            ))
        };
        let cut = Some(Duration::from_millis(7500));
        let instance = "signing as instance_metadata (the EC2 instance's role): ";
        let cut_said = "the fetch did not end within 7.5s, every request and retry included";
        for (signing, met, cut, said, permanent) in [
            (
                Signing::ContainerFull,
                answered(403),
                None,
                format!("{eks}the credential endpoint answered 403 Forbidden"),
                true,
            ),
            (
                Signing::ContainerFull,
                answered(404),
                None,
                format!("{eks}the credential endpoint answered 404 Not Found"),
                true,
            ),
            (
                Signing::ContainerFull,
                answered(400),
                None,
                format!("{eks}the credential endpoint answered 400 Bad Request"),
                true,
            ),
            (
                Signing::ContainerFull,
                answered(200),
                None,
                format!(
                    "{eks}the credential endpoint's answer (200 OK) did not read as credentials"
                ),
                true,
            ),
            (
                Signing::ContainerFull,
                None,
                None,
                format!(
                    "{eks}nothing was asked of the credential endpoint — the token file could not \
                     be read"
                ),
                true,
            ),
            (
                Signing::InstanceMetadata,
                None,
                None,
                "signing as instance_metadata (the EC2 instance's role): nothing was asked of the \
                 credential endpoint"
                    .to_owned(),
                true,
            ),
            (
                Signing::ContainerRelative,
                answered(500),
                None,
                "signing as container (AWS_CONTAINER_CREDENTIALS_RELATIVE_URI): the credential \
                 endpoint answered 500 Internal Server Error"
                    .to_owned(),
                false,
            ),
            (
                Signing::ContainerFull,
                answered(503),
                None,
                format!("{eks}the credential endpoint answered 503 Service Unavailable"),
                false,
            ),
            (
                Signing::ContainerFull,
                answered(429),
                None,
                format!("{eks}the credential endpoint answered 429 Too Many Requests"),
                false,
            ),
            (
                Signing::ContainerFull,
                answered(408),
                None,
                format!("{eks}the credential endpoint answered 408 Request Timeout"),
                false,
            ),
            (
                Signing::WebIdentity,
                Some(Fetched::Transient {
                    status: StatusCode::BAD_REQUEST,
                    code: "Throttling",
                }),
                None,
                "signing as web_identity (AWS_WEB_IDENTITY_TOKEN_FILE and AWS_ROLE_ARN): the \
                 credential endpoint answered 400 Bad Request, Throttling, a refusal that may clear"
                    .to_owned(),
                false,
            ),
            (
                Signing::WebIdentity,
                Some(Fetched::Transient {
                    status: StatusCode::BAD_REQUEST,
                    code: "IDPCommunicationError",
                }),
                cut,
                format!(
                    "signing as web_identity (AWS_WEB_IDENTITY_TOKEN_FILE and AWS_ROLE_ARN): \
                     {cut_said} — the credential endpoint last answered 400 Bad Request, \
                     IDPCommunicationError"
                ),
                false,
            ),
            (
                Signing::WebIdentity,
                Some(Fetched::Unanswered {
                    kind: HttpErrorKind::Timeout,
                    cause: None,
                }),
                None,
                "signing as web_identity (AWS_WEB_IDENTITY_TOKEN_FILE and AWS_ROLE_ARN): the \
                 credential endpoint did not answer: the request timed out"
                    .to_owned(),
                false,
            ),
            (
                Signing::ContainerFull,
                Some(Fetched::Unanswered {
                    kind: HttpErrorKind::Connect,
                    cause: None,
                }),
                None,
                format!("{eks}the credential endpoint did not answer: could not connect"),
                false,
            ),
            (
                Signing::WebIdentity,
                Some(Fetched::HandshakeRefused {
                    remedy: "reissue it".into(),
                    cause: Some("invalid peer certificate: UnknownIssuer".into()),
                }),
                None,
                format!(
                    "signing as web_identity (AWS_WEB_IDENTITY_TOKEN_FILE and AWS_ROLE_ARN): the TLS \
                     handshake with the credential endpoint failed, as it would every attempt: \
                     reissue it — the credential endpoint is verified against the authorities the \
                     store is, so a bundle {} names holds the authority of each: invalid peer \
                     certificate: UnknownIssuer",
                    nest_rs_config::spellings("storage", "TLS_CA_CERT")
                ),
                true,
            ),
            (
                Signing::ContainerFull,
                Some(Fetched::Unanswered {
                    kind: HttpErrorKind::Connect,
                    cause: Some("connection refused".into()),
                }),
                None,
                format!(
                    "{eks}the credential endpoint did not answer: could not connect: connection \
                     refused"
                ),
                false,
            ),
            (
                Signing::InstanceMetadata,
                answered(429),
                cut,
                format!(
                    "{instance}{cut_said} — the credential endpoint last answered 429 Too Many \
                     Requests"
                ),
                false,
            ),
            (
                Signing::InstanceMetadata,
                answered(200),
                cut,
                format!("{instance}{cut_said}"),
                false,
            ),
            (
                Signing::ContainerFull,
                Some(Fetched::Unanswered {
                    kind: HttpErrorKind::Connect,
                    cause: Some("Connection refused (os error 111)".into()),
                }),
                cut,
                format!(
                    "{eks}{cut_said} — the credential endpoint last did not answer: could not \
                     connect: Connection refused (os error 111)"
                ),
                false,
            ),
            (
                Signing::ContainerFull,
                Some(Fetched::Unanswered {
                    kind: HttpErrorKind::Timeout,
                    cause: None,
                }),
                cut,
                format!(
                    "{eks}{cut_said} — the credential endpoint last did not answer: the request \
                     timed out"
                ),
                false,
            ),
            (
                Signing::InstanceMetadata,
                None,
                cut,
                format!("{instance}{cut_said}"),
                false,
            ),
        ] {
            let failed = FetchFailed { signing, met, cut };
            assert_eq!(failed.to_string(), said);
            assert_eq!(failed.permanent(), permanent, "{said}");
            let wrapped = object_store::Error::Generic {
                store: "s3",
                source: Box::new(failed),
            };
            let chain = nest_rs_core::error_message(&wrapped);
            assert!(chain.contains(&said), "{chain}");
        }
    }
}
