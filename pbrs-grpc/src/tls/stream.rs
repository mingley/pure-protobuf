//! An established TLS connection over TCP.
//!
//! rustls asks its socket for 4 KiB at a time, so a 16 KiB record takes four
//! or five reads. During bulk input one larger read takes their place. Waking
//! up is rare too, because the socket's [low-water mark](crate::bulk_read)
//! works here as it does in plaintext.
//!
//! The handshake stays with `tokio-rustls`. Everything about records, keys
//! and alerts stays with rustls.

use crate::bulk_read::BulkTcp;
use bytes::{Buf as _, BytesMut};
use rustls::{ConnectionCommon, SideData};
use std::io::{self, BufRead as _, IoSlice, Read, Write};
use std::ops::{Deref, DerefMut};
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::io::poll_read_buf;

/// Encrypted input to read at once. The buffer exists only while input is
/// waiting, so an idle connection does not hold it.
const READ_AHEAD_BYTES: usize = 128 * 1024;

/// What rustls asks for. A read that fills it has more input behind it.
const RUSTLS_READ_BYTES: usize = 4096;

/// More than one encrypted record. rustls can hold this much of a DATA frame
/// that the HTTP/2 reader still counts as missing.
const MAX_RECORD_BYTES: usize = 20 * 1024;

/// Empty reads of a new client connection that ask for an ACK.
///
/// A server without `TCP_NODELAY` sends its session tickets and then holds
/// its HTTP/2 SETTINGS until they are acknowledged. The client has just sent
/// its own preface, so the kernel delays that ACK for 40 ms, and the
/// connection waits. The kernel returns to delayed ACKs by itself, and the
/// tickets can arrive before or after the first of these reads.
const QUICK_ACKS: u8 = if cfg!(target_os = "linux") { 4 } else { 0 };

/// A TCP connection and its finished rustls session.
pub(crate) struct TlsTcp<C> {
    tcp: BulkTcp,
    session: C,
    /// Encrypted input that rustls has not seen.
    ahead: BytesMut,
    /// The last read found more input than it could take.
    bulk: bool,
    quick_acks: u8,
    /// Reported once the plaintext before it is delivered.
    failed: Option<io::Error>,
    close_sent: bool,
}

impl TlsTcp<rustls::ClientConnection> {
    pub(crate) fn client(
        tls: tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
        window: u32,
    ) -> Self {
        let (tcp, session) = tls.into_inner();
        Self::new(BulkTcp::new(tcp, window), session, QUICK_ACKS)
    }
}

impl TlsTcp<rustls::ServerConnection> {
    pub(crate) fn server(
        tls: tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
        window: u32,
    ) -> Self {
        let (tcp, session) = tls.into_inner();
        Self::new(BulkTcp::new(tcp, window), session, 0)
    }
}

impl<C> TlsTcp<C> {
    fn new(tcp: BulkTcp, session: C, quick_acks: u8) -> Self {
        Self {
            tcp,
            session,
            ahead: BytesMut::new(),
            bulk: false,
            quick_acks,
            failed: None,
            close_sent: false,
        }
    }
}

impl<C, S> TlsTcp<C>
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    /// Give rustls more input and let it decrypt. Reads the socket only if
    /// nothing was read ahead.
    fn poll_records(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.ahead.is_empty() {
            crate::bulk_read::already_read(MAX_RECORD_BYTES);
            if self.bulk {
                self.ahead.reserve(READ_AHEAD_BYTES);
                let read = poll_read_buf(Pin::new(&mut self.tcp), cx, &mut self.ahead);
                self.bulk = !matches!(read, Poll::Ready(Ok(..RUSTLS_READ_BYTES)));
                if !matches!(read, Poll::Ready(Ok(1..))) {
                    self.ahead = BytesMut::new();
                }
                // Only an empty read reaches rustls without input: it marks
                // the end of the stream.
                ready!(read)?;
            }
        }
        if self.ahead.is_empty() {
            let mut socket = Blocking {
                tcp: &mut self.tcp,
                cx,
            };
            let read = ready!(pending(self.session.read_tls(&mut socket)))?;
            self.bulk = read == RUSTLS_READ_BYTES;
        } else {
            let read = self.session.read_tls(&mut &self.ahead[..])?;
            self.ahead.advance(read);
        }
        if let Err(error) = self.session.process_new_packets() {
            // Try to tell the peer. The first error is the one to report.
            let _alert = self.poll_send(cx);
            return Poll::Ready(Err(io::Error::new(io::ErrorKind::InvalidData, error)));
        }
        Poll::Ready(Ok(()))
    }

    /// Write one batch of encrypted records.
    fn poll_send(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<usize>> {
        pending(self.session.write_tls(&mut Blocking {
            tcp: &mut self.tcp,
            cx,
        }))
    }

    fn poll_send_all(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.session.wants_write() {
            if ready!(self.poll_send(cx))? == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
        }
        Poll::Ready(Ok(()))
    }

    fn quick_ack(&mut self) {
        if self.quick_acks > 0 {
            self.quick_acks -= 1;
            self.tcp.quick_ack();
        }
    }
}

impl<C, S> AsyncRead for TlsTcp<C>
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let start = buf.filled().len();
        while buf.remaining() > 0 {
            let mut reader = this.session.reader();
            match reader.fill_buf() {
                // The peer closed the session.
                Ok([]) => break,
                Ok(plain) => {
                    let len = plain.len().min(buf.remaining());
                    buf.put_slice(plain.split_at(len).0);
                    reader.consume(len);
                    continue;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Poll::Ready(Err(error)),
            }
            let delivered = buf.filled().len() > start;
            if delivered && (this.ahead.is_empty() || this.failed.is_some()) {
                break;
            }
            if let Some(error) = this.failed.take() {
                return Poll::Ready(Err(error));
            }
            match this.poll_records(cx) {
                Poll::Ready(Ok(())) => {}
                // Records before the bad one may have been decrypted.
                Poll::Ready(Err(error)) => this.failed = Some(error),
                Poll::Pending => {
                    this.quick_ack();
                    return Poll::Pending;
                }
            }
        }
        Poll::Ready(Ok(()))
    }
}

impl<C, S> AsyncWrite for TlsTcp<C>
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.poll_write_vectored(cx, &[IoSlice::new(buf)])
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if bufs.iter().all(|buf| buf.is_empty()) {
            return Poll::Ready(Ok(0));
        }
        loop {
            // Encrypts up to the session's buffer limit.
            let taken = this.session.writer().write_vectored(bufs)?;
            let sent = this.poll_send_all(cx);
            if let Poll::Ready(Err(error)) = sent {
                return Poll::Ready(Err(error));
            }
            if taken > 0 {
                // rustls owns these bytes, sent or not.
                return Poll::Ready(Ok(taken));
            }
            ready!(sent)?;
        }
    }

    fn is_write_vectored(&self) -> bool {
        true
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_send_all(cx))?;
        Pin::new(&mut this.tcp).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.close_sent {
            this.close_sent = true;
            this.session.send_close_notify();
        }
        ready!(this.poll_send_all(cx))?;
        match ready!(Pin::new(&mut this.tcp).poll_shutdown(cx)) {
            // The peer was faster.
            Err(error) if error.kind() == io::ErrorKind::NotConnected => Poll::Ready(Ok(())),
            result => Poll::Ready(result),
        }
    }
}

/// The socket as rustls wants it: a pending operation is `WouldBlock`.
struct Blocking<'a, 'b> {
    tcp: &'a mut BulkTcp,
    cx: &'a mut Context<'b>,
}

fn blocking<T>(poll: Poll<io::Result<T>>) -> io::Result<T> {
    match poll {
        Poll::Ready(result) => result,
        Poll::Pending => Err(io::ErrorKind::WouldBlock.into()),
    }
}

fn pending<T>(result: io::Result<T>) -> Poll<io::Result<T>> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Poll::Pending,
        result => Poll::Ready(result),
    }
}

impl Read for Blocking<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut buf = ReadBuf::new(buf);
        blocking(Pin::new(&mut *self.tcp).poll_read(self.cx, &mut buf))?;
        Ok(buf.filled().len())
    }
}

impl Write for Blocking<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        blocking(Pin::new(&mut *self.tcp).poll_write(self.cx, buf))
    }

    fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        blocking(Pin::new(&mut *self.tcp).poll_write_vectored(self.cx, bufs))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
#[allow(clippy::expect_used, clippy::unwrap_used, reason = "TLS test setup")]
mod tests {
    use super::*;
    use crate::tls::fixtures::{CA, SERVER_GOOD_CRT, SERVER_GOOD_KEY};
    use crate::tls::{ClientTls, Identity, ServerTls};
    use std::future::{Future, poll_fn};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_rustls::server::TlsStream;

    const WINDOW: u32 = 8 * 1024 * 1024;
    const MIB: usize = 1024 * 1024;

    type Client = TlsTcp<rustls::ClientConnection>;

    /// A client under test and a peer that uses `tokio-rustls`.
    async fn pair() -> (TlsStream<TcpStream>, Client) {
        let identity = Identity::from_pem(SERVER_GOOD_CRT, SERVER_GOOD_KEY).unwrap();
        let server = ServerTls::new(identity).unwrap();
        let client = ClientTls::ca("localhost", CA).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (peer, tls) = tokio::join!(
            async { server.accept(listener.accept().await.unwrap().0).await },
            async {
                client
                    .connect(TcpStream::connect(addr).await.unwrap())
                    .await
            },
        );
        (peer.unwrap(), TlsTcp::client(tls.unwrap(), WINDOW))
    }

    async fn bounded<T>(future: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(20), future)
            .await
            .expect("the connection hung")
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len)
            .map(|n| u8::try_from((n / 7 + n / 4099) % 251).unwrap())
            .collect()
    }

    /// Everything that the peer's session has to send.
    fn encrypt(session: &mut rustls::ServerConnection, parts: &[&[u8]]) -> Vec<u8> {
        session.set_buffer_limit(None);
        for part in parts {
            session.writer().write_all(part).unwrap();
        }
        let mut wire = Vec::new();
        while session.wants_write() {
            session.write_tls(&mut wire).unwrap();
        }
        wire
    }

    /// Read `len` bytes as the body of one DATA frame.
    async fn read_frame(tls: &mut Client, len: usize) -> Vec<u8> {
        let mut got = vec![0; len];
        let mut read = ReadBuf::new(&mut got);
        while read.remaining() > 0 {
            let have = read.filled().len();
            poll_fn(|cx| {
                let _rest = crate::bulk_read::expect(len, have);
                Pin::new(&mut *tls).poll_read(cx, &mut read)
            })
            .await
            .unwrap();
            assert!(read.filled().len() > have, "early end of the stream");
        }
        got
    }

    #[tokio::test]
    async fn a_large_frame_arrives_however_its_records_are_cut() {
        let (peer, mut tls) = pair().await;
        let (mut tcp, mut session) = peer.into_inner();
        let frame = pattern(MIB + 14);
        let wire = encrypt(&mut session, &[&frame]);
        let tail = encrypt(&mut session, &[b"tail"]);
        let (done, finished) = tokio::sync::oneshot::channel();
        let send = async {
            // Stop inside records: early, in the middle, and so near the end
            // that rustls holds nearly all that the frame misses.
            let end = wire.len();
            let mut at = 0;
            for stop in [3, 5000, 400_000, end - 9000, end - 20, end] {
                tcp.write_all(&wire[at..stop]).await.unwrap();
                at = stop;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            // Nothing that follows may be needed to finish the frame.
            finished.await.unwrap();
            tcp.write_all(&tail).await.unwrap();
        };
        let receive = async {
            let got = read_frame(&mut tls, frame.len()).await;
            assert!(got == frame);
            done.send(()).unwrap();
            let mut tail = [0; 4];
            tls.read_exact(&mut tail).await.unwrap();
            assert_eq!(&tail, b"tail");
        };
        bounded(async { tokio::join!(send, receive) }).await;
    }

    #[tokio::test]
    async fn read_ahead_input_is_released_when_the_peer_pauses() {
        let (mut peer, mut tls) = pair().await;
        let sent = pattern(3 * MIB);
        let send = async {
            peer.write_all(&sent).await.unwrap();
            peer.flush().await.unwrap();
        };
        let mut read_ahead = false;
        let receive = async {
            let mut got = Vec::with_capacity(sent.len());
            while got.len() < sent.len() {
                let mut part = [0; 1000];
                let len = tls.read(&mut part).await.unwrap();
                assert_ne!(len, 0);
                got.extend_from_slice(&part[..len]);
                read_ahead |= tls.ahead.capacity() > 0;
            }
            assert!(got == sent);
        };
        bounded(async { tokio::join!(send, receive) }).await;
        assert!(read_ahead);
        let mut buf = [0; 1];
        let mut buf = ReadBuf::new(&mut buf);
        poll_fn(|cx| {
            assert!(Pin::new(&mut tls).poll_read(cx, &mut buf).is_pending());
            Poll::Ready(())
        })
        .await;
        assert_eq!(tls.ahead.capacity(), 0);
    }

    #[tokio::test]
    async fn plaintext_before_a_bad_record_is_delivered_first() {
        let (peer, mut tls) = pair().await;
        let (mut tcp, mut session) = peer.into_inner();
        // Enough to read ahead, and then a record that nobody encrypted.
        let good = pattern(20_000);
        let mut wire = encrypt(&mut session, &[&good]);
        wire.extend([0x17, 3, 3, 0, 32]);
        wire.extend([0; 32]);
        tcp.write_all(&wire).await.unwrap();
        bounded(async {
            let mut got = vec![0; good.len() + 1];
            let mut len = 0;
            let error = loop {
                match tls.read(&mut got[len..]).await {
                    Ok(more) => len += more,
                    Err(error) => break error,
                }
            };
            assert!(got[..len] == good);
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            // The peer hears about it.
            let mut alert = [0; 5];
            tcp.read_exact(&mut alert).await.unwrap();
        })
        .await;
    }

    #[tokio::test]
    async fn a_closed_session_differs_from_a_lost_connection() {
        bounded(async {
            let mut buf = Vec::new();
            let (mut peer, mut tls) = pair().await;
            peer.write_all(b"last").await.unwrap();
            peer.shutdown().await.unwrap();
            assert_eq!(tls.read_to_end(&mut buf).await.unwrap(), 4);
            assert_eq!(tls.read(&mut [0; 8]).await.unwrap(), 0);

            let (mut peer, mut tls) = pair().await;
            peer.write_all(b"last").await.unwrap();
            peer.flush().await.unwrap();
            drop(peer);
            let error = tls.read_to_end(&mut buf).await.unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
            assert_eq!(buf, b"lastlast");

            let (mut peer, mut tls) = pair().await;
            tls.shutdown().await.unwrap();
            assert_eq!(peer.read(&mut [0; 8]).await.unwrap(), 0);
        })
        .await;
    }

    #[tokio::test]
    async fn a_peer_that_stops_reading_bounds_the_encrypted_output() {
        let (mut peer, mut tls) = pair().await;
        let sent = pattern(MIB);
        let mut taken = 0;
        poll_fn(|cx| {
            loop {
                let at = taken % MIB;
                let split = at + (MIB - at) / 3;
                let parts = [
                    IoSlice::new(&sent[at..split]),
                    IoSlice::new(&[]),
                    IoSlice::new(&sent[split..]),
                ];
                match Pin::new(&mut tls).poll_write_vectored(cx, &parts) {
                    Poll::Ready(result) => taken += result.unwrap(),
                    Poll::Pending => return Poll::Ready(()),
                }
            }
        })
        .await;
        let mut held = Vec::new();
        while tls.session.wants_write() {
            tls.session.write_tls(&mut held).unwrap();
        }
        let most = crate::tls::TLS_WRITE_BUFFER_BYTES + MAX_RECORD_BYTES;
        assert!((1..=most).contains(&held.len()), "{}", held.len());
        // What was held goes out first, and nothing is lost.
        let send = async {
            tls.tcp.write_all(&held).await.unwrap();
            tls.write_all(b"end").await.unwrap();
            tls.shutdown().await.unwrap();
        };
        let receive = async {
            let mut got = Vec::new();
            peer.read_to_end(&mut got).await.unwrap();
            got
        };
        let ((), got) = bounded(async { tokio::join!(send, receive) }).await;
        assert_eq!(got.len(), taken + 3);
        assert!(got.ends_with(b"end"));
        let body = &got[..taken];
        assert!(body.chunks(MIB).all(|part| *part == sent[..part.len()]));
    }
}
