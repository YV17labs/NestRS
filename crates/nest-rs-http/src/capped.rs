//! [`Capped`]: the one wrapper the edge puts around every request body that is
//! not empty, so whoever reads it — an extractor, a guard, a global pipe, a
//! self-mount — reads it under the transport's cap and its gap bound, after
//! routing and the guards rather than at the edge.

use std::io;
use std::mem;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body::{Frame, SizeHint};

use crate::body::Body;
use crate::error::BodyError;
use crate::stall::Stall;

tokio::task_local! {
    /// How far past its cap the body may be read by whoever polls it now: the
    /// bytes of the file an upload declares, and never another reader's.
    pub(crate) static RAISE: usize;
}

/// Where a read through [`Capped`] stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Overrun {
    /// More bytes arrived than the cap, in bytes.
    Cap(usize),
    /// No frame arrived within the gap bound.
    Gap(Duration),
}

impl Overrun {
    /// The error this stop is, as the edge answers it.
    pub(crate) fn error(self) -> BodyError {
        match self {
            Self::Cap(limit) => BodyError::TooLarge { limit },
            Self::Gap(after) => BodyError::Stalled { after },
        }
    }

    /// The error the reader's poll fails with.
    fn io(self) -> io::Error {
        let kind = match self {
            Self::Cap(_) => io::ErrorKind::Other,
            Self::Gap(_) => io::ErrorKind::TimedOut,
        };
        io::Error::new(kind, self.error())
    }
}

/// Where a [`Capped`] body stopped, set once by the body and read by the edge
/// once the inner tree has returned: the edge answers it whatever the reader
/// made of the failed read.
pub(crate) type Verdict = Arc<OnceLock<Overrun>>;

/// A request body counted against the cap where its declared length cannot be
/// trusted, and failed when no frame arrives within the gap bound once a
/// reader waits on one.
pub(crate) struct Capped {
    inner: Body,
    /// `None` where hyper's length decoder already holds the body to a declared
    /// length under the cap.
    limit: Option<usize>,
    seen: usize,
    /// What a frame holds past the bound, handed over if a [`RAISE`] lets it.
    held: Bytes,
    /// The wait for the next frame, from the first `Pending` after the last.
    gap: Stall,
    verdict: Verdict,
}

impl Capped {
    /// `body`, counted against `limit` when one is given, its gaps bounded by
    /// `gap`; where it stops is told to `verdict`.
    pub(crate) fn new(body: Body, limit: Option<usize>, gap: Duration, verdict: Verdict) -> Self {
        Self {
            inner: body,
            limit,
            seen: 0,
            held: Bytes::new(),
            gap: Stall::new(gap),
            verdict,
        }
    }

    /// Record `overrun` for the edge, and fail the read with it.
    fn stop(&self, overrun: Overrun) -> io::Error {
        self.verdict.get_or_init(|| overrun);
        overrun.io()
    }
}

impl http_body::Body for Capped {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        let this = self.get_mut();
        // A stopped body ends: a reader that polls on past the error must not
        // spin on it, and what it made of the rest, the edge's answer overrides.
        if this.verdict.get().is_some() {
            return Poll::Ready(None);
        }
        let polled = match mem::take(&mut this.held) {
            held if held.is_empty() => Pin::new(&mut this.inner).poll_frame(cx),
            held => Poll::Ready(Some(Ok(Frame::data(held)))),
        };
        match polled {
            Poll::Ready(Some(Ok(mut frame))) => {
                this.gap.clear();
                if let (Some(limit), Some(data)) = (this.limit, frame.data_mut()) {
                    this.seen = this.seen.saturating_add(data.len());
                    if this.seen > limit {
                        let bound = limit.saturating_add(RAISE.try_with(|by| *by).unwrap_or(0));
                        let past = this.seen.saturating_sub(bound);
                        if past >= data.len() {
                            return Poll::Ready(Some(Err(this.stop(Overrun::Cap(bound)))));
                        }
                        this.held = data.split_off(data.len() - past);
                        this.seen -= past;
                    }
                }
                Poll::Ready(Some(Ok(frame)))
            }
            // Held as the cap's and the gap's failures are, which tells this body's
            // from any other a handler reads (`crate::error::body_refusal`).
            Poll::Ready(Some(Err(failed))) => Poll::Ready(Some(Err(io::Error::new(
                failed.kind(),
                BodyError::Io(failed),
            )))),
            Poll::Pending => this
                .gap
                .poll_elapsed(cx)
                .map(|()| Some(Err(this.stop(Overrun::Gap(this.gap.bound()))))),
            Poll::Ready(None) => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.verdict.get().is_some() || (self.held.is_empty() && self.inner.is_end_stream())
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use futures_util::StreamExt;
    use http_body::Body as _;
    use http_body_util::{BodyExt, StreamBody};

    use super::*;

    /// A body whose frames are each `Some(bytes)`, or `None` for a poll that
    /// finds nothing and wakes its reader at once.
    fn scripted(frames: impl IntoIterator<Item = Option<&'static [u8]>>) -> Body {
        let mut frames: VecDeque<_> = frames.into_iter().collect();
        Body::new(StreamBody::new(futures_util::stream::poll_fn(
            move |cx| match frames.pop_front() {
                Some(Some(bytes)) => Poll::Ready(Some(Ok::<_, io::Error>(Frame::data(
                    Bytes::from_static(bytes),
                )))),
                Some(None) => {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
                None => Poll::Ready(None),
            },
        )))
    }

    fn full(bytes: &'static [u8]) -> Body {
        Body::from_bytes(Bytes::from_static(bytes))
    }

    /// Every frame of `body`, or the error that ended it.
    async fn read(mut body: Capped) -> (Capped, Result<Vec<u8>, io::Error>) {
        let mut read = Vec::new();
        while let Some(frame) = body.frame().await {
            match frame {
                Ok(frame) => {
                    if let Some(data) = frame.data_ref() {
                        read.extend_from_slice(data);
                    }
                }
                Err(error) => return (body, Err(error)),
            }
        }
        (body, Ok(read))
    }

    #[tokio::test]
    async fn the_gap_timer_arms_only_on_pending() {
        let (ready, read_whole) = read(Capped::new(
            full(b"all there"),
            None,
            Duration::from_secs(30),
            Verdict::default(),
        ))
        .await;
        assert_eq!(read_whole.expect("read"), b"all there");
        assert!(
            !ready.gap.has_timer(),
            "a body that never pends allocates no timer"
        );

        let (pended, read_whole) = read(Capped::new(
            scripted([Some(&b"a"[..]), None, Some(&b"b"[..])]),
            None,
            Duration::from_secs(30),
            Verdict::default(),
        ))
        .await;
        assert_eq!(read_whole.expect("read"), b"ab");
        assert!(pended.gap.has_timer(), "a pending read arms the timer");
        assert!(
            !pended.gap.is_waiting(),
            "the frame after the wait clears it"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_body_with_no_frame_within_the_gap_fails_its_read_timed_out() {
        let verdict = Verdict::default();
        let body = Body::new(StreamBody::new(
            futures_util::stream::iter([Ok::<_, io::Error>(Frame::data(Bytes::from_static(
                b"part",
            )))])
            .chain(futures_util::stream::pending()),
        ));
        let gap = Duration::from_secs(30);
        let (_, read_whole) = read(Capped::new(body, None, gap, Arc::clone(&verdict))).await;

        let error = read_whole.expect_err("the body stalled");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(matches!(
            error.get_ref().and_then(|e| e.downcast_ref::<BodyError>()),
            Some(BodyError::Stalled { after }) if *after == gap
        ));
        assert_eq!(verdict.get(), Some(&Overrun::Gap(gap)));
    }

    #[tokio::test(start_paused = true)]
    async fn each_frame_restarts_the_gap() {
        let body = Body::new(StreamBody::new(futures_util::stream::iter(0..4).then(
            |_| async {
                tokio::time::sleep(Duration::from_secs(20)).await;
                Ok::<_, io::Error>(Frame::data(Bytes::from_static(b"x")))
            },
        )));
        let (_, read_whole) = read(Capped::new(
            body,
            None,
            Duration::from_secs(30),
            Verdict::default(),
        ))
        .await;
        assert_eq!(
            read_whole.expect("a body slower in all than one gap, never stalled"),
            b"xxxx"
        );
    }

    #[tokio::test]
    async fn past_the_cap_the_read_fails_then_ends() {
        let verdict = Verdict::default();
        let mut body = Capped::new(
            scripted([Some(&b"1234"[..]), Some(&b"5678"[..]), Some(&b"9"[..])]),
            Some(8),
            Duration::from_secs(30),
            Arc::clone(&verdict),
        );
        assert!(body.frame().await.is_some_and(|f| f.is_ok()));
        assert!(
            body.frame().await.is_some_and(|f| f.is_ok()),
            "8 bytes is the cap, not past it"
        );
        let error = body
            .frame()
            .await
            .expect("a frame")
            .expect_err("the ninth byte is past the cap");
        assert!(matches!(
            error.get_ref().and_then(|e| e.downcast_ref::<BodyError>()),
            Some(BodyError::TooLarge { limit: 8 })
        ));
        assert_eq!(verdict.get(), Some(&Overrun::Cap(8)));
        assert!(
            body.frame().await.is_none(),
            "a read after the stop ends rather than going on or failing for ever"
        );
        assert!(body.is_end_stream());
    }

    #[tokio::test]
    async fn an_uncounted_body_is_left_to_its_length_and_keeps_its_size() {
        let body = Capped::new(
            full(b"0123456789"),
            None,
            Duration::from_secs(30),
            Verdict::default(),
        );
        assert_eq!(
            body.size_hint().exact(),
            Some(10),
            "a declared length survives the wrap"
        );
        let (_, read_whole) = read(body).await;
        assert_eq!(read_whole.expect("no cap counted").len(), 10);
    }
}
