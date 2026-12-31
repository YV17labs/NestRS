//! Every call of [`Storage`](nest_rs_storage::Storage) (`src/client.rs`) on
//! the in-process store, as an app's service makes it.

use std::time::{Duration, SystemTime};

use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use nest_rs_core::{FileDeclaration, ToProblem, Upload};
use nest_rs_storage::{Put, StorageError};

use crate::booted;

#[tokio::test]
async fn bytes_round_trip_and_an_absent_key_reads_as_none() {
    let (_app, storage) = booted().await;
    storage
        .put_bytes("covers/a.png", vec![1_u8, 2, 3], &Put::new("image/png"))
        .await
        .expect("put");
    assert_eq!(
        storage
            .get_bytes("covers/a.png")
            .await
            .expect("get")
            .as_ref(),
        [1, 2, 3]
    );
    assert_eq!(
        storage
            .head("covers/a.png")
            .await
            .expect("head")
            .map(|meta| meta.byte_size),
        Some(3)
    );
    assert!(storage.head("covers/b.png").await.expect("head").is_none());
}

#[tokio::test]
async fn head_reads_back_the_type_an_upload_stored() {
    let (_app, storage) = booted().await;
    let before = SystemTime::now();
    storage
        .put_bytes("covers/a.png", vec![1_u8, 2, 3], &Put::new("image/png"))
        .await
        .expect("put");
    storage
        .put_stream(
            "audio/a.mp3",
            &Put::new("audio/mpeg"),
            futures_util::stream::iter([Ok(Bytes::from_static(b"mp3"))]),
        )
        .await
        .expect("put_stream");

    let png = storage
        .head("covers/a.png")
        .await
        .expect("head")
        .expect("the object is stored");
    assert_eq!(png.content_type.as_deref(), Some("image/png"));
    assert_eq!(png.byte_size, 3);
    assert!(png.etag.is_some(), "{png:?}");
    assert!(
        png.last_modified >= before - Duration::from_secs(1),
        "{png:?}"
    );

    let mp3 = storage
        .head("audio/a.mp3")
        .await
        .expect("head")
        .expect("the object is stored");
    assert_eq!(mp3.content_type.as_deref(), Some("audio/mpeg"));
}

#[tokio::test]
async fn head_reads_back_the_user_metadata_an_upload_stored() {
    let (_app, storage) = booted().await;
    // An RFC 2047 encoded-word, `café`, is a value like any other: nothing decodes it.
    let put = Put::new("text/csv").with_user_metadata([
        ("Environment", "staging"),
        ("workspace-id", "ws_1"),
        ("note", "=?UTF-8?B?Y2Fmw6k=?="),
    ]);
    storage
        .put_bytes("ledgers/june.csv", b"ref,amount".to_vec(), &put)
        .await
        .expect("put_bytes");
    storage
        .put_stream(
            "ledgers/july.csv",
            &put,
            futures_util::stream::iter([Ok(Bytes::from_static(b"ref,amount"))]),
        )
        .await
        .expect("put_stream");
    for key in ["ledgers/june.csv", "ledgers/july.csv"] {
        let meta = storage
            .head(key)
            .await
            .expect("head")
            .expect("the object exists");
        assert_eq!(
            meta.user_metadata.into_iter().collect::<Vec<_>>(),
            [
                ("environment".to_owned(), "staging".to_owned()),
                ("note".to_owned(), "=?UTF-8?B?Y2Fmw6k=?=".to_owned()),
                ("workspace-id".to_owned(), "ws_1".to_owned()),
            ],
            "{key}"
        );
    }

    storage
        .put_bytes("ledgers/plain.csv", b"ref".to_vec(), &Put::new("text/csv"))
        .await
        .expect("put");
    let plain = storage.head("ledgers/plain.csv").await.expect("head");
    assert!(plain.expect("the object exists").user_metadata.is_empty());
}

#[tokio::test]
async fn head_reads_back_the_cache_policy_an_upload_stored_and_none_where_it_said_none() {
    let (_app, storage) = booted().await;
    let policy = "public, max-age=31536000, immutable";
    let put = Put::new("image/webp").with_cache_control(policy);
    storage
        .put_bytes("covers/bytes.webp", vec![1_u8], &put)
        .await
        .expect("put_bytes");
    storage
        .put_stream(
            "covers/stream.webp",
            &put,
            futures_util::stream::iter([Ok(Bytes::from_static(b"webp"))]),
        )
        .await
        .expect("put_stream");
    storage
        .put_bytes("covers/plain.webp", vec![1_u8], &Put::new("image/webp"))
        .await
        .expect("put_bytes");

    for (key, stored) in [
        ("covers/bytes.webp", Some(policy)),
        ("covers/stream.webp", Some(policy)),
        ("covers/plain.webp", None),
    ] {
        let meta = storage.head(key).await.expect("head");
        let meta = meta.expect("the object exists");
        assert_eq!(meta.cache_control.as_deref(), stored, "{key}");
        assert_eq!(meta.content_type.as_deref(), Some("image/webp"), "{key}");
    }
}

#[tokio::test]
async fn a_streamed_upload_reads_back_as_a_stream() {
    let (_app, storage) = booted().await;
    let chunks: Vec<std::io::Result<Bytes>> = vec![
        Ok(Bytes::from_static(b"stream")),
        Ok(Bytes::from_static(b"ed")),
    ];
    storage
        .put_stream(
            "audio/a.mp3",
            &Put::new("audio/mpeg"),
            futures_util::stream::iter(chunks),
        )
        .await
        .expect("put_stream");
    let read: Vec<u8> = storage
        .get_stream("audio/a.mp3")
        .await
        .expect("get_stream")
        .map_ok(|chunk| chunk.to_vec())
        .try_concat()
        .await
        .expect("the stream reads");
    assert_eq!(read, b"streamed");
}

#[tokio::test]
async fn list_matches_path_segments_and_delete_is_idempotent() {
    let (_app, storage) = booted().await;
    for key in [
        "posts/cover/a.png",
        "posts/cover/nested/b.png",
        "posts/cover-2.png",
    ] {
        storage
            .put_bytes(key, "x", &Put::new("image/png"))
            .await
            .expect("put");
    }
    let mut keys: Vec<String> = storage
        .list("posts/cover")
        .map_ok(|entry| entry.key)
        .try_collect()
        .await
        .expect("list");
    keys.sort();
    assert_eq!(keys, ["posts/cover/a.png", "posts/cover/nested/b.png"]);

    storage.delete("posts/cover/a.png").await.expect("delete");
    storage
        .delete("posts/cover/a.png")
        .await
        .expect("an absent key deletes");
    let left = storage.list("posts/cover").count().await;
    assert_eq!(left, 1);
}

#[tokio::test]
async fn presigning_answers_unsupported_naming_the_backend() {
    let (_app, storage) = booted().await;
    for signed in [
        storage
            .presign_put("a.png", &Put::new("image/png"), Duration::from_secs(60))
            .await,
        storage.presign_get("a.png", Duration::from_secs(60)).await,
    ] {
        let refused = signed.expect_err("memory signs nothing");
        assert!(
            matches!(
                refused,
                StorageError::Unsupported {
                    operation: "presign",
                    backend: "memory"
                }
            ),
            "{refused:?}"
        );
    }
}

struct Cover;

impl Upload for Cover {
    const FILE: FileDeclaration = FileDeclaration::new("file", 16, &["image/png", "image/gif"]);
}

const PNG: &[u8] = b"\x89PNG\r\n\x1A\nrest";

#[tokio::test]
async fn confirm_reads_back_the_object_its_declaration_takes_and_none_where_nothing_was_sent() {
    let (_app, storage) = booted().await;
    let absent = storage.confirm::<Cover>("a").await.expect("confirm");
    assert!(absent.is_none());

    for content_type in ["image/png", "IMAGE/PNG", "image/png ; q=1"] {
        let put = Put::new(content_type);
        storage.put_bytes("a", PNG, &put).await.expect("put");
        let stored = storage.confirm::<Cover>("a").await.expect("confirm");
        assert_eq!(stored.map(|stored| stored.byte_size), Some(12));
    }
}

/// The size, then the bytes, then the type it is stored under, which is the one
/// it is served under.
#[tokio::test]
async fn confirm_refuses_what_its_declaration_does_not_take_and_leaves_it_stored() {
    let (_app, storage) = booted().await;
    let page = b"<script>zzqx".as_slice();
    let large = [page, &[b' '; 5]].concat();
    for (bytes, content_type, status) in [
        (&large[..], "image/png", 413),
        (page, "image/png", 415),
        (b"", "image/png", 415),
        (PNG, "image/gif", 415),
        (PNG, "text/html", 415),
    ] {
        let put = Put::new(content_type);
        let empty = bytes.is_empty();
        let bytes = bytes.to_vec();
        storage.put_bytes("zzqx", bytes, &put).await.expect("put");
        let refused = storage.confirm::<Cover>("zzqx").await;
        let refused = refused.expect_err("the declaration takes none of these");
        let printed = nest_rs_testing::printed(&refused);
        assert!(!printed.contains("zzqx"), "{printed}");
        let problem = refused.to_problem().expect("the client's own to read");
        assert_eq!(problem.status(), status, "{content_type}: {printed}");
        assert_eq!(printed.contains("is empty"), empty, "{printed}");
        assert!(storage.head("zzqx").await.expect("head").is_some());
    }
}
