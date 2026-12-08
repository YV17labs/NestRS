//! [`Put`], what an upload stores beside its bytes, and the headers S3 carries
//! it in: `Content-Type`, and one `x-amz-meta-<name>` per user metadata entry.

use http::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use object_store::{Attribute, Attributes};

use crate::error::{Result, StorageError};

/// The prefix S3 stores a user metadata entry's name under.
const USER_METADATA_PREFIX: &str = "x-amz-meta-";

/// Why a content type no header carries is refused.
const NOT_A_HEADER_VALUE: &str =
    "is not a header value: printable ASCII, neither blank nor padded, no two spaces in a row";

/// Why a user metadata name no header carries is refused.
const NOT_A_HEADER_NAME: &str = "holds a name that is not an HTTP token: ASCII letters, digits and \
                                 punctuation, neither empty nor spaced";

/// The most user metadata S3 holds for one object, in bytes: each header's
/// name, `x-amz-meta-` included, and its value.
pub const USER_METADATA_LIMIT: usize = 2 * 1024;

/// Why user metadata naming one entry twice is refused.
const DUPLICATE_NAME: &str = "names one entry twice, letter case aside";

/// Why user metadata past S3's limit is refused.
const PAST_LIMIT: &str = "is past S3's 2 KB of user metadata, each header's name and value counted";

/// Why a user metadata value no header carries is refused.
const NOT_A_METADATA_VALUE: &str = "holds a value that is not a header value: printable ASCII, \
                                    neither blank nor padded, no two spaces in a row";

/// What an upload stores beside its bytes, the one value
/// [`put_bytes`](crate::Storage::put_bytes),
/// [`put_stream`](crate::Storage::put_stream) and
/// [`presign_put`](crate::Storage::presign_put) take: a presigned `PUT` binds
/// each, so the store refuses an upload sending other values.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Put {
    /// The `Content-Type` the object is stored with — `application/octet-stream`
    /// for any.
    pub content_type: String,
    /// The name/value pairs stored beside the object as its user metadata
    /// (S3's `x-amz-meta-<name>`), each name lowercased as S3 stores it.
    pub user_metadata: Vec<(String, String)>,
}

impl Put {
    /// An upload storing its object as `content_type`, with no user metadata.
    pub fn new(content_type: impl Into<String>) -> Self {
        Self {
            content_type: content_type.into(),
            user_metadata: Vec::new(),
        }
    }

    /// The same upload, its user metadata replaced by `user_metadata`.
    #[must_use]
    pub fn with_user_metadata<N: Into<String>, V: Into<String>>(
        mut self,
        user_metadata: impl IntoIterator<Item = (N, V)>,
    ) -> Self {
        self.user_metadata = user_metadata
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        self
    }

    /// Each header the upload is sent with — its name, its value on the wire
    /// and the value as written — `Content-Type` first, then the user metadata
    /// in order; refused, naming the field and never its value, where a header
    /// cannot carry it as written, where two names differ by letter case alone,
    /// or past [`USER_METADATA_LIMIT`].
    pub(crate) fn headers(&self) -> Result<Vec<(HeaderName, HeaderValue, &str)>> {
        let content_type = header_value(&self.content_type)
            .ok_or(refused("Put::content_type", NOT_A_HEADER_VALUE))?;
        let mut headers = vec![(CONTENT_TYPE, content_type, self.content_type.as_str())];
        let mut user_metadata_bytes = 0;
        for (name, value) in &self.user_metadata {
            let header = HeaderName::from_bytes(format!("{USER_METADATA_PREFIX}{name}").as_bytes())
                .ok()
                .filter(|_| !name.is_empty())
                .ok_or(refused("Put::user_metadata", NOT_A_HEADER_NAME))?;
            let wire =
                header_value(value).ok_or(refused("Put::user_metadata", NOT_A_METADATA_VALUE))?;
            if headers.iter().any(|(seen, _, _)| *seen == header) {
                return Err(refused("Put::user_metadata", DUPLICATE_NAME));
            }
            user_metadata_bytes += header.as_str().len() + value.len();
            if user_metadata_bytes > USER_METADATA_LIMIT {
                return Err(refused("Put::user_metadata", PAST_LIMIT));
            }
            headers.push((header, wire, value.as_str()));
        }
        Ok(headers)
    }

    /// The attributes object_store stores the upload with, read off
    /// [`headers`](Self::headers).
    pub(crate) fn attributes(&self) -> Result<Attributes> {
        Ok(self
            .headers()?
            .into_iter()
            .map(|(name, _, said)| {
                let attribute = match name.as_str().strip_prefix(USER_METADATA_PREFIX) {
                    Some(name) => Attribute::Metadata(name.to_owned().into()),
                    None => Attribute::ContentType,
                };
                (attribute, said.to_owned())
            })
            .collect())
    }
}

/// The refusal of `argument`, for `reason`.
fn refused(argument: &'static str, reason: &'static str) -> StorageError {
    StorageError::InvalidArgument { argument, reason }
}

/// `value` as a header carries it, or `None` for what a signature cannot
/// bind as the uploader sends it: anything but printable ASCII, or a space
/// SigV4 leaves out of what it signs — a blank value, padding, a second
/// space in a row.
fn header_value(value: &str) -> Option<HeaderValue> {
    let printable = value.bytes().all(|byte| matches!(byte, b' '..=b'~'));
    // SigV4 signs a value trimmed and each run of spaces as one: an empty
    // word is a space the signature would not hold the uploader to.
    if !printable || value.split(' ').any(str::is_empty) {
        return None;
    }
    HeaderValue::from_str(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_put_says_its_type_then_each_name_lowercased_under_s3s_prefix() {
        let put = Put::new("text/csv")
            .with_user_metadata([("Environment", "staging"), ("workspace-id", "ws 1")]);
        let headers = put.headers().expect("every header carries it");
        assert_eq!(
            headers
                .iter()
                .map(|(name, _, said)| (name.as_str(), *said))
                .collect::<Vec<_>>(),
            [
                ("content-type", "text/csv"),
                ("x-amz-meta-environment", "staging"),
                ("x-amz-meta-workspace-id", "ws 1"),
            ]
        );

        let attributes = put.attributes().expect("every header carries it");
        for (attribute, value) in [
            (Attribute::ContentType, "text/csv"),
            (Attribute::Metadata("environment".into()), "staging"),
            (Attribute::Metadata("workspace-id".into()), "ws 1"),
        ] {
            assert_eq!(
                attributes.get(&attribute).map(AsRef::as_ref),
                Some(value),
                "{attribute:?}"
            );
        }
        assert_eq!(attributes.len(), 3);
    }

    #[test]
    fn what_no_header_carries_is_refused_naming_the_argument_never_the_value() {
        let mut cases: Vec<(Put, &str, &str)> = [
            "",
            " ",
            "text/html\r\nx-injected: yes",
            " audio/mpeg",
            "audio/mpeg\t",
            "audio/mpég",
            "audio/\u{7f}mpeg",
            "audio/mpeg;  codecs=mp3",
        ]
        .into_iter()
        .map(|content_type| {
            (
                Put::new(content_type),
                "Put::content_type",
                NOT_A_HEADER_VALUE,
            )
        })
        .collect();
        for name in ["", "work space", "zzqx:b", "zzqxé", "zzqx\n"] {
            cases.push((
                Put::new("text/csv").with_user_metadata([(name, "v")]),
                "Put::user_metadata",
                NOT_A_HEADER_NAME,
            ));
        }
        for value in [
            "",
            " ",
            " zzqx",
            "zzqx ",
            "zzqx\t",
            "zzqxé",
            "zzqx\r\nx: y",
            "zzqx  b",
        ] {
            cases.push((
                Put::new("text/csv").with_user_metadata([("k", value)]),
                "Put::user_metadata",
                NOT_A_METADATA_VALUE,
            ));
        }

        for (put, argument, reason) in cases {
            let refused = refusal(&put);
            assert!(
                matches!(
                    refused,
                    StorageError::InvalidArgument { argument: a, reason: r }
                        if a == argument && r == reason
                ),
                "{put:?}: {refused:?}"
            );
            let printed = nest_rs_testing::printed(&refused);
            for part in ["zzqx", "x-injected", "mpeg", "work space"] {
                assert!(!printed.contains(part), "{put:?}: {printed}");
            }
        }
    }

    /// The refusal `put`'s headers answer.
    fn refusal(put: &Put) -> StorageError {
        let Err(refused) = put.headers() else {
            panic!("{put:?}: refused");
        };
        refused
    }

    #[test]
    fn a_name_written_twice_is_refused_letter_case_aside() {
        for pairs in [
            [("Environment", "a"), ("environment", "b")],
            [("a", "1"), ("a", "2")],
        ] {
            let refused = refusal(&Put::new("text/csv").with_user_metadata(pairs));
            assert!(
                matches!(
                    refused,
                    StorageError::InvalidArgument {
                        argument: "Put::user_metadata",
                        reason: DUPLICATE_NAME,
                    }
                ),
                "{pairs:?}: {refused:?}"
            );
        }
    }

    #[test]
    fn user_metadata_is_held_at_s3s_limit_and_refused_one_byte_past_it() {
        let room = USER_METADATA_LIMIT - (USER_METADATA_PREFIX.len() + 1);
        let at_limit = Put::new("text/csv").with_user_metadata([("a", "v".repeat(room))]);
        at_limit.headers().expect("S3 holds its limit");

        let past = [
            Put::new("text/csv").with_user_metadata([("a", "v".repeat(room + 1))]),
            Put::new("text/csv").with_user_metadata([
                ("a", "v".repeat(room - USER_METADATA_PREFIX.len() - 1)),
                ("b", "v".to_owned()),
            ]),
        ];
        for put in past {
            let refused = refusal(&put);
            assert!(
                matches!(
                    refused,
                    StorageError::InvalidArgument {
                        argument: "Put::user_metadata",
                        reason: PAST_LIMIT,
                    }
                ),
                "{refused:?}"
            );
            let printed = nest_rs_testing::printed(&refused);
            assert!(!printed.contains("vvvv"), "{printed}");
        }
    }
}
