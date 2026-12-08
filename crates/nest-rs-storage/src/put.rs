//! [`Put`], what an upload stores beside its bytes, and the headers S3 carries
//! it in: `Content-Type`, and one `x-amz-meta-<name>` per user metadata entry.

use http::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use object_store::{Attribute, Attributes};

use crate::error::{Result, StorageError};

/// The prefix S3 stores a user metadata entry's name under.
const USER_METADATA_PREFIX: &str = "x-amz-meta-";

/// Why a content type no header carries is refused.
const NOT_A_HEADER_VALUE: &str = "is not a header value: printable ASCII, neither blank nor padded";

/// Why a user metadata name no header carries is refused.
const NOT_A_HEADER_NAME: &str = "holds a name that is not an HTTP token: ASCII letters, digits and \
                                 punctuation, neither empty nor spaced";

/// Why a user metadata value no header carries is refused.
const NOT_A_METADATA_VALUE: &str =
    "holds a value that is not a header value: printable ASCII, neither blank nor padded";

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
    /// cannot carry it as written.
    pub(crate) fn headers(&self) -> Result<Vec<(HeaderName, HeaderValue, &str)>> {
        let content_type = header_value(&self.content_type)
            .ok_or(refused("Put::content_type", NOT_A_HEADER_VALUE))?;
        let mut headers = vec![(CONTENT_TYPE, content_type, self.content_type.as_str())];
        for (name, value) in &self.user_metadata {
            let header = HeaderName::from_bytes(format!("{USER_METADATA_PREFIX}{name}").as_bytes())
                .ok()
                .filter(|_| !name.is_empty())
                .ok_or(refused("Put::user_metadata", NOT_A_HEADER_NAME))?;
            let wire =
                header_value(value).ok_or(refused("Put::user_metadata", NOT_A_METADATA_VALUE))?;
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
/// bind as the uploader sends it: anything but printable ASCII, a blank
/// value, or one padded with spaces the signature would trim.
fn header_value(value: &str) -> Option<HeaderValue> {
    let printable = value.bytes().all(|byte| matches!(byte, b' '..=b'~'));
    if !printable || value.is_empty() || value.trim() != value {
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
        for value in ["", " ", " zzqx", "zzqx ", "zzqx\t", "zzqxé", "zzqx\r\nx: y"] {
            cases.push((
                Put::new("text/csv").with_user_metadata([("k", value)]),
                "Put::user_metadata",
                NOT_A_METADATA_VALUE,
            ));
        }

        for (put, argument, reason) in cases {
            let Err(refused) = put.headers() else {
                panic!("{put:?}: no header carries it");
            };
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
}
