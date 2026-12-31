//! Presign, list and streamed-upload round-trips through [`Storage`]
//! (`src/client.rs`) against the live S3-compatible server.

use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use futures_util::StreamExt;
use nest_rs_core::{FileDeclaration, ToProblem, Upload};
use nest_rs_storage::__private::{MULTIPART_PART_SIZE, USER_METADATA_LIMIT};
use nest_rs_storage::{PresignedRequest, Put, StorageConfig, StorageError, TARGET};
use reqwest::StatusCode;

use crate::{Carry, config, deleting, deleting_each, proxied, proxy, storage, unique};

/// What the client logs about an interrupted upload's parts, copied: exported,
/// a wording change would break the API. The abort's only witness, since
/// `object_store` cannot list multipart uploads.
const DISCARDED: &str = "discarded the parts of an interrupted multipart upload";
const DANGLING: &str = "multipart upload left dangling parts";
const CANCELLED: &str = "multipart upload was cancelled mid-flight; discarding its parts";

/// `request` as the uploader sends it: its method, URL and headers, verbatim.
fn sent(http: &reqwest::Client, request: &PresignedRequest) -> reqwest::RequestBuilder {
    request.headers.iter().fold(
        http.request(request.method.clone(), &request.url),
        |sent, (name, value)| sent.header(name, value),
    )
}

/// The status the store answers `upload` with, and its error document's `<Code>`.
async fn answered(upload: reqwest::RequestBuilder) -> (StatusCode, Option<String>) {
    let answer = upload
        .body(b"ref,amount".to_vec())
        .send()
        .await
        .expect("PUT send");
    let status = answer.status();
    let said = answer.text().await.unwrap_or_default();
    let code = said
        .split_once("<Code>")
        .and_then(|(_, rest)| rest.split_once("</Code>"))
        .map(|(code, _)| code.to_owned());
    (status, code)
}

#[tokio::test]
async fn presign_put_get_round_trip() {
    let s = storage().await;
    let http = reqwest::Client::new();

    let key = unique("hello.txt");
    let _deleting = deleting(&key);
    let key = key.as_str();
    let body = b"object_store presign round-trip \xf0\x9f\x9a\x80".to_vec();

    let put = s
        .presign_put(key, &Put::new("text/plain"), Duration::from_secs(300))
        .await
        .expect("presign_put");
    let put_resp = sent(&http, &put)
        .body(body.clone())
        .send()
        .await
        .expect("PUT send");
    assert!(
        put_resp.status().is_success(),
        "presigned PUT failed: {} — {}",
        put_resp.status(),
        put_resp.text().await.unwrap_or_default()
    );
    eprintln!("PUT  {key} -> 200");

    let get = s
        .presign_get(key, Duration::from_secs(300))
        .await
        .expect("presign_get");
    let got = sent(&http, &get).send().await.expect("GET send");
    assert!(
        got.status().is_success(),
        "presigned GET failed: {}",
        got.status()
    );
    let got_bytes = got.bytes().await.expect("GET body").to_vec();
    assert_eq!(got_bytes, body, "presigned GET bytes mismatch");
    eprintln!("GET(presigned) {} -> {} bytes match", key, got_bytes.len());

    let server_bytes = s.get_bytes(key).await.expect("get_bytes");
    assert_eq!(server_bytes.as_ref(), body.as_slice(), "get_bytes mismatch");
    eprintln!(
        "get_bytes      {} -> {} bytes match",
        key,
        server_bytes.len()
    );

    let info = s.head(key).await.expect("head").expect("object present");
    assert_eq!(info.byte_size, body.len() as u64, "head size mismatch");
    assert_eq!(info.content_type.as_deref(), Some("text/plain"));
    assert!(info.etag.is_some(), "{info:?}");
    eprintln!("head           {} -> size={}", key, info.byte_size);

    let absent = s
        .head(&unique("does-not-exist"))
        .await
        .expect("head absent");
    assert!(absent.is_none(), "expected None for absent object");
    eprintln!("head(absent)   -> None (Ok)");

    let key2 = unique("variant.webp");
    let _deleting_variant = deleting(&key2);
    let key2 = key2.as_str();
    s.put_bytes(key2, vec![1, 2, 3, 4], &Put::new("image/webp"))
        .await
        .expect("put_bytes");
    let rt = s.get_bytes(key2).await.expect("get_bytes key2");
    assert_eq!(rt.as_ref(), &[1, 2, 3, 4], "put_bytes round-trip mismatch");
    eprintln!("put_bytes/get  {} -> 4 bytes match", key2);
}

struct Song;

impl Upload for Song {
    const FILE: FileDeclaration = FileDeclaration::new("file", 4096, &["audio/mpeg"]);
}

/// Through the presigned URL a client is handed: objects of no byte, under what a
/// type is read off, and past it.
#[tokio::test]
async fn confirm_judges_what_a_client_sent_through_its_presigned_url() {
    let s = storage().await;
    let http = reqwest::Client::new();
    let song = |len: usize| [b"ID3\x04".as_slice(), &vec![0; len]].concat();
    for (bytes, refused) in [
        (song(8), None),
        (song(4000), None),
        (song(4093), Some(413)),
        (b"<script>".to_vec(), Some(415)),
        (Vec::new(), Some(415)),
    ] {
        let key = unique("confirmed.mp3");
        let _deleting = deleting(&key);
        assert!(s.confirm::<Song>(&key).await.expect("confirm").is_none());
        let len = bytes.len();
        let put = s
            .presign_put(&key, &Put::new("audio/mpeg"), Duration::from_secs(60))
            .await
            .expect("presign");
        let uploaded = sent(&http, &put).body(bytes).send().await;
        assert_eq!(uploaded.expect("PUT").status(), StatusCode::OK);
        match (s.confirm::<Song>(&key).await, refused) {
            (Ok(Some(stored)), None) => assert_eq!(stored.byte_size, len as u64),
            (Err(error), Some(status)) => {
                let problem = error.to_problem().expect("the client's own to read");
                assert_eq!(problem.status(), status, "{len}: {error}");
            }
            (confirmed, _) => panic!("{len}: {confirmed:?}"),
        }
    }
}

#[tokio::test]
async fn an_object_a_test_files_is_deleted_though_the_test_panics() {
    let s = storage().await;
    let key = unique("panicked.txt");
    let filed = key.clone();
    let ended = tokio::spawn(async move {
        let s = storage().await;
        let _deleting = deleting(&filed);
        s.put_bytes(&filed, b"x".to_vec(), &Put::new("text/plain"))
            .await
            .expect("put_bytes");
        panic!("the test fails with its object filed");
    })
    .await;
    assert!(ended.expect_err("the task panicked").is_panic());
    assert!(
        s.head(&key).await.expect("head").is_none(),
        "the object is deleted"
    );
}

/// What is under a key once a presigned `PUT` to it was answered, as `head` reads it.
#[derive(Debug, PartialEq, Eq)]
enum Kept {
    /// No object.
    Nothing,
    /// An object, its content type and its user metadata.
    Read(Option<String>, BTreeMap<String, String>),
    /// An object `head` refuses to read.
    Unread,
}

/// What the store does with one sending of a presigned `PUT`, compared whole.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    status: StatusCode,
    /// Its error document's `<Code>`.
    code: Option<String>,
    kept: Kept,
}

/// One sending of a presigned `PUT`, and what the store was recorded doing with it.
struct Sending {
    said: &'static str,
    /// The signed headers not sent.
    left_out: &'static [&'static str],
    /// The lines sent after the signed ones.
    added: &'static [(&'static str, &'static [u8])],
    answered: Outcome,
}

/// A sending refused with `status` under `code`, nothing landing.
fn refused(status: StatusCode, code: &str) -> Outcome {
    Outcome {
        status,
        code: Some(code.to_owned()),
        kept: Kept::Nothing,
    }
}

/// A sending refused as signed for another request.
fn mismatch() -> Outcome {
    refused(StatusCode::FORBIDDEN, "SignatureDoesNotMatch")
}

/// A sending refused for a header its URL did not sign.
fn denied() -> Outcome {
    refused(StatusCode::FORBIDDEN, "AccessDenied")
}

/// A sending refused for a field value the store does not take.
fn invalid() -> Outcome {
    refused(StatusCode::BAD_REQUEST, "InvalidArgument")
}

/// A sending landed with the signed type, `head` reading `environment` as its
/// one user metadata entry.
fn landed(environment: &str) -> Outcome {
    Outcome {
        status: StatusCode::OK,
        code: None,
        kept: Kept::Read(
            Some("text/csv".to_owned()),
            metadata(&[("environment", environment)]),
        ),
    }
}

/// What the dev container's RustFS does with each sending of one presigned
/// `PUT` (`.claude/decisions/storage-port-by-url.md`).
#[tokio::test]
async fn the_dev_store_answers_each_sending_of_a_presigned_put_as_recorded() {
    const TYPE: &str = "content-type";
    const ENVIRONMENT: &str = "x-amz-meta-environment";
    const PADDED_TYPE: &[u8] = "\u{a0}text/csv".as_bytes();
    const PADDED_ENVIRONMENT: &[u8] = "\u{a0}staging".as_bytes();
    const CAFE: &[u8] = "caf\u{e9}".as_bytes();
    let s = storage().await;
    let http = reqwest::Client::new();
    let signed = Put::new("text/csv").with_user_metadata([("Environment", "staging")]);

    let sendings = [
        Sending {
            said: "sent as signed",
            left_out: &[],
            added: &[],
            answered: landed("staging"),
        },
        Sending {
            said: "the signed type changed",
            left_out: &[TYPE],
            added: &[(TYPE, b"text/html")],
            answered: mismatch(),
        },
        Sending {
            said: "the signed type left out",
            left_out: &[TYPE],
            added: &[],
            answered: mismatch(),
        },
        Sending {
            said: "the signed type followed by a second line",
            left_out: &[],
            added: &[(TYPE, b"text/html")],
            answered: mismatch(),
        },
        Sending {
            said: "the signed type padded with spaces",
            left_out: &[TYPE],
            added: &[(TYPE, b"  text/csv  ")],
            answered: landed("staging"),
        },
        Sending {
            said: "the signed type padded with a no-break space",
            left_out: &[TYPE],
            added: &[(TYPE, PADDED_TYPE)],
            answered: invalid(),
        },
        Sending {
            said: "a signed user metadata value changed",
            left_out: &[ENVIRONMENT],
            added: &[(ENVIRONMENT, b"production")],
            answered: mismatch(),
        },
        Sending {
            said: "a signed user metadata entry left out",
            left_out: &[ENVIRONMENT],
            added: &[],
            answered: mismatch(),
        },
        Sending {
            said: "a signed user metadata entry followed by a second line",
            left_out: &[],
            added: &[(ENVIRONMENT, b"production")],
            answered: mismatch(),
        },
        Sending {
            said: "a signed user metadata value padded with spaces",
            left_out: &[ENVIRONMENT],
            added: &[(ENVIRONMENT, b"  staging  ")],
            answered: landed("staging"),
        },
        Sending {
            said: "a signed user metadata value padded with a no-break space",
            left_out: &[ENVIRONMENT],
            added: &[(ENVIRONMENT, PADDED_ENVIRONMENT)],
            answered: landed("=?UTF-8?B?wqBzdGFnaW5n?="),
        },
        Sending {
            said: "an unsigned user metadata entry added",
            left_out: &[],
            added: &[("x-amz-meta-workspace-id", b"added")],
            answered: denied(),
        },
        Sending {
            said: "an unsigned x-amz-acl added",
            left_out: &[],
            added: &[("x-amz-acl", b"public-read")],
            answered: denied(),
        },
        Sending {
            said: "an unsigned x-amz-tagging added",
            left_out: &[],
            added: &[("x-amz-tagging", b"added=1")],
            answered: denied(),
        },
        Sending {
            said: "an unsigned cache-control outside visible ASCII added",
            left_out: &[],
            added: &[("cache-control", CAFE)],
            answered: invalid(),
        },
        Sending {
            said: "an unsigned content-disposition outside visible ASCII added",
            left_out: &[],
            added: &[("content-disposition", CAFE)],
            answered: invalid(),
        },
        Sending {
            said: "an unsigned content-encoding outside visible ASCII added",
            left_out: &[],
            added: &[("content-encoding", CAFE)],
            answered: invalid(),
        },
        Sending {
            said: "an unsigned content-language outside visible ASCII added",
            left_out: &[],
            added: &[("content-language", CAFE)],
            answered: invalid(),
        },
    ];
    let keys: Vec<String> = (0..sendings.len())
        .map(|at| unique(&format!("sending-{at}.csv")))
        .collect();
    let _deleting = deleting_each(&keys);

    let answers =
        futures_util::future::join_all(sendings.iter().zip(&keys).map(|(sending, key)| async {
            let mut put = s
                .presign_put(key, &signed, Duration::from_secs(300))
                .await
                .expect("presign_put");
            put.headers
                .retain(|(name, _)| !sending.left_out.contains(&name.as_str()));
            let upload = sending
                .added
                .iter()
                .fold(sent(&http, &put), |upload, (name, value)| {
                    upload.header(
                        *name,
                        reqwest::header::HeaderValue::from_bytes(value).expect("a field value"),
                    )
                });
            let (status, code) = answered(upload).await;
            let kept = match s.head(key).await {
                Ok(None) => Kept::Nothing,
                Ok(Some(meta)) => Kept::Read(meta.content_type, meta.user_metadata),
                Err(StorageError::Head { .. }) => Kept::Unread,
                Err(other) => panic!("{}: head: {other:?}", sending.said),
            };
            Outcome { status, code, kept }
        }))
        .await;

    let differing: Vec<_> = sendings
        .iter()
        .zip(&answers)
        .filter(|(sending, answered)| sending.answered != **answered)
        .map(|(sending, answered)| (sending.said, &sending.answered, answered))
        .collect();
    assert!(
        differing.is_empty(),
        "(sending, recorded, answered): {differing:#?}"
    );
}

/// `pairs` as [`head`](nest_rs_storage::Storage::head) reads user metadata.
fn metadata(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[tokio::test]
async fn what_a_put_names_is_stored_names_lowercased_and_read_back_as_written_whichever_call_uploads()
 {
    let s = storage().await;
    // An RFC 2047 encoded-word, `café`, is a value like any other: nothing decodes it.
    let put = Put::new("text/plain; charset=utf-8").with_user_metadata([
        ("Environment", "staging"),
        ("workspace-id", "ws 1"),
        ("tags", "public,draft"),
        ("note", "=?UTF-8?B?Y2Fmw6k=?="),
    ]);
    let (bytes_key, stream_key, plain_key) = (
        unique("bytes.csv"),
        unique("stream.csv"),
        unique("plain.csv"),
    );
    let _deleting = deleting_each([&bytes_key, &stream_key, &plain_key]);
    s.put_bytes(&bytes_key, b"ref,amount".to_vec(), &put)
        .await
        .expect("put_bytes");
    s.put_stream(
        &stream_key,
        &put,
        futures_util::stream::iter([Ok(bytes::Bytes::from_static(b"ref,amount"))]),
    )
    .await
    .expect("put_stream");
    s.put_bytes(&plain_key, b"ref".to_vec(), &Put::new("text/csv"))
        .await
        .expect("put_bytes");

    for key in [&bytes_key, &stream_key] {
        let stored = s.head(key).await.expect("head").expect("object present");
        assert_eq!(
            stored.content_type.as_deref(),
            Some("text/plain; charset=utf-8"),
            "{key}"
        );
        assert_eq!(
            stored.user_metadata,
            metadata(&[
                ("environment", "staging"),
                ("note", "=?UTF-8?B?Y2Fmw6k=?="),
                ("tags", "public,draft"),
                ("workspace-id", "ws 1"),
            ]),
            "{key}"
        );
    }
    let plain = s
        .head(&plain_key)
        .await
        .expect("head")
        .expect("object present");
    assert!(plain.user_metadata.is_empty(), "{plain:?}");
}

#[tokio::test]
async fn user_metadata_at_the_limit_the_call_accepts_is_stored() {
    let s = storage().await;
    let key = unique("at-limit.csv");
    let _deleting = deleting(&key);
    let value = "v".repeat(USER_METADATA_LIMIT - "x-amz-meta-a".len());
    s.put_bytes(
        &key,
        b"ref".to_vec(),
        &Put::new("text/csv").with_user_metadata([("a", value.as_str())]),
    )
    .await
    .expect("the store holds what the call accepts");

    let stored = s.head(&key).await.expect("head").expect("object present");
    let read = stored.user_metadata.get("a").expect("the entry is stored");
    assert_eq!(read.len(), value.len());
    assert_eq!(*read, value);
}

/// What the dev container's RustFS does with an entity header a presigned
/// `PUT` did not sign (`.claude/decisions/storage-port-by-url.md`).
#[tokio::test]
async fn the_dev_store_keeps_an_entity_header_a_presigned_put_did_not_sign() {
    let s = storage().await;
    let http = reqwest::Client::new();

    let key = unique("disposed.csv");
    let _deleting = deleting(&key);
    let put = s
        .presign_put(&key, &Put::new("text/csv"), Duration::from_secs(300))
        .await
        .expect("presign_put");

    let added = sent(&http, &put)
        .header("content-disposition", "attachment; filename=\"added.csv\"")
        .body(b"ref,amount".to_vec())
        .send()
        .await
        .expect("PUT send");
    let status = added.status();
    let said = added.text().await.unwrap_or_default();
    let stored = s.head(&key).await.expect("head");
    let get = s
        .presign_get(&key, Duration::from_secs(300))
        .await
        .expect("presign_get");
    let served = sent(&http, &get)
        .send()
        .await
        .expect("GET send")
        .headers()
        .get("content-disposition")
        .map(|value| value.as_bytes().to_vec());

    assert_eq!(status, StatusCode::OK, "{said}");
    let stored = stored.expect("the upload landed");
    assert_eq!(stored.content_type.as_deref(), Some("text/csv"));
    assert!(stored.user_metadata.is_empty(), "{stored:?}");
    assert_eq!(
        served.as_deref(),
        Some(b"attachment; filename=\"added.csv\"".as_slice()),
        "{:?}",
        served.as_deref().map(String::from_utf8_lossy)
    );
}

#[tokio::test]
async fn an_object_is_served_under_the_cache_policy_its_upload_names_whichever_call_uploads() {
    let s = storage().await;
    let http = reqwest::Client::new();
    let policy = "public, max-age=31536000, immutable";
    let named = Put::new("image/webp").with_cache_control(policy);
    let keys = ["bytes.webp", "stream.webp", "presigned.webp", "plain.webp"].map(unique);
    let _deleting = deleting_each(&keys);
    let [bytes, stream, presigned, plain] = &keys;
    s.put_bytes(bytes, b"webp".to_vec(), &named)
        .await
        .expect("put_bytes");
    s.put_stream(
        stream,
        &named,
        futures_util::stream::iter([Ok(bytes::Bytes::from_static(b"webp"))]),
    )
    .await
    .expect("put_stream");
    let put = s
        .presign_put(presigned, &named, Duration::from_secs(300))
        .await
        .expect("presign_put");
    assert_eq!(answered(sent(&http, &put)).await, (StatusCode::OK, None));
    s.put_bytes(plain, b"webp".to_vec(), &Put::new("image/webp"))
        .await
        .expect("put_bytes");

    for (key, policy) in [
        (bytes, Some(policy)),
        (stream, Some(policy)),
        (presigned, Some(policy)),
        (plain, None),
    ] {
        let stored = s.head(key).await.expect("head").expect("object present");
        assert_eq!(stored.cache_control.as_deref(), policy, "{key}");
        let get = s
            .presign_get(key, Duration::from_secs(300))
            .await
            .expect("presign_get");
        let served = sent(&http, &get).send().await.expect("GET send");
        assert_eq!(served.status(), StatusCode::OK, "{key}");
        assert_eq!(
            served.headers().get("cache-control").map(|v| v.as_bytes()),
            policy.map(str::as_bytes),
            "{key}"
        );
    }
}

/// What the dev container's RustFS does with each sending of a signed cache
/// policy (`.claude/decisions/storage-port-by-url.md`): it keeps the policy
/// signed, however spaced, and no other.
#[tokio::test]
async fn a_presigned_put_lands_under_the_cache_policy_it_signs_and_no_other() {
    const SIGNED: &str = "public, max-age=31536000, immutable";
    const RESPACED: &str = "public,  max-age=31536000,   immutable";
    const UNICODE_SPACED: &str = "public,\u{a0}max-age=31536000, immutable";
    let s = storage().await;
    let http = reqwest::Client::new();
    let signed = Put::new("image/webp").with_cache_control(SIGNED);
    let sendings: [(&[&str], Result<&str, Outcome>); 7] = [
        (&[SIGNED], Ok(SIGNED)),
        (&[RESPACED], Ok(RESPACED)),
        (&["no-store"], Err(mismatch())),
        (&[SIGNED, "no-store"], Err(mismatch())),
        (
            &["public", "max-age=31536000", "immutable"],
            Err(mismatch()),
        ),
        (&[], Err(mismatch())),
        (&[UNICODE_SPACED], Err(invalid())),
    ];
    for (lines, recorded) in sendings {
        let key = unique("policy.webp");
        let _deleting = deleting(&key);
        let mut put = s
            .presign_put(&key, &signed, Duration::from_secs(300))
            .await
            .expect("presign_put");
        put.headers.retain(|(name, _)| name != "cache-control");
        let upload = lines.iter().fold(sent(&http, &put), |upload, line| {
            upload.header("cache-control", line.as_bytes())
        });
        let (status, code) = answered(upload).await;
        let stored = s.head(&key).await.expect("head");
        match recorded {
            Ok(policy) => {
                assert_eq!((status, code), (StatusCode::OK, None), "{lines:?}");
                let stored = stored.expect("the upload landed");
                assert_eq!(stored.cache_control.as_deref(), Some(policy), "{lines:?}");
            }
            Err(refusal) => {
                assert_eq!((status, code), (refusal.status, refusal.code), "{lines:?}");
                assert_eq!(stored, None, "{lines:?}");
            }
        }
    }
}

#[tokio::test]
async fn put_stream_uploads_in_parts_and_keeps_the_content_type() {
    let s = storage().await;
    let http = reqwest::Client::new();

    let key = unique("stream.mp3");
    let _deleting = deleting(&key);
    // Past the 5 MiB part size, so the upload ships two parts.
    let chunk_size = 256 * 1024;
    let chunks: Vec<Vec<u8>> = (0..24u8)
        .map(|n| vec![n.wrapping_mul(7).wrapping_add(1); chunk_size])
        .collect();
    let expected: Vec<u8> = chunks.iter().flatten().copied().collect();
    assert!(expected.len() > 5 * 1024 * 1024, "payload spans two parts");

    let source = futures_util::stream::iter(
        chunks
            .into_iter()
            .map(|chunk| Ok(bytes::Bytes::from(chunk))),
    );
    s.put_stream(&key, &Put::new("audio/mpeg"), source)
        .await
        .expect("put_stream");
    eprintln!("put_stream     {} -> {} bytes", key, expected.len());

    let got = s.get_bytes(&key).await.expect("get_bytes after put_stream");
    assert_eq!(got.len(), expected.len(), "streamed upload size mismatch");
    assert!(got.as_ref() == expected, "streamed upload bytes mismatch");

    let info = s.head(&key).await.expect("head").expect("object present");
    assert_eq!(info.byte_size, expected.len() as u64, "head size mismatch");
    assert_eq!(info.content_type.as_deref(), Some("audio/mpeg"));

    let get = s
        .presign_get(&key, Duration::from_secs(300))
        .await
        .expect("presign_get");
    let served = sent(&http, &get).send().await.expect("GET send");
    assert!(
        served.status().is_success(),
        "GET failed: {}",
        served.status()
    );
    let content_type = served
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(content_type, "audio/mpeg", "content type did not survive");
    eprintln!("GET(presigned) {key} -> {content_type}");

    let empty_key = unique("stream-empty.mp3");
    let _deleting_empty = deleting(&empty_key);
    s.put_stream(
        &empty_key,
        &Put::new("audio/mpeg"),
        futures_util::stream::empty(),
    )
    .await
    .expect("put_stream of an empty source");
    let empty = s
        .head(&empty_key)
        .await
        .expect("head")
        .expect("empty object present");
    assert_eq!(empty.byte_size, 0, "an empty stream stores zero bytes");
    eprintln!("put_stream     {empty_key} -> 0 bytes");
}

/// What the store itself answers for a key holding nothing, whichever call reads
/// it, and no failure quotes the key.
#[tokio::test]
async fn a_download_of_no_object_answers_not_found_quoting_no_key() {
    let s = storage().await;
    let key = unique("zzqx-absent.mp3");

    let missing = s.get_bytes(&key).await.expect_err("no object there");
    assert!(
        matches!(missing, StorageError::NotFound { .. }),
        "{missing}"
    );
    let printed = nest_rs_testing::printed(&missing);
    assert!(!printed.contains("zzqx"), "{printed}");

    let Err(missing) = s.get_stream(&key).await else {
        panic!("no object there")
    };
    assert!(
        matches!(missing, StorageError::NotFound { .. }),
        "{missing}"
    );
}

#[tokio::test]
async fn a_failing_source_surfaces_its_own_error_and_leaves_no_object_or_parts_behind() {
    let s = storage().await;

    let prefix = unique("aborted");
    let key = format!("{prefix}/interrupted.mp3");
    let _deleting = deleting(&key);

    const SOURCE_FAILURE: &str = "the reader went away mid-upload";
    let chunk = vec![7u8; 512 * 1024];
    // Past one part, so the abort has parts to discard.
    let full_parts = MULTIPART_PART_SIZE / chunk.len() + 2;
    let source = futures_util::stream::iter(
        (0..full_parts).map(move |_| Ok(bytes::Bytes::from(chunk.clone()))),
    )
    .chain(futures_util::stream::once(async {
        Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            SOURCE_FAILURE,
        ))
    }));

    let logs = nest_rs_testing::LogCapture::install();
    let err = s
        .put_stream(&key, &Put::new("audio/mpeg"), source)
        .await
        .expect_err("a source that fails mid-upload cannot report success");
    match &err {
        StorageError::PutSource(source) => {
            assert_eq!(source.kind(), std::io::ErrorKind::BrokenPipe);
            assert!(
                source.to_string().contains(SOURCE_FAILURE),
                "the source's error is handed back verbatim: {source}",
            );
        }
        other => panic!("expected PutSource, got {other:?}"),
    }

    assert!(
        s.head(&key).await.expect("head").is_none(),
        "an interrupted upload must not materialize an object",
    );
    let mut listing = std::pin::pin!(s.list(&prefix));
    assert!(
        listing.next().await.is_none(),
        "and nothing is listed under {prefix}",
    );

    logs.expect_one(TARGET, DISCARDED);
    logs.expect_none(TARGET, DANGLING);
    eprintln!("put_stream(failing source) {key} -> {err}, parts discarded");
}

#[tokio::test]
async fn a_successful_streamed_upload_discards_nothing() {
    let s = storage().await;

    let key = unique("completed.mp3");
    let _deleting = deleting(&key);
    let chunk = vec![3u8; 512 * 1024];
    let full_parts = MULTIPART_PART_SIZE / chunk.len() + 2;
    let expected = chunk.len() * full_parts;
    let source = futures_util::stream::iter(
        (0..full_parts).map(move |_| Ok(bytes::Bytes::from(chunk.clone()))),
    );

    let logs = nest_rs_testing::LogCapture::install();
    s.put_stream(&key, &Put::new("audio/mpeg"), source)
        .await
        .expect("put_stream");

    let info = s.head(&key).await.expect("head").expect("object present");
    assert_eq!(info.byte_size, expected as u64);
    logs.expect_none(TARGET, DISCARDED);
    logs.expect_none(TARGET, DANGLING);
}

#[tokio::test]
async fn list_streams_exactly_the_objects_under_a_prefix() {
    let s = storage().await;

    let prefix = unique("listing");
    let inside = [
        (format!("{prefix}/a.txt"), vec![1u8, 2, 3]),
        (format!("{prefix}/nested/b.bin"), vec![4u8; 7]),
    ];
    // Shares the prefix's characters but not its path segments.
    let outside = format!("{prefix}-other/c.txt");
    let _deleting = deleting_each([&inside[0].0, &inside[1].0, &outside]);
    for (key, body) in &inside {
        s.put_bytes(key, body.clone(), &Put::new("application/octet-stream"))
            .await
            .expect("put_bytes");
    }
    s.put_bytes(&outside, vec![9u8], &Put::new("application/octet-stream"))
        .await
        .expect("put_bytes outside");

    let mut entries = Vec::new();
    let mut listing = std::pin::pin!(s.list(&prefix));
    while let Some(entry) = listing.next().await {
        entries.push(entry.expect("list entry"));
    }
    entries.sort_by(|a, b| a.key.cmp(&b.key));

    let listed: Vec<(String, u64)> = entries
        .iter()
        .map(|e| (e.key.clone(), e.byte_size))
        .collect();
    let expected: Vec<(String, u64)> = inside
        .iter()
        .map(|(key, body)| (key.clone(), body.len() as u64))
        .collect();
    assert_eq!(listed, expected, "listing does not match what was written");
    for entry in &entries {
        assert!(
            entry.last_modified > UNIX_EPOCH,
            "{} carries no timestamp",
            entry.key
        );
    }
    eprintln!("list           {prefix} -> {listed:?}");

    for (key, _) in &inside {
        s.delete(key).await.expect("delete");
    }
    s.delete(&outside).await.expect("delete outside");

    let mut swept = std::pin::pin!(s.list(&prefix));
    assert!(swept.next().await.is_none(), "prefix is empty after delete");
}

#[tokio::test]
async fn a_cancelled_upload_discards_its_parts_instead_of_leaving_them_billed() {
    let s = storage().await;

    let prefix = unique("cancelled");
    let key = format!("{prefix}/interrupted.mp3");
    let _deleting = deleting(&key);

    // Past one part, then stall forever: a client that stopped sending.
    let chunk = vec![7u8; 512 * 1024];
    let full_parts = MULTIPART_PART_SIZE / chunk.len() + 2;
    let source = futures_util::stream::iter(
        (0..full_parts).map(move |_| Ok(bytes::Bytes::from(chunk.clone()))),
    )
    .chain(futures_util::stream::once(async {
        std::future::pending::<()>().await;
        unreachable!("the stall is the point")
    }));

    let logs = nest_rs_testing::LogCapture::install();
    // Dropped where it stands, as a request timeout drops it.
    let cancelled = tokio::time::timeout(
        std::time::Duration::from_millis(1500),
        s.put_stream(&key, &Put::new("audio/mpeg"), source),
    )
    .await;
    assert!(cancelled.is_err(), "the upload is cancelled, not completed");

    // The abort runs on a detached task: wait for its outcome, within the budget
    // that bounds it.
    nest_rs_testing::wait_until(config().operation_timeout + Duration::from_secs(1), || {
        !logs.find(TARGET, DISCARDED).is_empty() || !logs.find(TARGET, DANGLING).is_empty()
    })
    .await;

    logs.expect_one(TARGET, CANCELLED);
    logs.expect_one(TARGET, DISCARDED);
    logs.expect_none(TARGET, DANGLING);

    assert!(
        s.head(&key).await.expect("head").is_none(),
        "a cancelled upload materializes no object",
    );
    eprintln!("put_stream(cancelled) {key} -> parts discarded");
}

#[tokio::test]
async fn an_upload_moving_slower_than_the_read_bound_completes() {
    let direct = storage().await;
    let key = unique("paced.bin");
    let _deleting = deleting(&key);
    let body = Vec::from_fn(1024 * 1024, |i| (i % 251) as u8);
    // 16 KiB every 10 ms: the megabyte takes well over three read bounds.
    let (proxy, _) = proxy(|_| Carry {
        request_pace: Some(16 * 1024),
        ..Carry::default()
    })
    .await;
    let paced = proxied(
        proxy,
        StorageConfig {
            read_timeout: Duration::from_millis(200),
            ..config()
        },
    )
    .await;

    paced
        .put_bytes(&key, body.clone(), &Put::new("application/octet-stream"))
        .await
        .expect("an upload that moves is not cut by the read bound");
    let stored = direct.get_bytes(&key).await.expect("get_bytes");
    assert_eq!(stored.as_ref(), body.as_slice(), "the object is the body");
}

/// A signed request sent inside a unit of work carries the unit's
/// `traceparent` beside the headers SigV4 signed, and the store answers it as
/// it answers any other.
#[tokio::test]
async fn a_signed_request_inside_a_unit_carries_its_trace_and_is_answered() {
    let s = storage().await;
    let key = unique("traced.txt");
    let _deleting = deleting(&key);

    let (put, read, deleted) =
        nest_rs_core::with_request_scope(None, nest_rs_core::Correlation::minted(None), async {
            let put = s
                .put_bytes(&key, b"traced".to_vec(), &Put::new("text/plain"))
                .await;
            let read = s.get_bytes(&key).await;
            (put, read, s.delete(&key).await)
        })
        .await;

    put.expect("the traced put lands");
    assert_eq!(&read.expect("the traced get answers")[..], b"traced");
    deleted.expect("the traced delete");
}
