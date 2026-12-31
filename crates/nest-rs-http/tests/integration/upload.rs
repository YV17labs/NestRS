//! `src/uploaded_file.rs`: an `#[upload]` through a mounted route, its texts held
//! to their rules, then its file to its size and its types, past a cap no other
//! body passes.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use futures_util::{StreamExt, stream};
use nest_rs_core::{input, module};
use nest_rs_http::{
    Body, HttpConfig, Json, Multipart, Opaque, Result, StatusCode, UploadedFile, controller,
    header, routes, upload,
};
use nest_rs_pipes::Trim;
use nest_rs_testing::{TestClient, TestForm, TestFormField, TestRequestBuilder};

const CAP: usize = 4096;
/// Past what the parser reads ahead, so a raise that stops short is seen.
const MAX: usize = 512 * 1024;
const PNG: &[u8] = b"\x89PNG\r\n\x1A\n";
/// What no answer may quote.
const MARKED: &str = "zzqx-marked";

/// The files handed to a handler.
static HANDLED: AtomicUsize = AtomicUsize::new(0);

#[upload]
struct CoverDto {
    #[pipe(Trim)]
    #[validate(length(min = 1))]
    title: String,
    stars: Option<u8>,
    #[file(max_bytes = MAX, accept = ["image/png"])]
    file: UploadedFile,
}

#[upload]
struct MaybeCoverDto {
    #[serde(rename = "coverTitle")]
    title: String,
    #[file(max_bytes = 16, accept = ["image/png"])]
    file: Option<UploadedFile>,
}

#[input]
struct TitleDto {
    title: String,
}

async fn stored(mut file: UploadedFile) -> Result<Vec<u8>> {
    HANDLED.fetch_add(1, Ordering::SeqCst);
    let mut stored = Vec::new();
    while let Some(chunk) = file.next().await {
        stored.extend_from_slice(&chunk.opaque()?);
    }
    Ok(stored)
}

#[controller(path = "/covers")]
#[derive(Default)]
struct CoversController;

#[routes]
impl CoversController {
    #[post("/")]
    #[public]
    async fn create(&self, cover: CoverDto) -> Result<String> {
        let (title, stars) = (cover.title, cover.stars);
        let read = (cover.file.content_type(), cover.file.file_name().is_some());
        let len = stored(cover.file).await?.len();
        Ok(format!("{title} {stars:?} {read:?} {len}"))
    }

    #[post("/echo")]
    #[public]
    async fn echo(&self, cover: CoverDto) -> Result<Vec<u8>> {
        stored(cover.file).await
    }

    #[post("/maybe")]
    #[public]
    async fn maybe(&self, cover: MaybeCoverDto) -> String {
        format!("{} {}", cover.title, cover.file.is_some())
    }

    #[post("/result")]
    #[public]
    async fn result(&self, cover: Result<CoverDto>) -> String {
        match cover {
            Ok(cover) => cover.title,
            Err(refused) => format!("refused with {}", refused.status()),
        }
    }

    #[post("/title")]
    #[public]
    async fn title(&self, body: Json<TitleDto>) -> String {
        body.into_inner().title
    }

    #[post("/by-hand")]
    #[public]
    async fn by_hand(&self, mut form: Multipart) -> Result<String> {
        let mut read = 0;
        while let Some(field) = form.next_field().await? {
            read += field.bytes().await?.len();
        }
        Ok(read.to_string())
    }
}

#[module(providers = [CoversController])]
struct CoversModule;

async fn covers() -> TestClient {
    covers_under(CAP).await
}

async fn covers_under(max_body_bytes: usize) -> TestClient {
    crate::boot_on::<CoversModule>(HttpConfig {
        max_body_bytes,
        compression: true,
        ..HttpConfig::default()
    })
    .await
}

fn png(len: usize) -> Vec<u8> {
    let mut png = PNG.to_vec();
    png.extend((PNG.len()..len).map(|at| (at % 251) as u8));
    png
}

fn cover(file: impl Into<Vec<u8>>) -> TestForm {
    TestForm::new().text("title", "Ada").bytes("file", file)
}

/// A form's bytes, arriving `frame` at a time under no declared length.
fn framed(form: impl Into<Bytes>, frame: usize) -> Body {
    let form = form.into();
    let frames: Vec<_> = form
        .chunks(frame)
        .map(|frame| Ok::<_, io::Error>(Bytes::copy_from_slice(frame)))
        .collect();
    Body::from_stream(stream::iter(frames))
}

/// `title`, then a `file` of `bytes`, the boundary being `x`; no closing one.
fn raw(bytes: &[u8]) -> Vec<u8> {
    [
        b"--x\r\ncontent-disposition: form-data; name=\"title\"\r\n\r\nAda\r\n".as_slice(),
        b"--x\r\ncontent-disposition: form-data; name=\"file\"; filename=\"a\"\r\n\r\n",
        bytes,
    ]
    .concat()
}

/// [`raw`], ended.
fn closed(bytes: &[u8]) -> Vec<u8> {
    [&raw(bytes)[..], b"\r\n--x--\r\n"].concat()
}

/// How much of `start`, then `rest` without end, is read before the `413`.
async fn read_of_an_endless(start: Vec<u8>, rest: &'static [u8]) -> usize {
    let read = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&read);
    let endless = stream::iter([Bytes::from(start)])
        .chain(stream::repeat(Bytes::from_static(rest)))
        .inspect(move |frame| {
            counted.fetch_add(frame.len(), Ordering::SeqCst);
        })
        .map(Ok::<_, io::Error>);
    let client = covers().await;
    let request = client
        .post("/covers")
        .content_type("multipart/form-data; boundary=x")
        .body(Body::from_stream(endless));
    let detail = format!("larger than {CAP} bytes");
    refuses(request, StatusCode::PAYLOAD_TOO_LARGE, &detail).await;
    read.load(Ordering::SeqCst)
}

async fn refuses(request: TestRequestBuilder<'_>, status: StatusCode, detail: &str) {
    let (answered, _, body) = crate::answered(request.send().await).await;
    assert_eq!(answered, status.as_u16(), "{body}");
    assert!(!body.contains(MARKED), "{body}");
    assert!(body.contains(detail), "{body}");
}

#[tokio::test]
async fn the_texts_are_decoded_piped_and_the_type_is_read_off_the_bytes() {
    let client = covers().await;
    let form = TestForm::new()
        .text("title", "  Ada ")
        .text("stars", "5")
        .field(
            TestFormField::bytes(PNG)
                .name("file")
                .filename("a.gif")
                .content_type("image/gif"),
        );
    let created = client.post("/covers").multipart(form).send().await;
    created
        .assert_text("Ada Some(5) (\"image/png\", true) 8")
        .await;
}

#[tokio::test]
async fn a_text_is_refused_before_the_file_is_judged() {
    let client = covers().await;
    for (title, stars, detail) in [("  ", "5", "title"), ("Ada", MARKED, "stars")] {
        let form = TestForm::new()
            .text("title", title)
            .text("stars", stars)
            .bytes("file", "<script>");
        let request = client.post("/covers").multipart(form);
        refuses(request, StatusCode::BAD_REQUEST, detail).await;
    }
}

#[tokio::test]
async fn a_page_declared_as_an_image_or_an_empty_file_is_415_and_never_reaches_the_handler() {
    let client = covers().await;
    let page = TestFormField::bytes(format!("<html>{MARKED}"))
        .name("file")
        .filename(format!("{MARKED}.png"))
        .content_type("image/png");
    let request = client
        .post("/covers")
        .multipart(TestForm::new().text("title", "Ada").field(page));
    refuses(request, StatusCode::UNSUPPORTED_MEDIA_TYPE, "image/png").await;
    let empty = TestFormField::bytes("").name("file").filename("a.png");
    let request = client
        .post("/covers")
        .multipart(TestForm::new().text("title", "Ada").field(empty));
    let detail = "the file `file` is empty";
    refuses(request, StatusCode::UNSUPPORTED_MEDIA_TYPE, detail).await;
    assert_eq!(HANDLED.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_file_of_exactly_its_size_passes_the_cap_and_one_byte_more_is_413() {
    let client = covers().await;
    let request = client.post("/covers").multipart(cover(png(MAX)));
    let (status, _, body) = crate::answered(request.send().await).await;
    assert_eq!((status, body.ends_with(&MAX.to_string())), (200, true));

    let request = client.post("/covers").multipart(cover(png(MAX + 1)));
    refuses(
        request,
        StatusCode::PAYLOAD_TOO_LARGE,
        &format!("larger than {MAX} bytes"),
    )
    .await;
}

/// Under a cap the form passes before its file starts.
#[tokio::test]
async fn a_file_arrives_whole_and_in_order_whatever_the_frames() {
    let client = covers_under(64).await;
    for len in [PNG.len(), 1445, 1446, 200_000] {
        for frame in [7, 1000, 90_000] {
            let form = closed(&png(len));
            let request = client
                .post("/covers/echo")
                .content_type("multipart/form-data; boundary=x")
                .body(framed(form, frame));
            let echoed = request.send().await.0.into_body().into_bytes().await;
            assert!(echoed.expect("a body") == png(len), "{len} by {frame}");
        }
    }
}

#[tokio::test]
async fn a_gzipped_form_is_held_to_its_size_decoded() {
    let client = covers().await;
    for (len, expected) in [(MAX, 200), (MAX + 1, 413)] {
        let form = closed(&png(len));
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&form).expect("gzip the form");
        let request = client
            .post("/covers")
            .content_type("multipart/form-data; boundary=x")
            .header(header::CONTENT_ENCODING, "gzip")
            .body(encoder.finish().expect("finish the gzip stream"));
        let (status, _, body) = crate::answered(request.send().await).await;
        assert_eq!(status, expected, "{body}");
    }
}

#[tokio::test]
async fn every_other_body_stays_under_the_cap() {
    let client = covers().await;
    let json = format!(r#"{{"title":"{}"}}"#, "x".repeat(CAP));
    let form = closed(&png(CAP));
    for (path, content_type, body) in [
        ("/covers/title", "application/json", json.into_bytes()),
        ("/covers/by-hand", "multipart/form-data; boundary=x", form),
    ] {
        let detail = format!("larger than {CAP} bytes");
        let request = || client.post(path).content_type(content_type);
        let declared = request()
            .header(header::CONTENT_LENGTH, body.len().to_string())
            .body(body.clone());
        refuses(declared, StatusCode::PAYLOAD_TOO_LARGE, &detail).await;
        let streamed = request().body(framed(body, 512));
        refuses(streamed, StatusCode::PAYLOAD_TOO_LARGE, &detail).await;
    }
}

#[tokio::test]
async fn the_texts_beside_a_file_stay_under_the_cap() {
    let client = covers().await;
    let form = TestForm::new()
        .text("title", "x".repeat(CAP))
        .bytes("file", PNG);
    refuses(
        client.post("/covers").multipart(form),
        StatusCode::PAYLOAD_TOO_LARGE,
        &format!("larger than {CAP} bytes"),
    )
    .await;
}

/// The part after the file never ends its headers. What the parser had read
/// ahead of the file's end, 64 KiB at most, is the one excess.
#[tokio::test]
async fn what_follows_a_file_is_cut_at_the_cap() {
    let start = [&raw(PNG)[..], b"\r\n--x\r\nx-filler: "].concat();
    let read = read_of_an_endless(start, &[b'a'; 512]).await;
    assert!(read < CAP + 65 * 1024, "{read} bytes read");
}

/// The parts before the file hold no text, only headers.
#[tokio::test]
async fn what_precedes_a_file_never_spends_its_size() {
    let read = read_of_an_endless(Vec::new(), b"--x\r\nx-filler: aaaaaaaa\r\n\r\n\r\n").await;
    assert!(read < CAP + 129 * 1024, "{read} bytes read");
}

#[tokio::test]
async fn a_part_after_the_file_is_400() {
    let client = covers().await;
    let first = TestForm::new().bytes("file", PNG).text("title", "Ada");
    let request = client.post("/covers").multipart(first);
    let detail = "form field `title`: missing before the file `file`, which is sent last";
    refuses(request, StatusCode::BAD_REQUEST, detail).await;
    for form in [cover(PNG).text("stars", "5"), cover(PNG).bytes("file", PNG)] {
        let request = client.post("/covers").multipart(form);
        let detail = "a part follows the file, which is the form's last";
        refuses(request, StatusCode::BAD_REQUEST, detail).await;
    }
}

#[tokio::test]
async fn a_file_under_another_name_is_400() {
    let client = covers().await;
    let other = TestFormField::bytes(PNG).name(MARKED).filename(MARKED);
    let form = TestForm::new().text("title", "Ada").field(other);
    let request = client.post("/covers").multipart(form);
    let detail = "a file the form does not take";
    refuses(request, StatusCode::BAD_REQUEST, detail).await;
}

/// No part, then what a browser sends of a file input left empty.
#[tokio::test]
async fn a_form_without_its_file_is_400_unless_the_file_is_optional() {
    let client = covers().await;
    let without = |title: &str| TestForm::new().text(title, "Ada");
    let empty = |title| without(title).field(TestFormField::bytes("").name("file").filename(""));
    for form in [without("title"), empty("title")] {
        let request = client.post("/covers").multipart(form);
        let detail = "form field `file`: missing";
        refuses(request, StatusCode::BAD_REQUEST, detail).await;
    }
    for form in [without("coverTitle"), empty("coverTitle")] {
        let request = client.post("/covers/maybe").multipart(form);
        request.send().await.assert_text("Ada false").await;
    }
}

#[tokio::test]
async fn a_handler_taking_the_result_answers_the_refusal_itself() {
    let client = covers().await;
    for (file, answer) in [
        (PNG, "Ada"),
        (b"<html>", "refused with 415 Unsupported Media Type"),
    ] {
        let request = client.post("/covers/result").multipart(cover(file));
        request.send().await.assert_text(answer).await;
    }
}

#[tokio::test]
async fn a_length_no_route_takes_is_refused_unread() {
    let client = covers().await;
    let request = client
        .post("/covers")
        .content_type("multipart/form-data; boundary=x")
        .header(header::CONTENT_LENGTH, (CAP + MAX + 1).to_string())
        .body("--x");
    let detail = format!("larger than {} bytes", CAP + MAX);
    refuses(request, StatusCode::PAYLOAD_TOO_LARGE, &detail).await;
}
