//! Acknowledge a TLS server's session tickets at once.
//!
//! A server without `TCP_NODELAY` sends its tickets and then holds its HTTP/2
//! SETTINGS until they are acknowledged. The client has just sent its own
//! preface, so the kernel delays that ACK for 40 ms, and the connection waits.

use std::io::{self, IoSlice};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

/// Empty reads that ask for an ACK. The kernel returns to delayed ACKs by
/// itself, and the tickets can arrive before or after the first of them.
const ATTEMPTS: u8 = 4;

pub(crate) struct QuickAck {
    tls: TlsStream<TcpStream>,
    left: u8,
}

impl QuickAck {
    pub(crate) const fn new(tls: TlsStream<TcpStream>) -> Self {
        let left = if cfg!(target_os = "linux") {
            ATTEMPTS
        } else {
            0
        };
        Self { tls, left }
    }
}

impl AsyncRead for QuickAck {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let read = Pin::new(&mut self.tls).poll_read(cx, buf);
        if self.left > 0 && read.is_pending() {
            self.left -= 1;
            #[cfg(target_os = "linux")]
            socket2::SockRef::from(self.tls.get_ref().0)
                .set_tcp_quickack(true)
                .ok();
        }
        read
    }
}

impl AsyncWrite for QuickAck {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.tls).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.tls).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.tls.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tls).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tls).poll_shutdown(cx)
    }
}
