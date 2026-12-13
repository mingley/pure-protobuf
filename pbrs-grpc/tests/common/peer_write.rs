//! Observe complete peer frames, including writes split across polls.
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};

pub(super) struct Frame {
    pub stream: u32,
    pub kind: u8,
    pub flags: u8,
}

pub(super) struct PeerWriteWitness<F> {
    io: DuplexStream,
    pending: Vec<u8>,
    watch: Option<F>,
}

impl<F: FnMut(Frame) -> bool> PeerWriteWitness<F> {
    /// Return true from the callback to stop observing this connection.
    pub(super) fn new(io: DuplexStream, watch: Option<F>) -> Self {
        Self {
            io,
            pending: Vec::new(),
            watch,
        }
    }

    fn record(&mut self, bytes: &[u8]) {
        let Some(watch) = self.watch.as_mut() else {
            return;
        };
        self.pending.extend_from_slice(bytes);
        while let Some(&[a, b, c, kind, flags, s0, s1, s2, s3]) = self.pending.first_chunk() {
            let len = (usize::from(a) << 16) | (usize::from(b) << 8) | usize::from(c);
            if self.pending.len() < 9 + len {
                break;
            }
            let stream = u32::from_be_bytes([s0, s1, s2, s3]) & 0x7fff_ffff;
            if watch(Frame {
                stream,
                kind,
                flags,
            }) {
                self.watch = None;
                self.pending.clear();
                return;
            }
            self.pending.drain(..9 + len);
        }
        assert!(self.pending.len() < 64 * 1024, "unexpected peer frame size");
    }
}

impl<F: Unpin> AsyncRead for PeerWriteWitness<F> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<F: FnMut(Frame) -> bool + Unpin> AsyncWrite for PeerWriteWitness<F> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let result = Pin::new(&mut self.io).poll_write(cx, bytes);
        if let Poll::Ready(Ok(count)) = result {
            self.record(bytes.get(..count).expect("written prefix"));
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}
