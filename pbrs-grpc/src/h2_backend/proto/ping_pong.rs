use crate::h2_backend::codec::Codec;
use crate::h2_backend::frame::Ping;
use crate::h2_backend::proto::{self, PingPayload};
use crate::h2_backend::tracing;

use atomic_waker::AtomicWaker;
use bytes::Buf;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::AsyncWrite;
use tokio::time::Instant;

/// Acknowledges ping requests from the remote.
#[derive(Debug)]
pub(crate) struct PingPong {
    pending_ping: Option<PendingPing>,
    pending_pong: Option<PingPayload>,
    user_pings: Option<UserPingsRx>,
    /// No ping, pong, or user ping handle. `poll_ready` skips both sends.
    send_idle: bool,
    /// Counts abusive PINGs. Only servers set this.
    enforcement: Option<Box<PingEnforcement>>,
}

/// How often a client may send PINGs (gRFC A8).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PingPolicy {
    pub(crate) min_interval: Duration,
    pub(crate) without_streams: bool,
}

/// What a server had open and sent when a PING arrived.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PingLoad {
    /// Streams the peer has open.
    pub(crate) streams: usize,
    /// Counter of the frames queued for the peer.
    pub(crate) output: u32,
    /// Counter of the DATA frames written to the peer.
    pub(crate) data_frames: u32,
}

/// PINGs that arrived too early since the last output.
#[derive(Debug)]
struct PingEnforcement {
    policy: PingPolicy,
    last_valid: Option<Instant>,
    strikes: u8,
    /// Queued output at the last PING. Any output since then forgives.
    output: u32,
    /// DATA frames written at the last PING.
    data_frames: u32,
    /// Early PINGs that DATA still accounts for. Clients measure bandwidth
    /// with a PING when DATA arrives, so one reply that is written at once
    /// can draw several while it is being read.
    probes: u32,
}

impl PingEnforcement {
    /// Strikes tolerated before the connection closes.
    const MAX_STRIKES: u8 = 2;
    /// Most probes kept: 16 MiB of DATA in frames of the default size.
    const MAX_PROBES: u32 = 1024;
    /// Minimum interval without streams, like TCP keepalive.
    const IDLE_INTERVAL: Duration = Duration::from_secs(2 * 60 * 60);

    /// Whether the peer may stay connected after this PING.
    fn permit(&mut self, now: Instant, load: PingLoad) -> bool {
        let written = load.data_frames.wrapping_sub(self.data_frames);
        self.data_frames = load.data_frames;
        self.probes = self.probes.saturating_add(written).min(Self::MAX_PROBES);
        if self.output != load.output {
            self.output = load.output;
            self.last_valid = None;
            self.strikes = 0;
        }
        let interval = if load.streams == 0 && !self.policy.without_streams {
            Self::IDLE_INTERVAL
        } else {
            self.policy.min_interval
        };
        if self
            .last_valid
            .is_some_and(|last| now.duration_since(last) < interval)
        {
            if self.probes > 0 {
                self.probes -= 1;
                return true;
            }
            self.strikes += 1;
            return self.strikes <= Self::MAX_STRIKES;
        }
        self.last_valid = Some(now);
        true
    }
}

#[derive(Debug)]
pub(crate) struct UserPings(Arc<UserPingsInner>);

#[derive(Debug)]
struct UserPingsRx(Arc<UserPingsInner>);

#[derive(Debug)]
struct UserPingsInner {
    state: AtomicUsize,
    /// Task to wake up the main `Connection`.
    ping_task: AtomicWaker,
    /// Task to wake up `share::PingPong::poll_pong`.
    pong_task: AtomicWaker,
    /// DATA arrived after the last PONG.
    data: AtomicBool,
}

#[derive(Debug)]
struct PendingPing {
    payload: PingPayload,
    sent: bool,
}

/// Status returned from `PingPong::recv_ping`.
#[derive(Debug)]
pub(crate) enum ReceivedPing {
    MustAck,
    Unknown,
    Shutdown,
}

/// No user ping pending.
const USER_STATE_EMPTY: usize = 0;
/// User has called `send_ping`, but PING hasn't been written yet.
const USER_STATE_PENDING_PING: usize = 1;
/// User PING has been written, waiting for PONG.
const USER_STATE_PENDING_PONG: usize = 2;
/// We've received user PONG, waiting for user to `poll_pong`.
const USER_STATE_RECEIVED_PONG: usize = 3;
/// The connection is closed.
const USER_STATE_CLOSED: usize = 4;

// ===== impl PingPong =====

impl PingPong {
    pub(crate) fn new() -> Self {
        PingPong {
            pending_ping: None,
            pending_pong: None,
            user_pings: None,
            send_idle: true,
            enforcement: None,
        }
    }

    pub(crate) fn enforce(&mut self, policy: PingPolicy) {
        self.enforcement = Some(Box::new(PingEnforcement {
            policy,
            last_valid: None,
            strikes: 0,
            output: 0,
            data_frames: 0,
            probes: 0,
        }));
    }

    /// Whether the peer may send another PING now. `load` is read only
    /// if a policy is set.
    pub(crate) fn permits_ping(&mut self, load: impl FnOnce() -> PingLoad) -> bool {
        let Some(enforcement) = &mut self.enforcement else {
            return true;
        };
        enforcement.permit(Instant::now(), load())
    }

    #[inline]
    pub(crate) fn is_send_idle(&self) -> bool {
        self.send_idle
    }

    pub(crate) fn has_pending_pong(&self) -> bool {
        self.pending_pong.is_some()
    }

    fn note_ping_change(&mut self) {
        self.send_idle = self.pending_ping.is_none()
            && self.pending_pong.is_none()
            && self.user_pings.is_none();
    }

    /// Can only be called once. If called a second time, returns `None`.
    pub(crate) fn take_user_pings(&mut self) -> Option<UserPings> {
        if self.user_pings.is_some() {
            return None;
        }

        let user_pings = Arc::new(UserPingsInner {
            state: AtomicUsize::new(USER_STATE_EMPTY),
            ping_task: AtomicWaker::new(),
            pong_task: AtomicWaker::new(),
            data: AtomicBool::new(true),
        });
        self.user_pings = Some(UserPingsRx(user_pings.clone()));
        self.note_ping_change();
        Some(UserPings(user_pings))
    }

    /// Record that the peer sent DATA. See [`UserPings::data_since_pong`].
    #[inline]
    pub(crate) fn note_data(&self) {
        if let Some(users) = &self.user_pings {
            users.0.data.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn ping_shutdown(&mut self) {
        assert!(self.pending_ping.is_none());

        self.pending_ping = Some(PendingPing {
            payload: Ping::SHUTDOWN,
            sent: false,
        });
        self.note_ping_change();
    }

    /// Process a ping
    pub(crate) fn recv_ping(&mut self, ping: Ping) -> ReceivedPing {
        // The caller should always check that `send_pongs` returns ready before
        // calling `recv_ping`.
        assert!(self.pending_pong.is_none());

        if ping.is_ack() {
            if let Some(pending) = self.pending_ping.take() {
                if &pending.payload == ping.payload() {
                    assert_eq!(
                        &pending.payload,
                        &Ping::SHUTDOWN,
                        "pending_ping should be for shutdown",
                    );
                    tracing::trace!("recv PING SHUTDOWN ack");
                    self.note_ping_change();
                    return ReceivedPing::Shutdown;
                }

                // if not the payload we expected, put it back.
                self.pending_ping = Some(pending);
            }

            if let Some(ref users) = self.user_pings {
                if ping.payload() == &Ping::USER && users.receive_pong() {
                    tracing::trace!("recv PING USER ack");
                    self.note_ping_change();
                    return ReceivedPing::Unknown;
                }
            }

            // else we were acked a ping we didn't send?
            // The spec doesn't require us to do anything about this,
            // so for resiliency, just ignore it for now.
            tracing::warn!("recv PING ack that we never sent: {:?}", ping);
            self.note_ping_change();
            ReceivedPing::Unknown
        } else {
            // Save the ping's payload to be sent as an acknowledgement.
            self.pending_pong = Some(ping.into_payload());
            self.note_ping_change();
            ReceivedPing::MustAck
        }
    }

    /// Send any pending pongs.
    #[inline]
    pub(crate) fn send_pending_pong<T, B>(
        &mut self,
        cx: &mut Context,
        dst: &mut Codec<T, B>,
    ) -> Poll<io::Result<()>>
    where
        T: AsyncWrite + Unpin,
        B: Buf,
    {
        if self.pending_pong.is_none() {
            return Poll::Ready(Ok(()));
        }
        self.send_pending_pong_cold(cx, dst)
    }

    #[cold]
    #[inline(never)]
    fn send_pending_pong_cold<T, B>(
        &mut self,
        cx: &mut Context,
        dst: &mut Codec<T, B>,
    ) -> Poll<io::Result<()>>
    where
        T: AsyncWrite + Unpin,
        B: Buf,
    {
        if let Some(pong) = self.pending_pong.take() {
            if !dst.poll_ready(cx)?.is_ready() {
                self.pending_pong = Some(pong);
                return Poll::Pending;
            }

            dst.buffer(Ping::pong(pong).into())
                .expect("invalid pong frame");
        }

        self.note_ping_change();
        Poll::Ready(Ok(()))
    }

    /// Send any pending pings.
    pub(crate) fn send_pending_ping<T, B>(
        &mut self,
        cx: &mut Context,
        dst: &mut Codec<T, B>,
    ) -> Poll<io::Result<()>>
    where
        T: AsyncWrite + Unpin,
        B: Buf,
    {
        if let Some(ref mut ping) = self.pending_ping {
            if !ping.sent {
                if !dst.poll_ready(cx)?.is_ready() {
                    return Poll::Pending;
                }

                dst.buffer(Ping::new(ping.payload).into())
                    .expect("invalid ping frame");
                ping.sent = true;
            }
        } else if let Some(ref users) = self.user_pings {
            if users.0.state.load(Ordering::Acquire) == USER_STATE_PENDING_PING {
                if !dst.poll_ready(cx)?.is_ready() {
                    return Poll::Pending;
                }

                dst.buffer(Ping::new(Ping::USER).into())
                    .expect("invalid ping frame");
                users
                    .0
                    .state
                    .store(USER_STATE_PENDING_PONG, Ordering::Release);
            } else {
                users.0.ping_task.register(cx.waker());
            }
        }

        self.note_ping_change();
        Poll::Ready(Ok(()))
    }
}

impl ReceivedPing {
    pub(crate) fn is_shutdown(&self) -> bool {
        matches!(*self, Self::Shutdown)
    }
}

// ===== impl UserPings =====

impl UserPings {
    pub(crate) fn send_ping(&self) -> Result<(), Option<proto::Error>> {
        let prev = self
            .0
            .state
            .compare_exchange(
                USER_STATE_EMPTY,        // current
                USER_STATE_PENDING_PING, // new
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .unwrap_or_else(|v| v);

        match prev {
            USER_STATE_EMPTY => {
                self.0.ping_task.wake();
                Ok(())
            }
            USER_STATE_CLOSED => Err(Some(broken_pipe().into())),
            _ => {
                // Was already pending, user error!
                Err(None)
            }
        }
    }

    /// Whether DATA followed the last PONG. The peer wrote it after it read
    /// the PING before, which resets its count of early PINGs. A server may
    /// close the connection on PINGs that come more often.
    pub(crate) fn data_since_pong(&self) -> bool {
        self.0.data.load(Ordering::Relaxed)
    }

    pub(crate) fn poll_pong(&self, cx: &mut Context) -> Poll<Result<(), proto::Error>> {
        // Must register before checking state, in case state were to change
        // before we could register, and then the ping would just be lost.
        self.0.pong_task.register(cx.waker());
        let prev = self
            .0
            .state
            .compare_exchange(
                USER_STATE_RECEIVED_PONG, // current
                USER_STATE_EMPTY,         // new
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .unwrap_or_else(|v| v);

        match prev {
            USER_STATE_RECEIVED_PONG => Poll::Ready(Ok(())),
            USER_STATE_CLOSED => Poll::Ready(Err(broken_pipe().into())),
            _ => Poll::Pending,
        }
    }
}

// ===== impl UserPingsRx =====

impl UserPingsRx {
    fn receive_pong(&self) -> bool {
        let prev = self
            .0
            .state
            .compare_exchange(
                USER_STATE_PENDING_PONG,  // current
                USER_STATE_RECEIVED_PONG, // new
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .unwrap_or_else(|v| v);

        if prev == USER_STATE_PENDING_PONG {
            self.0.data.store(false, Ordering::Relaxed);
            self.0.pong_task.wake();
            true
        } else {
            false
        }
    }
}

impl Drop for UserPingsRx {
    fn drop(&mut self) {
        self.0.state.store(USER_STATE_CLOSED, Ordering::Release);
        self.0.pong_task.wake();
    }
}

fn broken_pipe() -> io::Error {
    io::ErrorKind::BrokenPipe.into()
}
