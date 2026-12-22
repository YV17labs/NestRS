use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use lettre::transport::smtp::client::AsyncTokioStream;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

/// The connection lettre speaks on: opened, and encrypted where its server says
/// so, before lettre is handed it.
///
/// Its end is an error, never an empty read: nothing asks for bytes but a reply's
/// reader, and lettre says a closed connection as an answer it could not read.
pub(super) struct SmtpStream {
    /// Read before what the server sends.
    replayed: &'static [u8],
    connection: Connection,
}

enum Connection {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl SmtpStream {
    pub(super) const fn plain(connection: TcpStream) -> Self {
        Self {
            replayed: b"",
            connection: Connection::Plain(connection),
        }
    }

    pub(super) fn tls(connection: TlsStream<TcpStream>) -> Self {
        Self {
            replayed: b"",
            connection: Connection::Tls(Box::new(connection)),
        }
    }

    /// The same connection, `greeting` read on it first: a server greets once, in
    /// clear, and lettre reads a greeting on the connection it is handed.
    pub(super) fn replaying(self, greeting: &'static [u8]) -> Self {
        Self {
            replayed: greeting,
            ..self
        }
    }
}

/// Says nothing of what crossed it: lettre holds the stream it is handed by its
/// `Debug`.
impl fmt::Debug for SmtpStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpStream").finish_non_exhaustive()
    }
}

impl AsyncRead for SmtpStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if !self.replayed.is_empty() {
            let (now, later) = self
                .replayed
                .split_at(self.replayed.len().min(buf.remaining()));
            buf.put_slice(now);
            self.replayed = later;
            return Poll::Ready(Ok(()));
        }
        let before = buf.filled().len();
        ready!(match &mut self.connection {
            Connection::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Connection::Tls(stream) => Pin::new(stream).poll_read(cx, buf),
        })?;
        if buf.filled().len() == before && buf.remaining() > 0 {
            return Poll::Ready(Err(io::ErrorKind::UnexpectedEof.into()));
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for SmtpStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut self.connection {
            Connection::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Connection::Tls(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.connection {
            Connection::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Connection::Tls(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.connection {
            Connection::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Connection::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

impl AsyncTokioStream for SmtpStream {
    fn peer_addr(&self) -> io::Result<SocketAddr> {
        match &self.connection {
            Connection::Plain(stream) => stream.peer_addr(),
            Connection::Tls(stream) => stream.get_ref().0.peer_addr(),
        }
    }
}
