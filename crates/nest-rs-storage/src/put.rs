//! [`Put`], what an upload stores beside its bytes, and the headers S3 carries
//! it in: `Content-Type`, `Cache-Control`, and one `x-amz-meta-<name>` per user
//! metadata entry.

use std::collections::HashSet;

use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderName, HeaderValue};
use object_store::{Attribute, Attributes};

use crate::error::{Result, StorageError};

/// The prefix S3 stores a user metadata entry's name under.
pub(crate) const USER_METADATA_PREFIX: &str = "x-amz-meta-";

/// Why a content type, a cache policy or a user metadata value the store would
/// not hold as written is refused.
const NOT_A_HEADER_VALUE: &str = "holds a value the store does not hold as written: printable \
                                  ASCII, neither blank nor padded, no two spaces in a row";

/// Why a user metadata name no header carries is refused.
const NOT_A_HEADER_NAME: &str = "holds a name that is not an HTTP token: one or more ASCII \
                                 letters, digits or any of !#$%&'*+-.^_`|~";

/// The most user metadata S3 holds for one object, in bytes: each header's
/// name, `x-amz-meta-` included, and its value.
pub const USER_METADATA_LIMIT: usize = 2 * 1024;

/// Why user metadata naming one entry twice is refused.
const DUPLICATE_NAME: &str = "names one entry twice, letter case aside";

/// Why user metadata past S3's limit is refused.
const PAST_LIMIT: &str = "is past S3's 2 KB of user metadata, each header's name and value counted";

/// Why a content type or a user metadata value a presigned `PUT` cannot bind
/// is refused.
const NOT_A_SIGNED_VALUE: &str = "holds a space or a comma, which a presigned `PUT` cannot bind: \
                                  SigV4 signs a run of spaces as one, and a header's lines as \
                                  one value joined by commas";

/// Why a cache policy a presigned `PUT` cannot bind is refused.
const NOT_A_SIGNED_POLICY: &str = "holds a comma no space follows, which a presigned `PUT` cannot \
                                   bind: SigV4 signs a header's lines as one value joined by \
                                   commas; write one space after each, as in `private, no-cache`";

/// What an upload stores beside its bytes, the one value
/// [`put_bytes`](crate::Storage::put_bytes),
/// [`put_stream`](crate::Storage::put_stream) and
/// [`presign_put`](crate::Storage::presign_put) take.
///
/// Each call refuses a `Put` with [`StorageError::InvalidArgument`] before
/// anything reaches a backend, naming the field and never its value, unless:
///
/// - the content type, the cache policy and every user metadata value is
///   printable ASCII, not blank, not padded with spaces, and holds no two spaces
///   in a row: a value the store holds as written;
/// - every user metadata name is an HTTP token — one or more ASCII letters,
///   digits or any of ``!#$%&'*+-.^_`|~`` — stored lowercased;
/// - no two names differ only by letter case;
/// - the user metadata stays within 2 KB, each entry counted as its header's
///   name, `x-amz-meta-` included, plus its value;
/// - for `presign_put`, neither the content type nor a user metadata value
///   holds a space or a comma: SigV4's canonical form signs a run of spaces as
///   one and a header's lines joined by commas, so a URL would not bind such a
///   value as written. Write `text/plain;charset=utf-8`, not `text/plain; charset=utf-8`.
///   A cache policy holds spaces, and commas each followed by one: write
///   `private, no-store`, not `private,no-store`, which its uploader could split
///   over two lines. `head` returns it as the uploader spaced it.
///
/// A presigned `PUT` binds each value it signs, up to Unicode whitespace
/// padding a store's verifier may fold: RustFS 1.0.5 then keeps the value as an
/// RFC 2047 encoded-word, which [`head`](crate::Storage::head) returns as is,
/// so an app comparing what it reads with what it signed sees a mismatch, never
/// a value of the uploader's choosing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Put {
    /// The `Content-Type` the object is stored with — `application/octet-stream`
    /// for any.
    pub content_type: String,
    /// The `Cache-Control` the object is stored with and served under, such as
    /// `public, max-age=31536000, immutable`; `None` stores it without one.
    pub cache_control: Option<String>,
    /// The name/value pairs stored beside the object as its user metadata
    /// (S3's `x-amz-meta-<name>`), under each name lowercased.
    pub user_metadata: Vec<(String, String)>,
}

impl Put {
    /// An upload storing its object as `content_type`, with no cache policy
    /// and no user metadata.
    pub fn new(content_type: impl Into<String>) -> Self {
        Self {
            content_type: content_type.into(),
            cache_control: None,
            user_metadata: Vec::new(),
        }
    }

    /// The same upload, its object served under the `cache_control` policy.
    #[must_use]
    pub fn with_cache_control(mut self, cache_control: impl Into<String>) -> Self {
        self.cache_control = Some(cache_control.into());
        self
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
    /// and the value as written — `Content-Type` first, then `Cache-Control`,
    /// then the user metadata in order; refused, naming the field and never its
    /// value, by the first rule broken, each checked over every entry before the
    /// next: a header carries the content type, the cache policy, every name,
    /// every value; no two names differ by letter case alone; the whole stays
    /// within [`USER_METADATA_LIMIT`].
    pub(crate) fn headers(&self) -> Result<Vec<(HeaderName, HeaderValue, &str)>> {
        let content_type = header_value(&self.content_type)
            .ok_or(refused("Put::content_type", NOT_A_HEADER_VALUE))?;
        let cache_control = self
            .cache_control
            .as_deref()
            .map(|said| {
                header_value(said)
                    .map(|wire| (CACHE_CONTROL, wire, said))
                    .ok_or(refused("Put::cache_control", NOT_A_HEADER_VALUE))
            })
            .transpose()?;
        let names = self
            .user_metadata
            .iter()
            .map(|(name, _)| {
                HeaderName::from_bytes(format!("{USER_METADATA_PREFIX}{name}").as_bytes())
                    .ok()
                    .filter(|_| !name.is_empty())
                    .ok_or(refused("Put::user_metadata", NOT_A_HEADER_NAME))
            })
            .collect::<Result<Vec<_>>>()?;
        let values = self
            .user_metadata
            .iter()
            .map(|(_, value)| {
                header_value(value).ok_or(refused("Put::user_metadata", NOT_A_HEADER_VALUE))
            })
            .collect::<Result<Vec<_>>>()?;
        // std's `RandomState` keys each map at random: names a client chose
        // cannot be made to collide.
        let mut seen = HashSet::with_capacity(names.len());
        if !names.iter().all(|name| seen.insert(name.as_str())) {
            return Err(refused("Put::user_metadata", DUPLICATE_NAME));
        }
        let user_metadata_bytes: usize = names
            .iter()
            .zip(&self.user_metadata)
            .map(|(name, (_, value))| name.as_str().len() + value.len())
            .sum();
        if user_metadata_bytes > USER_METADATA_LIMIT {
            return Err(refused("Put::user_metadata", PAST_LIMIT));
        }
        let mut headers = vec![(CONTENT_TYPE, content_type, self.content_type.as_str())];
        headers.extend(cache_control);
        headers.extend(
            names
                .into_iter()
                .zip(values)
                .zip(&self.user_metadata)
                .map(|((name, wire), (_, said))| (name, wire, said.as_str())),
        );
        Ok(headers)
    }

    /// [`headers`](Self::headers) as a presigned `PUT` signs them: refused, in
    /// their order, by the first whose value SigV4 signs as another's too.
    pub(crate) fn signed_headers(&self) -> Result<Vec<(HeaderName, HeaderValue, &str)>> {
        let headers = self.headers()?;
        for (name, _, said) in &headers {
            let (argument, reason, bound) = if *name == CACHE_CONTROL {
                (
                    "Put::cache_control",
                    NOT_A_SIGNED_POLICY,
                    signed_on_one_line(said),
                )
            } else if *name == CONTENT_TYPE {
                (
                    "Put::content_type",
                    NOT_A_SIGNED_VALUE,
                    signed_as_itself(said),
                )
            } else {
                (
                    "Put::user_metadata",
                    NOT_A_SIGNED_VALUE,
                    signed_as_itself(said),
                )
            };
            if !bound {
                return Err(refused(argument, reason));
            }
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
                    Some(entry) => Attribute::Metadata(entry.to_owned().into()),
                    None if name == CACHE_CONTROL => Attribute::CacheControl,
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

/// `value` as a header carries it, or `None` for what the client would not
/// sign as it sends: anything but printable ASCII, or a space SigV4 leaves
/// out of what it signs — a blank value, padding, a second space in a row.
fn header_value(value: &str) -> Option<HeaderValue> {
    let printable = value.bytes().all(|byte| matches!(byte, b' '..=b'~'));
    // object_store signs a value trimmed and each run of spaces as one, and
    // sends it as written: an empty word is a space sent and never signed.
    if !printable || value.split(' ').any(str::is_empty) {
        return None;
    }
    HeaderValue::from_str(value).ok()
}

/// Whether `value` is the only field value of visible ASCII that SigV4 signs
/// as it signs `value`: its canonical form trims a value, makes each run of
/// whitespace one space and joins a header's lines with commas. A verifier
/// folding whitespace outside ASCII also admits `value` padded with it.
fn signed_as_itself(value: &str) -> bool {
    !value.contains([' ', ','])
}

/// Whether no sending of `policy` over several lines is signed as it is: SigV4
/// joins a header's lines with bare commas, each line trimmed, so a comma a
/// space follows joins none. A run of spaces is still signed as one, and says
/// the same list of directives (RFC 9110 §5.6.1). Split, a server keeping the
/// first line alone would serve `private,no-store` without its `no-store`.
fn signed_on_one_line(policy: &str) -> bool {
    policy.split(',').skip(1).all(|rest| rest.starts_with(' '))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_put_says_its_type_its_cache_policy_then_each_name_lowercased_under_s3s_prefix() {
        let put = Put::new("text/csv")
            .with_cache_control("private, no-cache")
            .with_user_metadata([("Environment", "staging"), ("workspace-id", "ws 1")]);
        let headers = put.headers().expect("every header carries it");
        assert_eq!(
            headers
                .iter()
                .map(|(name, _, said)| (name.as_str(), *said))
                .collect::<Vec<_>>(),
            [
                ("content-type", "text/csv"),
                ("cache-control", "private, no-cache"),
                ("x-amz-meta-environment", "staging"),
                ("x-amz-meta-workspace-id", "ws 1"),
            ]
        );

        let attributes = put.attributes().expect("every header carries it");
        for (attribute, value) in [
            (Attribute::ContentType, "text/csv"),
            (Attribute::CacheControl, "private, no-cache"),
            (Attribute::Metadata("environment".into()), "staging"),
            (Attribute::Metadata("workspace-id".into()), "ws 1"),
        ] {
            assert_eq!(
                attributes.get(&attribute).map(AsRef::as_ref),
                Some(value),
                "{attribute:?}"
            );
        }
        assert_eq!(attributes.len(), 4);
    }

    #[test]
    fn user_metadata_given_twice_keeps_the_second_alone() {
        let put = Put::new("text/csv")
            .with_user_metadata([("a", "1")])
            .with_user_metadata([("b", "2")]);
        assert_eq!(put.user_metadata, [("b".to_owned(), "2".to_owned())]);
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
        for policy in ["", " no-store", "public,  zzqx", "zzqx\r\nx-injected: yes"] {
            cases.push((
                Put::new("text/csv").with_cache_control(policy),
                "Put::cache_control",
                NOT_A_HEADER_VALUE,
            ));
        }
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
                NOT_A_HEADER_VALUE,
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
    fn of_two_rules_broken_the_first_in_order_is_refused_whichever_entry_breaks_it() {
        let long = "v".repeat(USER_METADATA_LIMIT - 20);
        let cases = [
            (
                Put::new("").with_user_metadata([("a b", "v")]),
                "Put::content_type",
                NOT_A_HEADER_VALUE,
            ),
            (
                Put::new("").with_cache_control(""),
                "Put::content_type",
                NOT_A_HEADER_VALUE,
            ),
            (
                Put::new("text/csv")
                    .with_cache_control("")
                    .with_user_metadata([("a b", "v")]),
                "Put::cache_control",
                NOT_A_HEADER_VALUE,
            ),
            (
                Put::new("text/csv").with_user_metadata([("a", " v"), ("b c", "v")]),
                "Put::user_metadata",
                NOT_A_HEADER_NAME,
            ),
            (
                Put::new("text/csv").with_user_metadata([("a", "1"), ("A", "2"), ("b c", "3")]),
                "Put::user_metadata",
                NOT_A_HEADER_NAME,
            ),
            (
                Put::new("text/csv").with_user_metadata([("a", "1"), ("A", "2"), ("b", " 3")]),
                "Put::user_metadata",
                NOT_A_HEADER_VALUE,
            ),
            (
                Put::new("text/csv").with_user_metadata([
                    ("a", long.as_str()),
                    ("b", "v"),
                    ("c d", "v"),
                ]),
                "Put::user_metadata",
                NOT_A_HEADER_NAME,
            ),
            (
                Put::new("text/csv").with_user_metadata([
                    ("a", long.as_str()),
                    ("b", "v"),
                    ("c", " v"),
                ]),
                "Put::user_metadata",
                NOT_A_HEADER_VALUE,
            ),
            (
                Put::new("text/csv").with_user_metadata([
                    ("a", long.as_str()),
                    ("b", "v"),
                    ("A", "v"),
                ]),
                "Put::user_metadata",
                DUPLICATE_NAME,
            ),
        ];
        for (put, argument, reason) in cases {
            let refused = refusal(&put);
            assert!(
                matches!(
                    refused,
                    StorageError::InvalidArgument { argument: a, reason: r }
                        if a == argument && r == reason
                ),
                "{:?}: {refused:?}",
                put.user_metadata
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>()
            );
        }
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
    fn a_presigned_put_signs_no_value_it_cannot_bind_and_an_upload_still_carries_it() {
        let cases = [
            (
                Put::new("text/plain; charset=utf-8"),
                "Put::content_type",
                NOT_A_SIGNED_VALUE,
            ),
            (
                Put::new("text/csv").with_user_metadata([("k", "zzqx 1")]),
                "Put::user_metadata",
                NOT_A_SIGNED_VALUE,
            ),
            (
                Put::new("text/plain; charset=utf-8").with_user_metadata([("k", "zzqx 1")]),
                "Put::content_type",
                NOT_A_SIGNED_VALUE,
            ),
            (
                Put::new("text/plain; charset=utf-8").with_user_metadata([("a b", "v")]),
                "Put::user_metadata",
                NOT_A_HEADER_NAME,
            ),
            (
                Put::new("text/csv").with_user_metadata([("a", "zzqx 1"), ("A", "v")]),
                "Put::user_metadata",
                DUPLICATE_NAME,
            ),
            (
                Put::new("multipart/mixed;boundary=zzqx,1"),
                "Put::content_type",
                NOT_A_SIGNED_VALUE,
            ),
            (
                Put::new("text/csv").with_user_metadata([("k", "zzqx,1")]),
                "Put::user_metadata",
                NOT_A_SIGNED_VALUE,
            ),
            (
                Put::new("text/plain; charset=utf-8").with_user_metadata([("k", "zzqx,1")]),
                "Put::content_type",
                NOT_A_SIGNED_VALUE,
            ),
            (
                Put::new("text/csv").with_user_metadata([("a", "zzqx,1"), ("A", "v")]),
                "Put::user_metadata",
                DUPLICATE_NAME,
            ),
            (
                Put::new("text/csv")
                    .with_cache_control("zzqx,no-store")
                    .with_user_metadata([("k", "zzqx 1")]),
                "Put::cache_control",
                NOT_A_SIGNED_POLICY,
            ),
        ];
        for (put, argument, reason) in cases {
            let refused = put
                .signed_headers()
                .expect_err("a presigned `PUT` refuses it");
            assert!(
                matches!(
                    refused,
                    StorageError::InvalidArgument { argument: a, reason: r }
                        if a == argument && r == reason
                ),
                "{put:?}: {refused:?}"
            );
            let printed = nest_rs_testing::printed(&refused);
            for part in ["zzqx", "charset", "boundary"] {
                assert!(!printed.contains(part), "{put:?}: {printed}");
            }
            if [NOT_A_SIGNED_VALUE, NOT_A_SIGNED_POLICY].contains(&reason) {
                put.headers().expect("an upload carries it");
            }
        }

        let spaceless = Put::new("text/plain;charset=utf-8").with_user_metadata([("k", "ws1")]);
        let said = |headers: Vec<(HeaderName, HeaderValue, &str)>| {
            headers
                .into_iter()
                .map(|(name, _, said)| (name.as_str().to_owned(), said.to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            said(
                spaceless
                    .signed_headers()
                    .expect("a presigned `PUT` binds it")
            ),
            said(spaceless.headers().expect("an upload carries it"))
        );
    }

    /// What SigV4 signs for the lines one header is sent in (AWS, *Create a
    /// canonical request*): each line trimmed, each run of whitespace one space,
    /// the lines joined by commas, `whitespace` being what the verifier folds.
    fn signed_for(lines: &[&str], whitespace: fn(char) -> bool) -> String {
        lines
            .iter()
            .map(|line| {
                line.split(whitespace)
                    .filter(|word| !word.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// A space or a tab: what a field value leaves out around it (RFC 9110
    /// §5.5), and the least a verifier folds.
    fn is_field_space(letter: char) -> bool {
        matches!(letter, ' ' | '\t')
    }

    /// Every sending of one or two lines among `lines`, under what a verifier
    /// folding `whitespace` signs for it.
    fn sendings(lines: &[String], whitespace: fn(char) -> bool) -> HashMap<String, Vec<Vec<&str>>> {
        let mut sendings: HashMap<String, Vec<Vec<&str>>> = HashMap::new();
        for first in lines {
            sendings
                .entry(signed_for(&[first], whitespace))
                .or_default()
                .push(vec![first]);
            for second in lines {
                sendings
                    .entry(signed_for(&[first, second], whitespace))
                    .or_default()
                    .push(vec![first, second]);
            }
        }
        sendings
    }

    /// What a client reads of `line` as text: its field value, when a header
    /// carries it as visible ASCII.
    fn read(line: &str) -> Option<&str> {
        let value = line.trim_matches(is_field_space);
        HeaderValue::from_bytes(value.as_bytes())
            .is_ok_and(|kept| kept.to_str().is_ok())
            .then_some(value)
    }

    /// Every string of `length` characters among `alphabet`.
    fn spelled(alphabet: &[char], length: usize) -> Vec<String> {
        (0..length).fold(vec![String::new()], |spelled, _| {
            spelled
                .iter()
                .flat_map(|prefix| {
                    alphabet.iter().map(move |letter| {
                        let mut longer = prefix.clone();
                        longer.push(*letter);
                        longer
                    })
                })
                .collect()
        })
    }

    #[test]
    fn a_presigned_put_signs_a_value_exactly_when_no_other_field_value_is_signed_as_it() {
        let alphabet = ['a', ' ', '\t', ','];
        let lines: Vec<String> = (0..=3)
            .flat_map(|length| spelled(&alphabet, length))
            .collect();
        let sendings = sendings(&lines, is_field_space);
        for value in lines.iter().filter(|value| header_value(value).is_some()) {
            let alike = &sendings[&signed_for(&[value], is_field_space)];
            let only = alike.iter().all(|sending| {
                matches!(sending[..], [line] if line.trim_matches(is_field_space) == value.as_str())
            });
            for put in [
                Put::new(value.as_str()),
                Put::new("text/csv").with_user_metadata([("k", value.as_str())]),
            ] {
                assert_eq!(put.signed_headers().is_ok(), only, "{value:?}");
            }
        }
    }

    #[test]
    fn a_presigned_put_signs_no_cache_policy_a_split_over_lines_is_signed_as() {
        let lines: Vec<String> = (0..=4)
            .flat_map(|length| spelled(&['a', ' ', ','], length))
            .collect();
        let sendings = sendings(&lines, is_field_space);
        let signed = |policy: &str| {
            let put = Put::new("text/csv").with_cache_control(policy);
            put.signed_headers().is_ok()
        };
        for policy in lines.iter().filter(|line| signed(line)) {
            let alike = &sendings[&signed_for(&[policy], is_field_space)];
            assert!(alike.iter().all(|sent| sent.len() == 1), "{policy:?}");
        }
        assert!(signed("a, a"));
    }

    #[test]
    fn a_verifier_folding_every_unicode_whitespace_admits_a_signed_value_or_one_no_client_reads() {
        let alphabet = ['a', ' ', '\t', '\u{b}', '\u{a0}', ','];
        let lines: Vec<String> = (0..=3)
            .flat_map(|length| spelled(&alphabet, length))
            .collect();
        let sendings = sendings(&lines, char::is_whitespace);
        for value in lines.iter().filter(|value| header_value(value).is_some()) {
            let alike = &sendings[&signed_for(&[value], char::is_whitespace)];
            let bound = alike.iter().all(|sending| {
                matches!(sending[..], [line] if read(line).is_none_or(|read| read == value.as_str()))
            });
            for put in [
                Put::new(value.as_str()),
                Put::new("text/csv").with_user_metadata([("k", value.as_str())]),
            ] {
                assert_eq!(put.signed_headers().is_ok(), bound, "{value:?}");
            }
        }
        assert!(sendings[&signed_for(&["a"], char::is_whitespace)].contains(&vec!["\u{a0}a"]));
        assert_eq!(read("\u{a0}a"), None);
    }

    /// Comparing every pair of 100 000 names takes minutes; one pass, well under a second.
    #[test]
    fn a_hundred_thousand_entries_are_refused_in_one_pass_over_their_names() {
        let entries = || (0..100_000).map(|at| (format!("a{at}"), "v"));
        let cases = [
            (
                Put::new("text/csv").with_user_metadata(entries()),
                PAST_LIMIT,
            ),
            (
                Put::new("text/csv").with_user_metadata(entries().chain([("A0".to_owned(), "v")])),
                DUPLICATE_NAME,
            ),
        ];
        for (put, reason) in cases {
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || send.send(refusal(&put)));
            let refused = receive
                .recv_timeout(Duration::from_secs(10))
                .expect("refused within ten seconds");
            assert!(
                matches!(
                    refused,
                    StorageError::InvalidArgument { argument: "Put::user_metadata", reason: r }
                        if r == reason
                ),
                "{refused:?}"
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
