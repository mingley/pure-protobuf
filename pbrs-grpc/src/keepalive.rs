//! HTTP/2 PING so a dead peer is noticed before the next RPC, and the
//! in-flight counter idle close uses to ignore PINGs. Age is wall-clock
//! from handshake; PINGs do not postpone it.
//!
//! TCP `SO_KEEPALIVE` is [`crate::ServerConfig::tcp_keepalive`] /
//! [`crate::ChannelConfig::tcp_keepalive`], applied in `tcp`. Probe interval
//! is [`crate::ServerConfig::tcp_keepalive_interval`] /
//! [`crate::ChannelConfig::tcp_keepalive_interval`] (`TCP_KEEPINTVL`); it does
//! not turn `SO_KEEPALIVE` on by itself. Probe retry count is
//! [`crate::ServerConfig::tcp_keepalive_retries`] /
//! [`crate::ChannelConfig::tcp_keepalive_retries`] (`TCP_KEEPCNT`); it does
//! not turn `SO_KEEPALIVE` on by itself either.

use crate::rt::{Interval as _, Runtime, TokioRuntime};
use crate::transport::{PingPong, h2 as backend};
use atomic_waker::AtomicWaker;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Waker;
use std::time::Duration;
use tokio::sync::{Notify, watch};

/// Channel-wide A8 feedback. Only cold dials and peer GOAWAYs access it.
#[derive(Clone, Debug)]
pub(crate) struct ClientInterval(watch::Sender<Duration>);

impl ClientInterval {
    pub(crate) fn new(interval: Duration) -> Self {
        Self(watch::Sender::new(interval))
    }

    pub(crate) fn current(&self) -> Duration {
        *self.0.borrow()
    }

    pub(crate) fn back_off(&self, used: Duration) {
        // Concurrent slots may report the same violation while an older
        // connection drains. Double what the peer observed only once.
        let next = used.saturating_mul(2);
        if self.0.send_if_modified(|interval| {
            if next <= *interval {
                return false;
            }
            *interval = next;
            true
        }) {
            tracing::warn!(
                ?used,
                ?next,
                "peer sent GOAWAY too_many_pings, slowing keepalive on new connections"
            );
        }
    }
}

/// Arm user PINGs only when an interval is configured.
///
/// Taking the ping handle registers a waker on every connection poll. Outlined
/// so the connection task's poll loop does not absorb that branch.
#[inline(never)]
pub(crate) fn spawn_if(
    ping_pong: impl FnOnce() -> Option<backend::PingPong>,
    interval: Option<Duration>,
    timeout: Duration,
    activity: Option<Arc<Busy>>,
) -> Option<watch::Receiver<bool>> {
    interval?;
    spawn_with_activity_in::<TokioRuntime>(ping_pong(), interval, timeout, activity)
}

/// [`spawn_if`] on runtime `R`.
#[inline(never)]
pub(crate) fn spawn_if_in<R: Runtime>(
    ping_pong: impl FnOnce() -> Option<backend::PingPong>,
    interval: Option<Duration>,
    timeout: Duration,
) -> Option<watch::Receiver<bool>> {
    interval?;
    spawn_in::<R>(ping_pong(), interval, timeout)
}

/// Drive PINGs on runtime `R` until a probe fails or the connection drops.
pub(crate) fn spawn_in<R: Runtime>(
    ping_pong: Option<backend::PingPong>,
    interval: Option<Duration>,
    timeout: Duration,
) -> Option<watch::Receiver<bool>> {
    spawn_with_activity_in::<R>(ping_pong, interval, timeout, None)
}

fn spawn_with_activity_in<R: Runtime>(
    ping_pong: Option<backend::PingPong>,
    interval: Option<Duration>,
    timeout: Duration,
    activity: Option<Arc<Busy>>,
) -> Option<watch::Receiver<bool>> {
    let interval = interval?;
    // No finite first tick exists for this duration. Do not construct a
    // ticker whose next-deadline arithmetic could overflow inside the runtime.
    R::now().checked_add(interval)?;
    let mut ping_pong = ping_pong?;
    let (tx, rx) = watch::channel(false);
    drop(R::spawn(async move {
        let mut ticker = R::interval(interval.max(Duration::from_millis(1)));
        // The first tick is immediate; skip it so we do not PING on connect.
        ticker.tick().await;
        loop {
            if let Some(busy) = &activity {
                tokio::select! {
                    _ = tx.closed() => return,
                    _ = busy.wait_busy() => {}
                }
                tokio::select! {
                    _ = tx.closed() => return,
                    _ = busy.wait_idle() => continue,
                    _ = ticker.tick() => {}
                }
                if busy.count() == 0 {
                    continue;
                }
            } else {
                tokio::select! {
                    _ = tx.closed() => return,
                    _ = ticker.tick() => {}
                }
            }
            let result = tokio::select! {
                _ = tx.closed() => return,
                result = R::timeout(timeout, ping_pong.ping(backend::Ping::opaque())) => result,
            };
            match result {
                Ok(Ok(_)) => {}
                Ok(Err(_)) | Err(_) => {
                    tx.send(true).ok();
                    break;
                }
            }
        }
    }));
    Some(rx)
}

/// Wait until a keepalive task declares the connection dead.
pub(crate) async fn wait(mut dead: watch::Receiver<bool>) {
    dead.wait_for(|v| *v).await.ok();
}

/// [`wait`] when keepalive is optional; pending forever when it is off.
pub(crate) async fn wait_opt(dead: Option<watch::Receiver<bool>>) {
    match dead {
        Some(dead) => wait(dead).await,
        None => std::future::pending().await,
    }
}

/// Counts outstanding RPCs for a connection driver. Keepalive PINGs do
/// not count as activity and never postpone a connection age deadline.
pub(crate) struct Busy {
    n: AtomicUsize,
    notify: Notify,
    keepalive_waker: Option<Box<AtomicWaker>>,
    /// Streams for health checks and load reports. They use the peer's
    /// stream limit but do not count as calls.
    reserved: AtomicUsize,
    /// Told when a stream ends, if calls wait for room (A105).
    room: std::sync::OnceLock<Arc<crate::client::pool::Line>>,
}

/// One stream in [`Busy::reserve`].
pub(crate) struct Reserved(Arc<Busy>);

impl Drop for Reserved {
    fn drop(&mut self) {
        self.0.reserved.fetch_sub(1, Ordering::SeqCst);
        self.0.nudge();
    }
}

impl Default for Busy {
    fn default() -> Self {
        Self {
            n: AtomicUsize::new(0),
            notify: Notify::new(),
            keepalive_waker: None,
            reserved: AtomicUsize::new(0),
            room: std::sync::OnceLock::new(),
        }
    }
}

/// Decrements [`Busy`] when dropped. Hold it for the whole RPC, including a
/// [`crate::Streaming`] that outlives the [`crate::Call`].
#[must_use]
pub(crate) struct Lease {
    busy: Arc<Busy>,
}

impl Busy {
    pub(crate) fn new() -> Arc<Self> {
        Self::with_keepalive_waker(None)
    }

    pub(crate) fn new_for_adaptive_keepalive() -> Arc<Self> {
        Self::with_keepalive_waker(Some(Box::new(AtomicWaker::new())))
    }

    fn with_keepalive_waker(keepalive_waker: Option<Box<AtomicWaker>>) -> Arc<Self> {
        Arc::new(Self {
            keepalive_waker,
            ..Self::default()
        })
    }

    pub(crate) fn count(&self) -> usize {
        self.n.load(Ordering::SeqCst)
    }

    pub(crate) fn start(self: &Arc<Self>) -> Lease {
        let prev = self.n.fetch_add(1, Ordering::SeqCst);
        self.started(prev)
    }

    fn started(self: &Arc<Self>, prev: usize) -> Lease {
        if prev == 0 {
            self.notify.notify_waiters();
            if let Some(waker) = &self.keepalive_waker {
                waker.wake();
            }
        }
        Lease {
            busy: Arc::clone(self),
        }
    }

    /// [`Self::start`] if fewer than `limit` streams are open.
    pub(crate) fn try_start(self: &Arc<Self>, limit: usize) -> Option<Lease> {
        let limit = limit.saturating_sub(self.reserved.load(Ordering::SeqCst));
        let mut n = self.n.load(Ordering::SeqCst);
        while n < limit {
            let next = n.saturating_add(1);
            match self
                .n
                .compare_exchange_weak(n, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return Some(self.started(n)),
                Err(now) => n = now,
            }
        }
        None
    }

    pub(crate) fn reserve(self: &Arc<Self>) -> Reserved {
        self.reserved.fetch_add(1, Ordering::SeqCst);
        Reserved(Arc::clone(self))
    }

    /// Tell `room` about every stream that ends from now on.
    pub(crate) fn tell(&self, room: &Arc<crate::client::pool::Line>) {
        self.room.get_or_init(|| Arc::clone(room));
    }

    pub(crate) fn nudge(&self) {
        if let Some(room) = self.room.get() {
            room.wake();
        }
    }

    /// Subscribe the integrated adaptive-window driver before reading count.
    /// This driver is the sole registered poll consumer for one connection.
    pub(crate) fn register_keepalive(&self, waker: &Waker) {
        if let Some(activity) = &self.keepalive_waker {
            activity.register(waker);
        }
    }

    pub(crate) fn clear_keepalive(&self) {
        if let Some(activity) = &self.keepalive_waker {
            drop(activity.take());
        }
    }

    /// Observe the next idle/busy transition, even if a whole call
    /// starts and finishes before the timer task polls again.
    pub(crate) fn notified(&self) -> impl std::future::Future<Output = ()> + '_ {
        self.notify.notified()
    }

    /// Subscribe first so a 1→0 transition between the check and the wait is
    /// not lost.
    pub(crate) async fn wait_idle(&self) {
        loop {
            let notified = self.notified();
            if self.count() == 0 {
                return;
            }
            notified.await;
        }
    }

    pub(crate) async fn wait_busy(&self) {
        loop {
            let notified = self.notified();
            if self.count() > 0 {
                return;
            }
            notified.await;
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        loop {
            let n = self.busy.n.load(Ordering::SeqCst);
            if n == 0 {
                return;
            }
            if self
                .busy
                .n
                .compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                if n == 1 {
                    self.busy.notify.notify_waiters();
                    if let Some(waker) = &self.busy.keepalive_waker {
                        waker.wake();
                    }
                }
                self.busy.nudge();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "raw HTTP/2 protocol assertions"
    )]
    use super::Busy;

    use crate::hello::{HelloReply, HelloRequest};
    use crate::{Channel, ChannelConfig, Request};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Wake, Waker};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    struct Frame {
        kind: u8,
        flags: u8,
        stream: u32,
        payload: Vec<u8>,
    }

    async fn read_frame(io: &mut (impl tokio::io::AsyncRead + Unpin)) -> Frame {
        let mut header = [0; 9];
        io.read_exact(&mut header).await.expect("frame header");
        let len =
            usize::from(header[0]) << 16 | usize::from(header[1]) << 8 | usize::from(header[2]);
        let mut payload = vec![0; len];
        io.read_exact(&mut payload).await.expect("frame payload");
        Frame {
            kind: header[3],
            flags: header[4],
            stream: u32::from_be_bytes([header[5], header[6], header[7], header[8]]) & 0x7fff_ffff,
            payload,
        }
    }

    async fn write_frame(
        io: &mut (impl tokio::io::AsyncWrite + Unpin),
        kind: u8,
        flags: u8,
        stream: u32,
        payload: &[u8],
    ) {
        let len = u32::try_from(payload.len())
            .expect("frame length")
            .to_be_bytes();
        io.write_all(&[len[1], len[2], len[3], kind, flags])
            .await
            .expect("frame prefix");
        io.write_all(&stream.to_be_bytes())
            .await
            .expect("frame stream");
        io.write_all(payload).await.expect("frame body");
    }

    async fn accept_preface<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
        mut peer: T,
    ) -> T {
        let mut preface = [0; 24];
        peer.read_exact(&mut preface).await.expect("client preface");
        assert_eq!(&preface, b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n");
        write_frame(&mut peer, 4, 0, 0, &[]).await;
        peer
    }

    async fn channel(config: ChannelConfig) -> (Channel, DuplexStream) {
        let (client, peer) = tokio::io::duplex(16 * 1024);
        let (channel, peer) = tokio::join!(
            Channel::from_io_with(client, "test.invalid:443", config),
            accept_preface(peer),
        );
        (channel.expect("client handshake"), peer)
    }

    async fn next_ping(peer: &mut DuplexStream) -> Vec<u8> {
        tokio::time::timeout(Duration::from_millis(250), async {
            loop {
                let frame = read_frame(peer).await;
                if frame.kind == 6 && frame.flags == 0 {
                    return frame.payload;
                }
            }
        })
        .await
        .expect("keepalive PING")
    }

    async fn no_ping(peer: &mut DuplexStream, duration: Duration) {
        assert!(
            tokio::time::timeout(duration, async {
                loop {
                    let frame = read_frame(peer).await;
                    if frame.kind == 6 && frame.flags == 0 {
                        return;
                    }
                }
            })
            .await
            .is_err(),
            "idle keepalive PING was emitted"
        );
    }

    async fn streaming_response(
        channel: &Channel,
        peer: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    ) -> crate::Streaming<HelloReply> {
        let call = channel.server_streaming::<HelloRequest, HelloReply>(
            "/test.Service/Stream",
            Request::new(HelloRequest::default()),
        );
        let result = tokio::spawn(async move { call.await.expect("response headers") });
        loop {
            let frame = read_frame(peer).await;
            if frame.kind == 6 && frame.flags == 0 {
                write_frame(peer, 6, 1, 0, &frame.payload).await;
            }
            if frame.kind == 1 {
                // HPACK: indexed :status 200, literal content-type application/grpc.
                let mut headers = vec![0x88, 0x0f, 0x10, 16];
                headers.extend_from_slice(b"application/grpc");
                write_frame(peer, 1, 4, frame.stream, &headers).await;
                break;
            }
        }
        result.await.expect("response task").into_inner()
    }

    #[derive(Clone, Copy, Debug)]
    enum Pool {
        Direct,
        Resolved,
        Balanced,
    }

    #[derive(Clone, Copy)]
    enum Rejection {
        GoAway,
        RefusedStream,
    }

    #[tokio::test]
    async fn goaway_retry_preserves_accepted_stream() {
        check_retry_drain(Rejection::GoAway).await;
    }

    #[tokio::test]
    async fn refused_retry_preserves_accepted_stream() {
        check_retry_drain(Rejection::RefusedStream).await;
    }

    async fn check_retry_drain(rejection: Rejection) {
        for pool in [Pool::Direct, Pool::Resolved, Pool::Balanced] {
            tokio::time::timeout(Duration::from_secs(5), retry_sibling(pool, rejection))
                .await
                .expect("retry or drain stalled");
        }
    }

    async fn read_request(peer: &mut tokio::net::TcpStream, stream: u32) {
        loop {
            let frame = read_frame(peer).await;
            if frame.kind == 1 {
                assert_eq!(frame.stream, stream, "unexpected request");
            }
            if frame.kind == 0 && frame.flags & 1 != 0 {
                assert_eq!(frame.stream, stream);
                return;
            }
        }
    }

    async fn retry_sibling(pool: Pool, rejection: Rejection) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let channel = match pool {
            Pool::Direct => Channel::connect_lazy(addr.to_string()),
            Pool::Resolved => {
                Channel::connect_uri(
                    &format!("ipv4:{addr}"),
                    crate::resolver::ResolverConfig::static_only(),
                )
                .await
            }
            Pool::Balanced => {
                crate::Endpoint::balance_list(
                    [crate::Endpoint::from_shared(format!("http://{addr}")).expect("endpoint")],
                    ChannelConfig::new(),
                )
                .await
            }
        }
        .expect("channel");

        let first = tokio::spawn(channel.server_streaming::<HelloRequest, HelloReply>(
            "/test.Service/Stream",
            Request::new(HelloRequest::default()),
        ));
        let mut peer = accept_preface(listener.accept().await.expect("first dial").0).await;
        read_request(&mut peer, 1).await;
        let headers = b"\x88\x0f\x10\x10application/grpc";
        write_frame(&mut peer, 1, 4, 1, headers).await;
        let mut stream = first.await.expect("join").expect("accepted").into_inner();

        let second = tokio::spawn(channel.unary::<HelloRequest, HelloReply>(
            "/test.Service/Unary",
            Request::new(HelloRequest::default()),
        ));
        read_request(&mut peer, 3).await;
        match rejection {
            // Last stream 1, NO_ERROR. Stream 3 was not processed.
            Rejection::GoAway => write_frame(&mut peer, 7, 0, 0, b"\0\0\0\x01\0\0\0\0").await,
            Rejection::RefusedStream => write_frame(&mut peer, 3, 0, 3, &7_u32.to_be_bytes()).await,
        }
        let mut next = accept_preface(listener.accept().await.expect("retry dial").0).await;
        read_request(&mut next, 1).await;
        write_frame(&mut next, 1, 4, 1, headers).await;
        let ok = b"\x00\x0bgrpc-status\x010";
        write_frame(&mut next, 0, 0, 1, &[0; 5]).await;
        write_frame(&mut next, 1, 5, 1, ok).await;
        second.await.expect("join").expect("retry succeeded");
        assert_eq!(channel.retry_stats().transparent_retries, 1, "{pool:?}");

        // Return the first message only after the other call has retried.
        write_frame(&mut peer, 0, 0, 1, &[0; 5]).await;
        write_frame(&mut peer, 1, 5, 1, ok).await;
        assert!(stream.message().await.expect("original message").is_some());
        assert!(stream.message().await.expect("original status").is_none());
        drop(stream);
        // No pool sender should keep this retired socket alive.
        if let Err(err) = peer.read_to_end(&mut Vec::new()).await {
            assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset);
        }
    }

    /// Answers the client's PINGs until a PING of our own is acknowledged.
    async fn count_pings(peer: &mut DuplexStream) -> usize {
        write_frame(peer, 6, 0, 0, b"fencing!").await;
        let mut pings = 0;
        loop {
            let frame = read_frame(peer).await;
            if frame.kind == 6 && frame.flags == 0 {
                write_frame(peer, 6, 1, 0, &frame.payload).await;
                pings += 1;
            } else if frame.kind == 6 && frame.payload == b"fencing!" {
                return pings;
            }
        }
    }

    /// A server can have thousands of frames under way for calls that the
    /// client cancelled.
    #[tokio::test]
    async fn late_frames_for_cancelled_calls_keep_the_connection() {
        for config in [
            ChannelConfig::new().max_concurrent_reset_streams(0),
            ChannelConfig::new().reset_stream_duration(Duration::ZERO),
        ] {
            let (channel, mut peer) = channel(config).await;
            drop(streaming_response(&channel, &mut peer).await);
            while read_frame(&mut peer).await.kind != 3 {}
            for _ in 0..crate::config::DEFAULT_MAX_LOCAL_ERROR_RESET_STREAMS + 1 {
                write_frame(&mut peer, 0, 0, 1, &[0; 5]).await;
            }
            write_frame(&mut peer, 1, 5, 1, b"\x00\x0bgrpc-status\x010").await;
            write_frame(&mut peer, 6, 0, 0, b"fencing!").await;
            loop {
                let frame = read_frame(&mut peer).await;
                assert!(![3, 7].contains(&frame.kind), "RST_STREAM or GOAWAY");
                if frame.kind == 6 {
                    break;
                }
            }
            drop(streaming_response(&channel, &mut peer).await);
        }
    }

    /// A draining server takes the answer to its PING as proof that it has seen
    /// every stream, and refuses any that come later.
    #[tokio::test]
    async fn streams_opened_before_goaway_precede_the_answer_to_its_ping() {
        let (channel, mut peer) = channel(ChannelConfig::new()).await;
        write_frame(&mut peer, 7, 0, 0, b"\x7f\xff\xff\xff\0\0\0\0").await;
        write_frame(&mut peer, 6, 0, 0, b"draining").await;
        // The client has not read those frames when this call opens its stream.
        let mut call = std::pin::pin!(channel.unary::<HelloRequest, HelloReply>(
            "/test.Service/Unary",
            Request::new(HelloRequest::default()),
        ));
        let mut cx = std::task::Context::from_waker(Waker::noop());
        assert!(call.as_mut().poll(&mut cx).is_pending());
        loop {
            let frame = read_frame(&mut peer).await;
            assert!(
                frame.kind != 6 || frame.flags != 1,
                "answered before the HEADERS"
            );
            if frame.kind == 1 {
                break;
            }
        }
        while read_frame(&mut peer).await.payload != b"draining" {}
    }

    /// grpc-go and gRPC C core close a connection after a few PINGs to which
    /// they had sent nothing new.
    #[tokio::test(start_paused = true)]
    async fn buffered_messages_do_not_cause_bandwidth_pings() {
        let (channel, mut peer) = channel(ChannelConfig::new().adaptive_window(true)).await;
        let mut stream = streaming_response(&channel, &mut peer).await;
        for _ in 0..8 {
            write_frame(&mut peer, 0, 0, 1, &[0; 5]).await;
        }
        let mut pings = count_pings(&mut peer).await;
        for _ in 0..8 {
            assert!(stream.message().await.expect("buffered message").is_some());
            tokio::time::sleep(Duration::from_secs(20)).await;
            pings += count_pings(&mut peer).await;
        }
        assert!(pings <= 1, "{pings} PINGs for DATA that came at once");

        write_frame(&mut peer, 0, 0, 1, &[0; 5]).await;
        assert!(stream.message().await.expect("new message").is_some());
        assert_eq!(count_pings(&mut peer).await, 1, "new DATA allows a PING");
    }

    #[tokio::test]
    async fn too_many_pings_backs_off_the_next_connection() {
        for adaptive in [false, true] {
            tokio::time::timeout(Duration::from_secs(5), check_redial(adaptive))
                .await
                .expect("client redial or PING stalled");
        }
    }

    async fn check_redial(adaptive: bool) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let interval = Duration::from_millis(60);
        let config = ChannelConfig::new()
            .keep_alive_interval(interval)
            .keep_alive_while_idle(true)
            .adaptive_window(adaptive);
        let config = if adaptive {
            config
                .max_connection_age(Duration::from_secs(30))
                .max_connection_age_grace(Duration::from_secs(2))
        } else {
            config
        };
        let addr = listener.local_addr().expect("addr").to_string();
        let (channel, mut peer) = tokio::join!(Channel::connect_with(addr, config), async {
            accept_preface(listener.accept().await.expect("connect").0).await
        });
        let channel = channel.expect("channel");
        let mut stream = streaming_response(&channel, &mut peer).await;
        // Accept stream 1, then fence GOAWAY with a peer PING. The interval
        // must change before the old connection finishes draining.
        write_frame(&mut peer, 7, 0, 0, b"\0\0\0\x01\0\0\0\x0btoo_many_pings").await;
        write_frame(&mut peer, 6, 0, 0, b"draining").await;
        loop {
            let frame = read_frame(&mut peer).await;
            if frame.kind == 6 && frame.flags == 1 {
                assert_eq!(frame.payload, b"draining");
                break;
            }
        }

        let started = tokio::time::Instant::now();
        let call = channel.clone().unary::<HelloRequest, HelloReply>(
            "/test.Service/Unary",
            Request::new(HelloRequest::default()),
        );
        let reply = tokio::spawn(call);
        let mut replacement = accept_preface(listener.accept().await.expect("redial").0).await;
        // No inbound DATA can trigger an adaptive window probe.
        while read_frame(&mut replacement).await.kind != 6 {}
        let elapsed = started.elapsed();
        reply.abort();
        assert!(
            elapsed >= interval * 2,
            "adaptive={adaptive}, redial pinged after {elapsed:?}"
        );
        assert_eq!(channel.config(), config);
        write_frame(&mut peer, 1, 5, 1, b"\x00\x0bgrpc-status\x010").await;
        assert!(stream.message().await.expect("original stream").is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn idle_connections_ping_only_when_permitted() {
        let (_channel, mut peer) = channel(ChannelConfig::new().keep_alive_while_idle(true)).await;
        no_ping(&mut peer, Duration::from_millis(100)).await;
        let pinging = ChannelConfig::new().keep_alive_interval(Duration::from_millis(20));
        let (_channel, mut peer) = channel(pinging).await;
        no_ping(&mut peer, Duration::from_millis(100)).await;
        let (_channel, mut peer) = channel(pinging.keep_alive_while_idle(true)).await;
        let payload = next_ping(&mut peer).await;
        write_frame(&mut peer, 6, 1, 0, &payload).await;
    }

    #[tokio::test(start_paused = true)]
    async fn response_stream_lifetime_controls_fixed_and_adaptive_idle_pings() {
        for adaptive in [false, true] {
            let config = ChannelConfig::new()
                .keep_alive_interval(Duration::from_millis(20))
                .keep_alive_timeout(Duration::from_millis(80))
                .keep_alive_while_idle(false)
                .adaptive_window(adaptive);
            let (channel, mut peer) = channel(config).await;
            no_ping(&mut peer, Duration::from_millis(100)).await;
            // A completed Call has handed its activity lease to Streaming.
            for _ in 0..2 {
                let stream = streaming_response(&channel, &mut peer).await;
                let payload = next_ping(&mut peer).await;
                write_frame(&mut peer, 6, 1, 0, &payload).await;
                tokio::task::yield_now().await;
                drop(stream);
                no_ping(&mut peer, Duration::from_millis(100)).await;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn adaptive_ping_timeout_is_not_rearmed_by_shorter_intervals() {
        let (channel, mut peer) = channel(
            ChannelConfig::new()
                .adaptive_window(true)
                .keep_alive_interval(Duration::from_millis(20))
                .keep_alive_while_idle(true)
                .keep_alive_timeout(Duration::from_millis(80)),
        )
        .await;
        let _unacknowledged = next_ping(&mut peer).await;
        // Poll at each shorter interval, so a buggy driver cannot keep
        // moving the outstanding probe's acknowledgement deadline forward.
        for _ in 0..5 {
            tokio::time::advance(Duration::from_millis(20)).await;
            for _ in 0..8 {
                tokio::task::yield_now().await;
            }
        }
        let mut byte = [0; 1];
        // The driver drops the connection on deadline even while Channel lives.
        assert_eq!(
            tokio::time::timeout(Duration::from_millis(5), peer.read(&mut byte))
                .await
                .expect("closed connection")
                .expect("peer read"),
            0
        );
        drop(channel);
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_an_idle_connection_releases_the_keepalive_task() {
        for adaptive in [false, true] {
            let (client, peer) = tokio::io::duplex(16 * 1024);
            let config = ChannelConfig::new()
                .keep_alive_interval(Duration::from_secs(3600))
                .keep_alive_while_idle(false)
                .adaptive_window(adaptive);
            let dial = config.into();
            let (dialed, _peer) = tokio::join!(
                crate::client::pool::finish_h2_with_executor(
                    &dial,
                    client,
                    &crate::executor::TOKIO_EXECUTOR
                ),
                accept_preface(peer)
            );
            let dialed = dialed.expect("handshake");
            let activity = Arc::downgrade(dialed.busy.as_ref().expect("active-only tracking"));
            drop(dialed);
            for _ in 0..12 {
                tokio::task::yield_now().await;
            }
            assert!(
                activity.upgrade().is_none(),
                "idle keepalive task retained the connection activity"
            );
        }
    }

    /// A raw HTTP/2 client of a server with `config`. Stream 1 is open and
    /// its handler never replies if `streaming`.
    async fn raw_client(config: crate::ServerConfig, streaming: bool) -> DuplexStream {
        raw_call(config, streaming, None).await
    }

    /// Like [`raw_client`], with a handler that replies with `reply` bytes.
    async fn raw_call(
        config: crate::ServerConfig,
        streaming: bool,
        reply: Option<usize>,
    ) -> DuplexStream {
        struct Hold(Option<usize>);
        impl crate::hello::Greeter for Hold {
            async fn say_hello(
                &self,
                _: Request<HelloRequest>,
            ) -> Result<crate::Response<HelloReply>, crate::Status> {
                let mut reply = HelloReply::default();
                match self.0 {
                    Some(len) => reply.set_message("x".repeat(len)),
                    None => tokio::time::sleep(Duration::from_secs(60 * 60)).await,
                }
                Ok(crate::Response::new(reply))
            }
        }
        let (mut client, server) = tokio::io::duplex(16 * 1024);
        tokio::spawn(
            crate::hello::GreeterServer::new(Hold(reply))
                .config(config)
                .serve_connection(server),
        );
        client
            .write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n")
            .await
            .expect("preface");
        write_frame(&mut client, 4, 0, 0, &[]).await;
        if streaming {
            // POST, http, then literal path, authority, te and content-type.
            let mut headers = vec![0x83, 0x86];
            for (name, value) in [
                (":path", "/helloworld.Greeter/SayHello"),
                (":authority", "test"),
                ("te", "trailers"),
                ("content-type", "application/grpc"),
            ] {
                headers.push(0);
                for text in [name, value] {
                    headers.push(u8::try_from(text.len()).expect("short"));
                    headers.extend_from_slice(text.as_bytes());
                }
            }
            write_frame(&mut client, 1, 4, 1, &headers).await;
            write_frame(&mut client, 0, 1, 1, &[0; 5]).await;
        }
        client
    }

    /// Send one PING. `Ok` when it is acknowledged, else the GOAWAY payload.
    async fn ping(client: &mut DuplexStream) -> Result<(), Vec<u8>> {
        write_frame(client, 6, 0, 0, b"are you?").await;
        loop {
            let frame = read_frame(client).await;
            match (frame.kind, frame.flags) {
                (6, 1) => return Ok(()),
                (7, _) => return Err(frame.payload),
                _ => {}
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_closes_a_connection_that_pings_too_often() {
        let every = Duration::from_secs(60);
        let default = crate::ServerConfig::new();
        let permitted = default.permit_keep_alive_time(every);
        // (config, open stream, PINGs one minute apart before the GOAWAY)
        for (config, streaming, allowed) in [
            (default, true, Some(3)),
            (default, false, Some(3)),
            (permitted, true, None),
            (permitted, false, Some(3)),
            (permitted.permit_keep_alive_without_calls(true), false, None),
            (default.permit_keep_alive_time(Duration::ZERO), true, None),
        ] {
            let mut client = raw_client(config, streaming).await;
            let mut sent = 0;
            let closed = loop {
                match ping(&mut client).await {
                    Ok(()) if sent == 20 => break None,
                    Ok(()) => sent += 1,
                    Err(goaway) => break Some(goaway),
                }
                tokio::time::sleep(every).await;
            };
            assert_eq!(closed.as_ref().map(|_| sent), allowed, "{config:?}");
            if let Some(goaway) = closed {
                assert_eq!(&goaway[4..], b"\0\0\0\x0btoo_many_pings");
                let mut rest = Vec::new();
                client.read_to_end(&mut rest).await.expect("closed");
            }
        }
    }

    /// grpc-go and others measure bandwidth with a PING when DATA arrives. A
    /// reply that is already in the socket draws one PING after another while
    /// the server has nothing more to write.
    #[tokio::test(start_paused = true)]
    async fn bandwidth_probes_of_a_large_reply_are_not_keepalives() {
        let mut client = raw_call(crate::ServerConfig::new(), true, Some(60_000)).await;
        let (mut frames, mut bytes) = (0, 0);
        while bytes < 60_000 {
            let frame = read_frame(&mut client).await;
            if frame.kind == 0 {
                frames += 1;
                bytes += frame.payload.len();
            }
        }
        assert!(frames >= 4, "{frames} DATA frames");
        for probe in 0..=frames {
            assert_eq!(ping(&mut client).await, Ok(()), "probe {probe}");
        }
        // DATA accounts for no more, so the usual two strikes remain.
        for _ in 0..2 {
            assert_eq!(ping(&mut client).await, Ok(()));
        }
        ping(&mut client).await.expect_err("too many PINGs");
    }

    #[tokio::test(start_paused = true)]
    async fn output_forgives_early_pings() {
        // Settings, the reply headers and the trailers come from one call at a
        // time, and each call resets the count.
        let (client, server) = tokio::io::duplex(16 * 1024);
        struct Hello;
        impl crate::hello::Greeter for Hello {
            async fn say_hello(
                &self,
                _: Request<HelloRequest>,
            ) -> Result<crate::Response<HelloReply>, crate::Status> {
                Ok(crate::Response::new(HelloReply::default()))
            }
        }
        tokio::spawn(crate::hello::GreeterServer::new(Hello).serve_connection(server));
        let config = ChannelConfig::new()
            .keep_alive_interval(Duration::from_millis(400))
            .keep_alive_while_idle(true);
        let channel = Channel::from_io_with(client, "test", config).await;
        let greeter = crate::hello::GreeterClient::new(channel.expect("handshake"));
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            greeter
                .say_hello(Request::new(HelloRequest::default()))
                .await
                .expect("the connection stays open");
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
        greeter
            .say_hello(Request::new(HelloRequest::default()))
            .await
            .expect_err("four idle PINGs close it");
    }

    #[test]
    fn activity_wakes_the_adaptive_driver_and_clear_releases_its_parent() {
        #[derive(Default)]
        struct Counter(AtomicUsize);
        impl Wake for Counter {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let busy = Busy::new_for_adaptive_keepalive();
        let parent = Arc::new(Counter::default());
        let waker = Waker::from(Arc::clone(&parent));
        busy.register_keepalive(&waker);
        let lease = busy.start();
        assert_eq!(parent.0.load(Ordering::Relaxed), 1);
        busy.register_keepalive(&waker);
        drop(lease);
        assert_eq!(parent.0.load(Ordering::Relaxed), 2);
        busy.register_keepalive(&waker);
        assert_eq!(Arc::strong_count(&parent), 3);
        busy.clear_keepalive();
        assert_eq!(Arc::strong_count(&parent), 2);
    }

    #[tokio::test]
    async fn lease_tracks_outstanding_rpcs() {
        let busy = Busy::new();
        assert_eq!(busy.count(), 0);
        let a = busy.start();
        assert_eq!(busy.count(), 1);
        let b = busy.start();
        assert_eq!(busy.count(), 2);
        drop(a);
        assert_eq!(busy.count(), 1);
        drop(b);
        assert_eq!(busy.count(), 0);
    }
}
