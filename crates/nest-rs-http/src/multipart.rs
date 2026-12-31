//! [`Multipart`]: a `multipart/form-data` body read part by part, each part
//! buffered or streamed as it arrives; the parser is multer's.
//!
//! The request body stays capped at [`HttpConfig.max_body_bytes`](crate::HttpConfig):
//! streaming bounds memory, not the request. A form a struct declares is an
//! [`#[upload]`](macro@crate::upload)'s, read through this one.
#![expect(
    clippy::disallowed_types,
    reason = "multer is the multipart parser this file wraps, and the one that names it"
)]

use std::borrow::Cow;
use std::fmt;
use std::future::poll_fn;
use std::io::{self, Result as IoResult};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};

use crate::body::Collected;
use crate::error::{BodyError, HttpError, MultipartError, Result};
use crate::media_type::{MediaType, Unparsed, media_type};
use crate::request::{FromRequest, Request, RequestBody};

/// How many of the body's bytes the parser takes at once, past the frame
/// reaching it.
pub(crate) const READ_AHEAD: usize = 64 * 1024;

/// How far the parser may read the body, shared by the body it reads
/// ([`Metered`]) and whoever polls it.
///
/// multer takes every frame that is ready each time it is polled, whatever it
/// already holds, so a client sending faster than a part is read would have it
/// hold the whole body.
#[derive(Clone, Default)]
struct Room(Arc<Allowance>);

#[derive(Default)]
struct Allowance {
    /// How many bytes the parser may still take.
    left: AtomicUsize,
    /// How many it took since a part was last read.
    sought: AtomicUsize,
}

impl Room {
    /// `parser` polled on a part's bytes, which it lets go as it answers them:
    /// on what it holds, then, only if it lacks bytes, on the next
    /// [`READ_AHEAD`] of the body.
    fn reading<T>(
        &self,
        cx: &mut Context<'_>,
        mut parser: impl FnMut(&mut Context<'_>) -> Poll<T>,
    ) -> Poll<T> {
        let mut read = self.poll(cx, 0, &mut parser);
        if read.is_pending() {
            read = self.poll(cx, READ_AHEAD, &mut parser);
        }
        self.0.sought.store(0, Ordering::Relaxed);
        read
    }

    /// `parser` polled for the next part, on what it holds first, then on
    /// [`READ_AHEAD`] of the body, however many polls bring them.
    ///
    /// Until it finds one it keeps all it read, and searches it whole at each
    /// poll, so a body where that many hold none is refused.
    fn seeking<T>(
        &self,
        cx: &mut Context<'_>,
        mut parser: impl FnMut(&mut Context<'_>) -> Poll<multer::Result<T>>,
    ) -> Poll<multer::Result<T>> {
        let sought = || self.0.sought.load(Ordering::Relaxed);
        if sought() == 0
            && let Poll::Ready(held) = self.poll(cx, 0, &mut parser)
        {
            return Poll::Ready(held);
        }
        let found = self.poll(cx, READ_AHEAD.saturating_sub(sought()), &mut parser);
        if found.is_pending() && sought() >= READ_AHEAD {
            let limit = READ_AHEAD as u64;
            return Poll::Ready(Err(multer::Error::StreamSizeExceeded { limit }));
        }
        found
    }

    fn poll<T>(
        &self,
        cx: &mut Context<'_>,
        ahead: usize,
        parser: &mut impl FnMut(&mut Context<'_>) -> Poll<T>,
    ) -> Poll<T> {
        self.0.left.store(ahead, Ordering::Relaxed);
        parser(cx)
    }
}

/// The body as the parser reads it: pending once the [`Room`] is spent.
struct Metered<S> {
    body: S,
    room: Room,
}

impl<S: Stream<Item = IoResult<Bytes>> + Unpin> Stream for Metered<S> {
    type Item = IoResult<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let room = self.room.0.left.load(Ordering::Relaxed);
        if room == 0 {
            return Poll::Pending;
        }
        let polled = self.body.poll_next_unpin(cx);
        // Bytes are counted, never frames: the parser searches all it holds at
        // each poll, so a pause a frame would let a client sending one byte a
        // frame spend the server's processor.
        let left = match &polled {
            Poll::Ready(Some(Ok(frame))) => {
                self.room.0.sought.fetch_add(frame.len(), Ordering::Relaxed);
                room.saturating_sub(frame.len())
            }
            Poll::Ready(_) => room,
            Poll::Pending => 0,
        };
        self.room.0.left.store(left, Ordering::Relaxed);
        if left == 0 && polled.is_ready() {
            // The parser goes back pending with no frame awaited to wake it.
            cx.waker().wake_by_ref();
        }
        polled
    }
}

/// A `multipart/form-data` body, read one part at a time as it arrives.
///
/// A request without that `Content-Type` answers `415`; a body that does not
/// parse as parts answers `400`, saying nothing of what it held.
///
/// ```
/// use nest_rs_http::{FromRequest, HeaderValue, Multipart, Request, header};
/// # #[nest_rs_core::main]
/// # async fn main() -> anyhow::Result<()> {
///
/// let form = "--x\r\ncontent-disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--x--\r\n";
/// let (request, mut body) = Request::builder()
///     .header(header::CONTENT_TYPE, HeaderValue::from_static("multipart/form-data; boundary=x"))
///     .body(form)
///     .split();
/// let mut parts = Multipart::from_request(&request, &mut body).await?;
/// let title = parts.next_field().await?.expect("one part");
/// assert_eq!(title.name(), Some("title"));
/// assert_eq!(title.text().await?, "Hello");
/// assert!(parts.next_field().await?.is_none());
/// # Ok(())
/// # }
/// ```
pub struct Multipart {
    parts: multer::Multipart<'static>,
    room: Room,
    dropped: Dropped,
}

/// Where a [`Field`] dropped before its end hands its part back, for the form to
/// read the rest off: asked for the next part instead, the parser would gather
/// what it skips as it does what it searches.
type Dropped = Arc<Mutex<Option<multer::Field<'static>>>>;

impl Multipart {
    /// The next part, or `None` past the last; a part not read whole is
    /// skipped once dropped.
    ///
    /// The parts are one body, read in its order: the next one asked for while
    /// the one before is still held is the handler's mistake, and answers the
    /// opaque `500`.
    pub async fn next_field(&mut self) -> Result<Option<Field>> {
        poll_fn(|cx| self.poll_next_part(cx))
            .await
            .map_err(malformed)
    }

    pub(crate) fn poll_next_part(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<std::result::Result<Option<Field>, multer::Error>> {
        ready!(self.poll_skipped(cx))?;
        let Self { parts, room, .. } = self;
        let part = ready!(room.seeking(cx, |cx| parts.poll_next_field(cx)))?;
        Poll::Ready(Ok(part.map(|part| Field {
            part: Some(part),
            room: self.room.clone(),
            dropped: Arc::clone(&self.dropped),
        })))
    }

    /// The rest of a part dropped before its end, read and let go.
    fn poll_skipped(&self, cx: &mut Context<'_>) -> Poll<std::result::Result<(), multer::Error>> {
        let mut dropped = self.dropped.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(part) = dropped.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let read = ready!(self.room.reading(cx, |cx| part.poll_next_unpin(cx)));
        if let Some(Ok(_)) = read {
            // Others run between two chunks of a part that may be the whole body.
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        *dropped = None;
        Poll::Ready(read.map_or(Ok(()), |last| last.map(drop)))
    }
}

impl fmt::Debug for Multipart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Multipart").finish_non_exhaustive()
    }
}

impl<'a> FromRequest<'a> for Multipart {
    async fn from_request(req: &'a Request, body: &mut RequestBody) -> Result<Self> {
        let Some(media) = req
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(media_type)
            .filter(|media| media.is_exactly("multipart", "form-data"))
        else {
            return Err(MultipartError::MediaType.into());
        };
        let boundary = boundary_of(&media).map_err(MultipartError::from)?;
        let room = Room::default();
        let metered = Metered {
            body: body.take()?.into_stream(),
            room: room.clone(),
        };
        Ok(Self {
            parts: multer::Multipart::new(metered, boundary),
            room,
            dropped: Dropped::default(),
        })
    }
}

/// Why a multipart type names no boundary its body can be read by, said by
/// kind, never by the type the client wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BoundaryRefused {
    /// Its parameters are not the list RFC 9110 §5.6.6 writes.
    Unparsed,
    /// It names no boundary.
    Missing,
    /// It names more than one, which two readers could each take otherwise
    /// (RFC 6838 §4.3).
    Repeated,
    /// Its boundary is not 1 to 70 of the characters RFC 2046 §5.1.1 allows,
    /// the last no space.
    Invalid,
}

impl BoundaryRefused {
    /// What the refusal says after the body's own sentence.
    fn said(self) -> &'static str {
        match self {
            Self::Unparsed => "its type does not parse",
            Self::Missing => "its type names no boundary",
            Self::Repeated => "its type names more than one boundary",
            Self::Invalid => "its boundary is not one RFC 2046 admits",
        }
    }
}

impl From<BoundaryRefused> for MultipartError {
    fn from(refused: BoundaryRefused) -> Self {
        Self::Malformed(refused.said().into())
    }
}

impl fmt::Display for BoundaryRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&MultipartError::from(*self), f)
    }
}

impl std::error::Error for BoundaryRefused {}

/// The boundary `content_type` names, read off the edge's own parse of the
/// type, so every multipart body the edge reads, `/graphql`'s too, admits what
/// RFC 9110 §5.6.6 does and refuses the same.
pub fn boundary(content_type: &str) -> std::result::Result<Cow<'_, str>, BoundaryRefused> {
    boundary_of(&media_type(content_type).ok_or(BoundaryRefused::Unparsed)?)
}

/// The one `boundary` parameter of `media`, as RFC 2046 §5.1.1 writes one.
fn boundary_of<'a>(media: &MediaType<'a>) -> std::result::Result<Cow<'a, str>, BoundaryRefused> {
    let mut named = None;
    for parameter in media.parameters() {
        let parameter = parameter.map_err(|Unparsed| BoundaryRefused::Unparsed)?;
        if parameter.name.eq_ignore_ascii_case("boundary")
            && named.replace(parameter.value).is_some()
        {
            return Err(BoundaryRefused::Repeated);
        }
    }
    let boundary = named.ok_or(BoundaryRefused::Missing)?;
    let admitted = (1..=70).contains(&boundary.len())
        && !boundary.ends_with(' ')
        && boundary
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(&byte));
    admitted.then_some(boundary).ok_or(BoundaryRefused::Invalid)
}

/// What the parser refused, said by kind: its own sentence names the field, the
/// header or the bytes the client sent. A body that could not be read is no
/// refusal of the parser's, and each caller hands it on first ([`body_failed`]).
fn by_kind(refused: multer::Error) -> MultipartError {
    use multer::Error as Refused;
    let said = match refused {
        // The one refusal that is the reader's, not the body's.
        Refused::LockFailure => return MultipartError::PartHeld,
        Refused::UnknownField { .. } => "a part the form does not take",
        Refused::IncompleteFieldData { .. } => "a part's data ends before its boundary",
        Refused::IncompleteHeaders => "a part's headers end before their blank line",
        Refused::ReadHeaderFailed(_) => "a part's headers do not parse",
        Refused::DecodeHeaderName { .. } => "a part's header name does not decode",
        Refused::DecodeHeaderValue { .. } => "a part's header value does not decode",
        Refused::IncompleteStream => "the body ends before its closing boundary",
        Refused::FieldSizeExceeded { .. } => "a part is larger than its limit",
        // `Room::seeking`'s own, the parser being given no limit.
        Refused::StreamSizeExceeded { .. } => "no part starts, or its headers end, within 64 KiB",
        // What is left reads a `Content-Type` or a part's JSON, neither done here.
        _ => "its parts do not parse",
    };
    MultipartError::Malformed(said.into())
}

/// The body's own read failure, as the body failed: its stream yields
/// `io::Error`s, which multer boxes.
fn body_failed(cause: Box<dyn std::error::Error + Send + Sync>) -> io::Error {
    cause
        .downcast::<io::Error>()
        .map_or_else(io::Error::other, |failed| *failed)
}

/// What the parser refused, as the extractor answers it: the body's own read
/// failure as the edge answers one, any other said by kind.
fn malformed(refused: multer::Error) -> HttpError {
    match refused {
        multer::Error::StreamReadFailed(cause) => BodyError::Io(body_failed(cause)).into(),
        refused => by_kind(refused).into(),
    }
}

/// What the parser refused, as a part's stream fails with it: the body's own
/// read failure as the body failed, any other said by kind.
pub(crate) fn unreadable(refused: multer::Error) -> io::Error {
    match refused {
        multer::Error::StreamReadFailed(cause) => body_failed(cause),
        refused => io::Error::new(io::ErrorKind::InvalidData, by_kind(refused)),
    }
}

/// One part of a [`Multipart`] body: its name, its file name and media type
/// when the client sent them, and its bytes.
pub struct Field {
    /// `None` past its end, or its failure.
    part: Option<multer::Field<'static>>,
    room: Room,
    dropped: Dropped,
}

impl Field {
    /// The part's next bytes, never an empty chunk, and `None` for good past the
    /// last or its failure: the form reads its next part once this one is let go.
    fn poll_chunk(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Bytes, multer::Error>>> {
        while let Some(part) = &mut self.part {
            match ready!(self.room.reading(cx, |cx| part.poll_next_unpin(cx))) {
                Some(Ok(chunk)) if chunk.is_empty() => {}
                Some(Ok(chunk)) => return Poll::Ready(Some(Ok(chunk))),
                last => {
                    self.part = None;
                    return Poll::Ready(last);
                }
            }
        }
        Poll::Ready(None)
    }

    /// The form field's name.
    pub fn name(&self) -> Option<&str> {
        self.part.as_ref()?.name()
    }

    /// The file name a client sent with the part, as it sent it: never a path
    /// to write to as is.
    pub fn file_name(&self) -> Option<&str> {
        self.part.as_ref()?.file_name()
    }

    /// The part's media type, its parameters dropped.
    pub fn content_type(&self) -> Option<&str> {
        let media = self.part.as_ref()?.content_type()?;
        Some(media.essence_str())
    }

    /// The whole part, buffered.
    pub async fn bytes(mut self) -> Result<Bytes> {
        let mut read = Collected::default();
        while let Some(chunk) = poll_fn(|cx| self.poll_chunk(cx)).await {
            read.push(chunk.map_err(malformed)?);
        }
        Ok(read.into_bytes())
    }

    /// The whole part, buffered, as UTF-8 text; a part that is not answers
    /// `400`.
    pub async fn text(self) -> Result<String> {
        let bytes = self.bytes().await?;
        String::from_utf8(bytes.into()).map_err(|refused| {
            let said = format!(
                "a part's text is not UTF-8 past its byte {}",
                refused.utf8_error().valid_up_to()
            );
            MultipartError::Malformed(said.into()).into()
        })
    }

    /// The part's bytes as they arrive, for a sink that consumes a stream — an
    /// object store's streamed upload — rather than a buffered part.
    ///
    /// A part the parser refuses fails the stream with an
    /// [`InvalidData`](io::ErrorKind::InvalidData) error saying it by kind, as
    /// [`bytes`](Self::bytes) would; a body that cannot be read fails it with
    /// the body's own error.
    pub fn into_byte_stream(self) -> PartStream {
        PartStream(self)
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        // One already at its end leaves in place what a later part handed back.
        if let Some(rest) = self.part.take() {
            *self.dropped.lock().unwrap_or_else(PoisonError::into_inner) = Some(rest);
        }
    }
}

impl fmt::Debug for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Field").finish_non_exhaustive()
    }
}

/// One multipart part's bytes, as they arrive: a chunk is what the transport
/// read, and the body is read no further than 64 KiB and one frame past what
/// the reader took. It ends at its first error.
pub struct PartStream(Field);

impl Stream for PartStream {
    type Item = IoResult<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let read = ready!(self.0.poll_chunk(cx));
        Poll::Ready(read.map(|chunk| chunk.map_err(unreadable)))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use futures_util::StreamExt;
    use http::{HeaderValue, StatusCode, header};

    use super::*;

    /// One `file` part holding `payload`, as a client sends it.
    fn upload(payload: &[u8]) -> (Request, RequestBody) {
        let mut form =
            b"--x\r\ncontent-disposition: form-data; name=\"file\"; filename=\"a\"\r\n\r\n"
                .to_vec();
        form.extend_from_slice(payload);
        form.extend_from_slice(b"\r\n--x--\r\n");
        Request::builder()
            .header(
                header::CONTENT_TYPE,
                HeaderValue::from_static("multipart/form-data; boundary=x"),
            )
            .body(form)
            .split()
    }

    const PART_START: &[u8] =
        b"--x\r\ncontent-disposition: form-data; name=\"file\"; filename=\"a\"\r\n\r\n";

    /// A form whose whole body is ready at once, in frames of `frame` bytes, and
    /// how many of its bytes were handed over so far.
    async fn all_ready(body: Vec<u8>, frame: usize) -> (Arc<AtomicUsize>, Multipart) {
        let handed = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&handed);
        let mut body = Bytes::from(body);
        let frames = futures_util::stream::poll_fn(move |_| {
            let next = body.split_to(frame.min(body.len()));
            count.fetch_add(next.len(), Ordering::Relaxed);
            Poll::Ready((!next.is_empty()).then_some(Ok::<_, io::Error>(next)))
        });
        let (request, mut body) = Request::builder()
            .header(
                header::CONTENT_TYPE,
                HeaderValue::from_static("multipart/form-data; boundary=x"),
            )
            .body(crate::body::Body::from_stream(frames))
            .split();
        let form = Multipart::from_request(&request, &mut body)
            .await
            .expect("a form");
        (handed, form)
    }

    /// One `file` part of `len` bytes, then the closing boundary.
    fn one_part(len: usize) -> Vec<u8> {
        [PART_START, &vec![b'a'; len], b"\r\n--x--\r\n"].concat()
    }

    #[tokio::test]
    async fn a_part_is_read_as_its_reader_asks_never_ahead_of_it() {
        const FRAME: usize = 1024;
        const LEN: usize = 512 * 1024;
        let (handed, mut form) = all_ready(one_part(LEN), FRAME).await;
        let field = form.next_field().await.expect("parts").expect("one part");
        let mut stream = field.into_byte_stream();
        let mut taken = 0;
        while let Some(chunk) = stream.next().await {
            let ahead = handed.load(Ordering::Relaxed) - taken;
            assert!(
                ahead <= READ_AHEAD + FRAME + PART_START.len(),
                "{ahead} bytes read past the {taken} its reader took"
            );
            taken += chunk.expect("a chunk").len();
        }
        assert_eq!(taken, LEN, "every byte arrives");
    }

    /// A part the parser already holds is answered without reading on, so a form
    /// of many small parts is held no further ahead than one large part.
    #[tokio::test]
    async fn small_parts_are_read_no_further_ahead_than_a_large_one() {
        const FRAME: usize = 1024;
        let part = [PART_START, b"abc\r\n"].concat();
        let body = [part.repeat(8192), b"--x--\r\n".to_vec()].concat();
        let (handed, mut form) = all_ready(body, FRAME).await;
        let mut taken = 0;
        while let Some(field) = form.next_field().await.expect("parts") {
            assert_eq!(field.bytes().await.expect("a part"), "abc");
            taken += part.len();
            let ahead = handed.load(Ordering::Relaxed).saturating_sub(taken);
            assert!(
                ahead <= READ_AHEAD + FRAME,
                "{ahead} bytes read past the {taken} its reader took"
            );
        }
        assert_eq!(taken, 8192 * part.len(), "every part arrives");
    }

    /// The bound counts bytes, never frames: a client sending one byte a frame
    /// has the parser search what it holds no more often than any other.
    #[tokio::test]
    async fn one_byte_frames_cost_no_more_polls_than_large_ones() {
        const LEN: usize = 256 * 1024;
        let (_, mut form) = all_ready(one_part(LEN), 1).await;
        let field = form.next_field().await.expect("parts").expect("one part");
        let mut stream = field.into_byte_stream();
        let (mut polls, mut taken) = (0, 0);
        while let Some(chunk) = std::future::poll_fn(|cx| {
            polls += 1;
            stream.poll_next_unpin(cx)
        })
        .await
        {
            taken += chunk.expect("a chunk").len();
        }
        assert_eq!(taken, LEN);
        assert!(polls <= 2 * (LEN / READ_AHEAD + 1), "{polls} polls");
        drop(stream);
        assert!(form.next_field().await.expect("the end").is_none());
    }

    /// RFC 2046 §5.1.1: what precedes the first boundary is ignored.
    #[tokio::test]
    async fn a_preamble_is_skipped() {
        for len in [0, 1024, READ_AHEAD - 1024] {
            let body = [&vec![b'p'; len][..], b"\r\n", &one_part(3)].concat();
            let (_, mut form) = all_ready(body, 1024).await;
            let field = form.next_field().await.expect("parts").expect("one part");
            assert_eq!(field.bytes().await.expect("a part"), "aaa");
            assert!(form.next_field().await.expect("the end").is_none());
        }
    }

    async fn next(form: &mut Multipart) -> Field {
        form.next_field().await.expect("parts").expect("a part")
    }

    /// The next part of `form`, how many polls finding it took, and the most of
    /// the body one of them read.
    async fn found(
        form: &mut Multipart,
        handed: &AtomicUsize,
    ) -> (Result<Option<Field>>, usize, usize) {
        let (mut polls, mut most) = (0, 0);
        let mut found = std::pin::pin!(form.next_field());
        let part = poll_fn(|cx| {
            let before = handed.load(Ordering::Relaxed);
            let polled = found.as_mut().poll(cx);
            polls += 1;
            most = most.max(handed.load(Ordering::Relaxed) - before);
            polled
        })
        .await;
        (part, polls, most)
    }

    /// Until it finds a part, the parser searches all it read at each poll: a
    /// client would otherwise have a body searched once for each frame of it.
    #[tokio::test]
    async fn a_body_holding_no_part_is_refused_once_64_kib_of_it_are_read() {
        const LEN: usize = 8 * 1024 * 1024;
        let endless = b"\r\n\r".repeat(LEN / 3);
        for (what, skipped, head) in [
            ("a preamble", false, &b""[..]),
            ("a part's headers", false, b"--x\r\n"),
            (
                "headers past a part never read",
                true,
                &[PART_START, b"abc\r\n--x\r\n"].concat(),
            ),
        ] {
            for frame in [1, 1024] {
                let (handed, mut form) = all_ready([head, &endless].concat(), frame).await;
                if skipped {
                    drop(next(&mut form).await);
                }
                let (refused, polls, _) = found(&mut form, &handed).await;
                let refused = refused.expect_err("no part");
                let said = nest_rs_core::error_message(&refused);
                assert!(said.ends_with("within 64 KiB"), "{what}: {said}");
                assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{what}");
                assert!(polls <= 3, "{what}: searched {polls} times");
                let read = handed.load(Ordering::Relaxed);
                assert!(read <= 3 * READ_AHEAD, "{what}: {read} bytes read");
            }
        }
    }

    /// A part dropped unread is let go as it is read, never gathered.
    #[tokio::test]
    async fn a_part_never_read_is_skipped_no_further_ahead_than_one_read() {
        const FRAME: usize = 1024;
        let large = [PART_START, &vec![b'a'; 8 * 1024 * 1024]].concat();
        let body = [PART_START, b"abc\r\n", &large, b"\r\n", &one_part(3)].concat();
        let (handed, mut form) = all_ready(body, FRAME).await;
        let mut read = next(&mut form).await.into_byte_stream();
        while let Some(chunk) = read.next().await {
            chunk.expect("a chunk");
        }
        let mut large = next(&mut form).await.into_byte_stream();
        large.next().await.expect("bytes").expect("a chunk");
        drop(large);
        // Past its end, it has nothing left to hand back.
        drop(read);
        let (part, _, most) = found(&mut form, &handed).await;
        assert!(most <= READ_AHEAD + FRAME, "{most} bytes held at once");
        let part = part.expect("parts").expect("a last part");
        assert_eq!(part.bytes().await.expect("a part"), "aaa");
    }

    /// The reader's own mistake is the server's failure, saying what to write.
    #[tokio::test]
    async fn the_next_part_asked_for_while_one_is_held_is_our_500() {
        let mut form = parts("multipart/form-data; boundary=x", FORM)
            .await
            .unwrap();
        let held = form.next_field().await.unwrap().unwrap();
        let refused = form.next_field().await.unwrap_err();
        assert_eq!(refused.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let said = nest_rs_core::error_message(&refused);
        assert!(said.contains("read it or drop it"), "{said}");
        drop(held);
        let file = form.next_field().await.unwrap().unwrap();
        assert_eq!(file.name(), Some("file"));
    }

    /// A stream read past its failure ends, so a reader that polls on never
    /// spins on it.
    #[tokio::test]
    async fn a_part_that_failed_ends_its_stream() {
        let (_, mut form) = all_ready([PART_START, b"abc"].concat(), 1024).await;
        let field = form.next_field().await.expect("parts").expect("one part");
        let mut stream = field.into_byte_stream();
        while stream.next().await.expect("its failure").is_ok() {}
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn an_empty_part_yields_no_bytes_rather_than_failing() {
        let (_, mut form) = all_ready(one_part(0), 1024).await;
        let field = form.next_field().await.expect("parts").expect("one part");
        assert!(field.into_byte_stream().next().await.is_none());
    }

    const FORM: &str = "--x\r\n\
        content-disposition: form-data; name=\"title\"\r\n\r\n\
        Hello\r\n\
        --x\r\n\
        content-disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
        content-type: text/plain\r\n\r\n\
        0123456789\r\n\
        --x--\r\n";

    async fn parts(
        content_type: &'static str,
        body: &'static str,
    ) -> Result<Multipart, crate::HttpError> {
        let (request, mut body) = crate::Request::builder()
            .header(header::CONTENT_TYPE, HeaderValue::from_static(content_type))
            .body(body)
            .split();
        Multipart::from_request(&request, &mut body).await
    }

    #[tokio::test]
    async fn each_part_reads_its_name_file_name_type_and_bytes() {
        let mut form = parts("multipart/form-data; boundary=x", FORM)
            .await
            .unwrap();

        let title = form.next_field().await.unwrap().unwrap();
        assert_eq!((title.name(), title.file_name()), (Some("title"), None));
        assert_eq!(title.text().await.unwrap(), "Hello");

        let file = form.next_field().await.unwrap().unwrap();
        assert_eq!(file.name(), Some("file"));
        assert_eq!(file.file_name(), Some("a.txt"));
        assert_eq!(file.content_type(), Some("text/plain"));
        let mut stream = file.into_byte_stream();
        let mut read = Vec::new();
        while let Some(chunk) = stream.next().await {
            read.extend_from_slice(&chunk.unwrap());
        }
        assert_eq!(read, b"0123456789");

        assert!(form.next_field().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_body_that_is_not_multipart_by_its_type_is_415_and_its_type_is_never_quoted() {
        let refused = parts("text/plain; boundary=sk_live_51", FORM)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        let body = refused
            .into_response()
            .into_body()
            .into_string()
            .await
            .unwrap();
        assert!(body.contains("multipart/form-data"), "{body}");
        assert!(!body.contains("sk_live"), "{body}");
    }

    #[tokio::test]
    async fn a_body_that_does_not_parse_as_parts_is_400_saying_nothing_of_it() {
        let mut form = parts(
            "multipart/form-data; boundary=x",
            "--x\r\ncontent-disposition: form-data; name=\"sk_live_51\"\r\n\r\nunterminated",
        )
        .await
        .unwrap();
        let refused = match form.next_field().await {
            Ok(Some(field)) => field.bytes().await.unwrap_err(),
            Ok(None) => panic!("a part was sent"),
            Err(refused) => refused,
        };
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        let body = refused
            .into_response()
            .into_body()
            .into_string()
            .await
            .unwrap();
        assert!(body.contains("the multipart body is malformed"), "{body}");
        assert!(!body.contains("sk_live"), "{body}");
    }

    /// What the parser refused is kept for the operator's line by kind: no
    /// reader of the failure — its line, a `{:?}`, a `main` — reads a name, a
    /// header or a byte the client sent.
    #[tokio::test]
    async fn no_reader_of_a_refused_body_reads_what_the_client_sent() {
        let mut form = parts(
            "multipart/form-data; boundary=x",
            "--x\r\ncontent-disposition: form-data; name=\"sk_live_51\"\r\n\r\nunterminated",
        )
        .await
        .unwrap();
        let unterminated = match form.next_field().await {
            Ok(Some(field)) => field.bytes().await.unwrap_err(),
            Ok(None) => panic!("a part was sent"),
            Err(refused) => refused,
        };
        let printed = nest_rs_testing::printed(&unterminated);
        assert!(!printed.contains("sk_live"), "{printed}");
        assert!(
            printed.contains("the multipart body is malformed"),
            "{printed}"
        );

        let mut form = parts(
            "multipart/form-data; boundary=x",
            "--x\r\ncontent-disposition: form-data; name=\"sk_live_51\"\r\n\r\nunterminated",
        )
        .await
        .unwrap();
        let field = form.next_field().await.expect("parts").expect("one part");
        let cut_short = first_failure(field.into_byte_stream()).await;
        let printed = nest_rs_testing::printed(&cut_short);
        assert!(!printed.contains("sk_live"), "{printed}");
        assert!(
            printed.contains(
                "the multipart body is malformed: a part's data ends before its boundary"
            ),
            "{printed}"
        );
        assert_eq!(cut_short.kind(), io::ErrorKind::InvalidData);

        let (request, mut body) = upload(b"sk_live_\xff");
        let mut form = Multipart::from_request(&request, &mut body)
            .await
            .expect("a form");
        let field = form.next_field().await.expect("parts").expect("one part");
        let not_text = field.text().await.expect_err("no UTF-8");
        assert_eq!(not_text.status(), StatusCode::BAD_REQUEST);
        let printed = nest_rs_testing::printed(&not_text);
        let bytes = format!("{:?}", &b"sk_live_"[..]);
        let bytes = bytes.trim_start_matches('[').trim_end_matches(']');
        assert!(!printed.contains(bytes), "{printed}");
        assert!(
            printed.contains("a part's text is not UTF-8 past its byte 8"),
            "{printed}"
        );
    }

    /// The first error `stream` yields, past whatever bytes it yields first.
    async fn first_failure(mut stream: PartStream) -> io::Error {
        while let Some(chunk) = stream.next().await {
            if let Err(failed) = chunk {
                return failed;
            }
        }
        panic!("the stream ended without failing")
    }

    /// A form whose body arrives as the sender feeds it, so a test fails it
    /// past what the parser has read.
    async fn fed() -> (
        tokio::sync::mpsc::UnboundedSender<IoResult<Bytes>>,
        Multipart,
    ) {
        let (send, sent) = tokio::sync::mpsc::unbounded_channel::<IoResult<Bytes>>();
        let sent = futures_util::stream::unfold(sent, |mut sent| async move {
            sent.recv().await.map(|chunk| (chunk, sent))
        });
        let (request, mut body) = Request::builder()
            .header(
                header::CONTENT_TYPE,
                HeaderValue::from_static("multipart/form-data; boundary=x"),
            )
            .body(crate::body::Body::from_stream(sent))
            .split();
        let form = Multipart::from_request(&request, &mut body)
            .await
            .expect("a form");
        (send, form)
    }

    const PART_HEAD: &[u8] = b"--x\r\ncontent-disposition: form-data; name=\"file\"\r\n\r\nabc";

    fn reset() -> io::Error {
        io::Error::new(io::ErrorKind::ConnectionReset, "zzqx-peer reset")
    }

    #[tokio::test]
    async fn a_part_streamed_from_a_body_that_fails_fails_as_the_body_did() {
        let (send, mut form) = fed().await;
        send.send(Ok(Bytes::from_static(PART_HEAD)))
            .expect("the body is read");
        let field = form.next_field().await.expect("parts").expect("one part");
        send.send(Err(reset())).expect("the body is read");
        let failed = first_failure(field.into_byte_stream()).await;
        assert_eq!(failed.kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(nest_rs_core::error_message(&failed), "zzqx-peer reset");
    }

    /// The status and body `refused` answers.
    async fn answered(refused: HttpError) -> (StatusCode, String) {
        let response = refused.into_response();
        let status = response.status();
        let body = response.into_body().into_string().await.unwrap();
        (status, body)
    }

    /// A body that fails under the extractor is the edge's own refusal of it,
    /// in its words: the transport's sentence stays in the chain, never in the
    /// detail.
    #[tokio::test]
    async fn a_body_that_fails_under_the_extractor_answers_as_the_edge_answers_one() {
        let expected = answered(BodyError::Io(reset()).into()).await;
        assert_eq!(expected.0, StatusCode::BAD_REQUEST);
        assert!(!expected.1.contains("zzqx"), "{}", expected.1);

        let (send, mut form) = fed().await;
        send.send(Ok(Bytes::from_static(b"--x\r\ncontent-disposition: form-")))
            .expect("the body is read");
        send.send(Err(reset())).expect("the body is read");
        let under_next_field = form.next_field().await.expect_err("the body failed");

        let (send, mut form) = fed().await;
        send.send(Ok(Bytes::from_static(PART_HEAD)))
            .expect("the body is read");
        let field = form.next_field().await.expect("parts").expect("one part");
        send.send(Err(reset())).expect("the body is read");
        let under_bytes = field.bytes().await.expect_err("the body failed");

        for refused in [under_next_field, under_bytes] {
            let Some(BodyError::Io(failed)) = refused.downcast_ref::<BodyError>() else {
                panic!("not the edge's refusal: {refused:?}");
            };
            assert_eq!(failed.kind(), io::ErrorKind::ConnectionReset);
            assert_eq!(answered(refused).await, expected);
        }
    }

    #[tokio::test]
    async fn a_type_that_does_not_parse_is_400_said_of_the_type_never_of_a_part() {
        let refused = parts("multipart/form-data; boundary=\"x", FORM)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        let body = refused
            .into_response()
            .into_body()
            .into_string()
            .await
            .unwrap();
        assert!(
            body.contains("the multipart body is malformed: its type does not parse"),
            "{body}"
        );
    }

    /// RFC 9110 §5.6.6 admits whitespace around each `;`, an empty parameter
    /// and a name in any case, and §5.6.4 a quoted-pair; RFC 2046 §5.1.1 a
    /// boundary of up to 70 of its characters, a space among them.
    #[tokio::test]
    async fn every_type_the_rfcs_admit_reads_its_boundary() {
        const SPACED: &str = "--a b\r\ncontent-disposition: form-data; name=\"title\"\r\n\r\n\
            Hello\r\n--a b--\r\n";
        const LONGEST: &str = "--0123456789012345678901234567890123456789012345678901234567890123456789\r\n\
            content-disposition: form-data; name=\"title\"\r\n\r\nHello\r\n\
            --0123456789012345678901234567890123456789012345678901234567890123456789--\r\n";
        for (content_type, body) in [
            ("multipart/form-data ; boundary=x", FORM),
            ("multipart/form-data;boundary=x", FORM),
            ("multipart/form-data;\tboundary=x", FORM),
            ("multipart/form-data\t;\tboundary=x\t", FORM),
            ("multipart/form-data; boundary=x;;", FORM),
            ("multipart/form-data;; boundary=x", FORM),
            ("multipart/form-data; boundary=x ;", FORM),
            ("multipart/form-data; BOUNDARY=x", FORM),
            ("Multipart/Form-Data; boundary=\"x\"", FORM),
            ("multipart/form-data; charset=utf-8; boundary=x", FORM),
            ("multipart/form-data; boundary=\"\\x\"", FORM),
            ("multipart/form-data; boundary=\"a b\"", SPACED),
            (
                "multipart/form-data; boundary=0123456789012345678901234567890123456789012345678901234567890123456789",
                LONGEST,
            ),
        ] {
            let mut form = parts(content_type, body)
                .await
                .unwrap_or_else(|refused| panic!("{content_type}: {refused:?}"));
            let title = form.next_field().await.unwrap().unwrap();
            assert_eq!(title.name(), Some("title"), "{content_type}");
        }
    }

    /// A type a parameter list does not parse, a boundary RFC 2046 §5.1.1 does
    /// not admit, or one named twice, which two readers could each take
    /// otherwise (RFC 6838 §4.3), is refused saying which, never the value.
    #[tokio::test]
    async fn a_boundary_the_rfcs_do_not_admit_is_400_said_by_kind() {
        for (content_type, said) in [
            ("multipart/form-data; boundary", "its type does not parse"),
            ("multipart/form-data; =x", "its type does not parse"),
            (
                "multipart/form-data; boundary=x y",
                "its type does not parse",
            ),
            (
                "multipart/form-data; boundary=\"x\" y",
                "its type does not parse",
            ),
            (
                "multipart/form-data; boundary=\"x\\",
                "its type does not parse",
            ),
            (
                "multipart/form-data; boundary=x, charset=utf-8",
                "its type does not parse",
            ),
            (
                "multipart/form-data; charset=utf-8",
                "its type names no boundary",
            ),
            ("multipart/form-data", "its type names no boundary"),
            (
                "multipart/form-data; boundary=x; Boundary=y",
                "its type names more than one boundary",
            ),
            (
                "multipart/form-data; boundary=\"\"",
                "its boundary is not one RFC 2046 admits",
            ),
            (
                "multipart/form-data; boundary=\"x \"",
                "its boundary is not one RFC 2046 admits",
            ),
            (
                "multipart/form-data; boundary=sk_live!",
                "its boundary is not one RFC 2046 admits",
            ),
            (
                "multipart/form-data; boundary=01234567890123456789012345678901234567890123456789012345678901234567890",
                "its boundary is not one RFC 2046 admits",
            ),
        ] {
            let refused = parts(content_type, FORM)
                .await
                .map(|_| ())
                .expect_err(content_type);
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{content_type}");
            let body = refused
                .into_response()
                .into_body()
                .into_string()
                .await
                .unwrap();
            assert!(
                body.contains(&format!("the multipart body is malformed: {said}")),
                "{content_type}: {body}"
            );
            assert!(!body.contains("sk_live"), "{body}");
        }
    }
}
