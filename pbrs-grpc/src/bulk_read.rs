//! Let input pile up in the kernel while a peer sends in bulk.
//!
//! A reader that keeps up with its peer sleeps between messages. Each segment
//! then wakes it, and the sending CPU pays for that wakeup inside its own
//! `write`. Raising the socket's low-water mark lets one wakeup cover several
//! messages.
//!
//! The mark also holds back the last bytes of a burst, so a timer lowers it
//! again when the socket goes quiet. A connection earns the mark by reading
//! fast for a while and writing little besides window updates. A peer that
//! waits for our messages would wait for the timer too. A burst too short to
//! repay the wait makes the next one harder to earn.

use std::future::Future;
use std::io::{self, Read};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::{Instant, Sleep};

/// Input that has to be waiting before the kernel wakes a bulk reader.
const LOW_WATER_BYTES: u32 = 128 * 1024;
/// A round is this much input, and is fast if it arrives within `FAST_ROUND`.
const ROUND_BYTES: usize = 64 * 1024;
const FAST_ROUND: Duration = Duration::from_micros(250);
/// Fast rounds in a row that raise the mark.
const MIN_STREAK: u32 = 32;
const MAX_STREAK: u32 = 32 * 1024;
/// Fast rounds for each write that the peer may be waiting for.
const ROUNDS_PER_WRITE: u32 = 8;
/// How long the socket can stay quiet with the mark raised. Tokio's timer
/// adds up to a millisecond.
const QUIET: Duration = Duration::from_millis(1);
/// Wakeups under a raised mark that repay the wait at its end.
const REPAID_WAKEUPS: u32 = 128;
/// Receive windows below this could stop the peer short of the mark.
const MIN_WINDOW: u32 = 8 * LOW_WATER_BYTES;

/// Length and type byte of an HTTP/2 WINDOW_UPDATE frame.
const WINDOW_UPDATE_LEN: usize = 13;
const WINDOW_UPDATE: u8 = 8;

/// A TCP stream whose reads coalesce during bulk transfers.
pub(crate) struct BulkTcp {
    tcp: TcpStream,
    enabled: bool,
    state: State,
    /// Bytes read in this round.
    round: usize,
    /// When the last full round ended.
    round_end: Option<Instant>,
    streak: u32,
    /// Writes in this streak, other than window updates.
    writes: u32,
    /// Streak that raises the mark.
    needed: u32,
    /// Allocated the first time the mark is raised.
    quiet: Option<Pin<Box<Sleep>>>,
    /// Act like a kernel without the option.
    #[cfg(test)]
    refuse: bool,
}

#[derive(Clone, Copy)]
enum State {
    Normal,
    /// The mark is raised. Counts the wakeups that found input.
    Raised {
        wakeups: u32,
    },
    /// The mark was just lowered. Older kernels do not report input that
    /// arrived below it, so read without waiting for readiness.
    Lowered,
}

impl BulkTcp {
    /// `window` is the smaller of the stream and connection receive windows.
    pub(crate) fn new(tcp: TcpStream, window: u32) -> Self {
        Self {
            tcp,
            enabled: cfg!(target_os = "linux") && window >= MIN_WINDOW,
            state: State::Normal,
            round: 0,
            round_end: None,
            streak: 0,
            writes: 0,
            needed: MIN_STREAK,
            quiet: None,
            #[cfg(test)]
            refuse: false,
        }
    }

    /// The socket has no input to report.
    fn poll_dry(&mut self, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.state {
            State::Normal => {
                if self.round >= ROUND_BYTES && self.is_bulk() {
                    if self.set_low_water(LOW_WATER_BYTES).is_err() {
                        // MPTCP sockets on older kernels and some sandboxes
                        // refuse the option. Read without it.
                        self.enabled = false;
                        return Poll::Pending;
                    }
                    self.state = State::Raised { wakeups: 0 };
                    self.wait_quiet(cx);
                }
                Poll::Pending
            }
            State::Raised { wakeups } => {
                if self.round > 0 {
                    self.round = 0;
                    self.state = State::Raised {
                        wakeups: wakeups.saturating_add(1),
                    };
                    self.wait_quiet(cx);
                    return Poll::Pending;
                }
                let quiet = self
                    .quiet
                    .as_mut()
                    .is_none_or(|sleep| sleep.as_mut().poll(cx).is_ready());
                if !quiet {
                    return Poll::Pending;
                }
                self.set_low_water(1)?;
                self.state = State::Lowered;
                self.streak = 0;
                self.writes = 0;
                self.round_end = None;
                self.needed = if wakeups >= REPAID_WAKEUPS {
                    (self.needed / 4).max(MIN_STREAK)
                } else {
                    (self.needed * 4).min(MAX_STREAK)
                };
                self.read_now(buf)
            }
            State::Lowered => self.read_now(buf),
        }
    }

    /// Count a finished round. Returns whether the peer earned the mark.
    fn is_bulk(&mut self) -> bool {
        let now = Instant::now();
        let fast = self
            .round_end
            .is_some_and(|end| now.duration_since(end) <= FAST_ROUND);
        self.round_end = Some(now);
        self.round = 0;
        if fast {
            self.streak += 1;
        } else {
            self.streak = 0;
            self.writes = 0;
        }
        if self.streak < self.needed {
            return false;
        }
        let bulk = self.writes <= self.streak / ROUNDS_PER_WRITE;
        self.streak = 0;
        self.writes = 0;
        bulk
    }

    /// Count a write unless it only returns receive credit.
    fn count_write(&mut self, first: &[u8], written: &Poll<io::Result<usize>>) {
        if let (true, Poll::Ready(Ok(len))) = (self.enabled, written) {
            let credit = len % WINDOW_UPDATE_LEN == 0 && first.get(3) == Some(&WINDOW_UPDATE);
            self.writes = self.writes.saturating_add(u32::from(!credit));
        }
    }

    fn wait_quiet(&mut self, cx: &mut Context<'_>) {
        let until = Instant::now() + QUIET;
        let sleep = match &mut self.quiet {
            Some(sleep) => {
                sleep.as_mut().reset(until);
                sleep
            }
            None => self.quiet.insert(Box::pin(tokio::time::sleep_until(until))),
        };
        // Register the waker. The deadline is ahead.
        let _pending = sleep.as_mut().poll(cx);
    }

    fn read_now(&mut self, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let read = (&*socket2::SockRef::from(&self.tcp)).read(buf.initialize_unfilled());
        match read {
            Ok(n) => {
                buf.advance(n);
                self.round += n;
                Poll::Ready(Ok(()))
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                // The stream registered this task before `poll_dry` ran.
                self.state = State::Normal;
                Poll::Pending
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => self.read_now(buf),
            Err(error) => Poll::Ready(Err(error)),
        }
    }

    fn set_low_water(&self, bytes: u32) -> io::Result<()> {
        #[cfg(test)]
        if self.refuse {
            return Err(io::ErrorKind::Unsupported.into());
        }
        crate::proxy::set_receive_low_water(&self.tcp, bytes)
    }
}

impl AsyncRead for BulkTcp {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let read = Pin::new(&mut this.tcp).poll_read(cx, buf);
        if !this.enabled {
            return read;
        }
        if read.is_ready() {
            this.round += buf.filled().len() - before;
            return read;
        }
        if this.round < ROUND_BYTES && matches!(this.state, State::Normal) {
            return Poll::Pending;
        }
        this.poll_dry(cx, buf)
    }
}

impl AsyncWrite for BulkTcp {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.tcp).poll_write(cx, buf);
        self.count_write(buf, &written);
        written
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.tcp).poll_write_vectored(cx, bufs);
        let first = bufs.iter().find(|buf| !buf.is_empty());
        self.count_write(first.map_or(&[], |buf| buf), &written);
        written
    }

    fn is_write_vectored(&self) -> bool {
        self.tcp.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::panic,
        clippy::unwrap_used,
        reason = "socket test setup"
    )]

    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn pair() -> (TcpStream, BulkTcp) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (peer, accepted) = tokio::join!(TcpStream::connect(addr), listener.accept());
        (
            peer.unwrap(),
            BulkTcp::new(accepted.unwrap().0, 8 * 1024 * 1024),
        )
    }

    /// Read until the mark is raised and all `sent` bytes have arrived.
    async fn raise(peer: &mut TcpStream, bulk: &mut BulkTcp) {
        bulk.needed = 0;
        let mut buf = vec![0; ROUND_BYTES];
        let mut unread = 0;
        for _ in 0..100 {
            peer.write_all(&vec![1; ROUND_BYTES]).await.unwrap();
            unread += ROUND_BYTES;
            while unread > 0 {
                unread -= bounded(bulk.read(&mut buf)).await.unwrap();
            }
            // A read that finds nothing ends the round.
            let mut empty = ReadBuf::new(&mut buf);
            std::future::poll_fn(|cx| {
                assert!(Pin::new(&mut *bulk).poll_read(cx, &mut empty).is_pending());
                Poll::Ready(())
            })
            .await;
            if matches!(bulk.state, State::Raised { .. }) {
                return;
            }
        }
        panic!("the mark was never raised");
    }

    async fn bounded<T>(future: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(10), future)
            .await
            .expect("input was held back")
    }

    #[tokio::test]
    async fn a_tail_below_the_mark_still_arrives() {
        let (mut peer, mut bulk) = pair().await;
        for burst in 0..3 {
            raise(&mut peer, &mut bulk).await;
            bulk.needed = MIN_STREAK;
            peer.write_all(b"tail").await.unwrap();
            let mut tail = [0; 4];
            bounded(bulk.read_exact(&mut tail)).await.unwrap();
            assert_eq!(&tail, b"tail", "burst {burst}");
            // A short burst makes the next one harder to earn.
            let mut buf = [0; 1];
            assert!(
                tokio::time::timeout(Duration::from_millis(50), bulk.read(&mut buf))
                    .await
                    .is_err()
            );
            assert!(matches!(bulk.state, State::Normal));
            assert_eq!(bulk.needed, MIN_STREAK * 4, "burst {burst}");
        }
        // With the mark down, small input is reported as usual.
        for _ in 0..3 {
            peer.write_all(b"tail").await.unwrap();
            let mut tail = [0; 4];
            bounded(bulk.read_exact(&mut tail)).await.unwrap();
        }
    }

    #[tokio::test]
    async fn the_end_of_the_stream_ignores_the_mark() {
        let (mut peer, mut bulk) = pair().await;
        raise(&mut peer, &mut bulk).await;
        peer.write_all(b"tail").await.unwrap();
        drop(peer);
        let mut tail = Vec::new();
        bounded(bulk.read_to_end(&mut tail)).await.unwrap();
        assert_eq!(tail, b"tail");
    }

    #[tokio::test]
    async fn a_socket_that_refuses_the_mark_keeps_reading() {
        let (mut peer, mut bulk) = pair().await;
        bulk.refuse = true;
        bulk.needed = 0;
        let mut buf = vec![0; ROUND_BYTES];
        for _ in 0..4 {
            peer.write_all(&buf).await.unwrap();
            bounded(bulk.read_exact(&mut buf)).await.unwrap();
            let mut empty = ReadBuf::new(&mut buf);
            std::future::poll_fn(|cx| {
                assert!(Pin::new(&mut bulk).poll_read(cx, &mut empty).is_pending());
                Poll::Ready(())
            })
            .await;
        }
        assert!(!bulk.enabled);
        assert!(matches!(bulk.state, State::Normal));
    }

    #[tokio::test]
    async fn a_peer_that_waits_for_replies_never_meets_the_mark() {
        async fn earns_mark(bulk: &mut BulkTcp, reply: &[u8]) -> bool {
            for _ in 0..MIN_STREAK {
                bulk.write_all(reply).await.unwrap();
                // Keep each round fast on a busy host.
                bulk.round_end = Some(Instant::now());
                if bulk.is_bulk() {
                    return true;
                }
            }
            false
        }
        let (_peer, mut bulk) = pair().await;
        let update = [0, 0, 4, WINDOW_UPDATE, 0, 0, 0, 0, 0, 0, 1, 0, 0];
        assert!(earns_mark(&mut bulk, &update).await);
        assert!(!earns_mark(&mut bulk, b"reply").await);
    }

    #[tokio::test]
    async fn small_receive_windows_never_raise_the_mark() {
        let (_peer, bulk) = pair().await;
        assert!(bulk.enabled);
        assert!(!BulkTcp::new(bulk.tcp, 64 * 1024).enabled);
    }
}
