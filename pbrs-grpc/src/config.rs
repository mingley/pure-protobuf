//! Transport tuning and resource caps for servers and channels.

use crate::compression::{Codec, CompressionAlgorithm};
use crate::limits::MessageLimits;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::time::Duration;

mod shared;

// Clamp at configuration time so the reported cap matches admission and
// oversized settings never reach Tokio's panicking semaphore constructor.
pub(crate) fn semaphore_limit(n: usize) -> usize {
    n.min(tokio::sync::Semaphore::MAX_PERMITS)
}

/// HTTP/2 receive credit shared by all streams on a connection, 16 MiB.
pub const DEFAULT_WINDOW_SIZE: u32 = 16 * 1024 * 1024;

/// HTTP/2 receive credit per stream, 8 MiB.
///
/// A 4 MiB message fits without waiting for more credit. One unread stream
/// leaves half the connection window available for other calls.
pub const DEFAULT_STREAM_WINDOW_SIZE: u32 = DEFAULT_WINDOW_SIZE / 2;

/// Default adaptive-window starting point: the RFC 9113 initial window.
pub const DEFAULT_ADAPTIVE_WINDOW_INITIAL_SIZE: u32 = 65_535;

/// Default adaptive-window cap: 16 MiB.
pub const DEFAULT_ADAPTIVE_WINDOW_MAX_SIZE: u32 = DEFAULT_WINDOW_SIZE;

/// Default HTTP/2 `SETTINGS_MAX_FRAME_SIZE`: 1 MiB of payload and 64 KiB for
/// the headers and small fields around it, so that such a message arrives in
/// one piece.
pub const DEFAULT_MAX_FRAME_SIZE: u32 = (1024 + 64) * 1024;

/// Default HTTP/2 `SETTINGS_MAX_CONCURRENT_STREAMS`: 256 in-flight RPCs.
pub const DEFAULT_MAX_CONCURRENT_STREAMS: u32 = 256;

/// Default HTTP/2 send buffer per stream: 1 MiB.
pub const DEFAULT_MAX_SEND_BUFFER_SIZE: usize = 1024 * 1024;

/// Default HTTP/2 `SETTINGS_MAX_HEADER_LIST_SIZE`: 16 KiB of metadata.
///
/// Caps how much header material a peer can force the HPACK decoder to
/// materialise per RPC.
pub const DEFAULT_MAX_HEADER_LIST_SIZE: u32 = 16 * 1024;

/// Default HTTP/2 `SETTINGS_HEADER_TABLE_SIZE`: 4096 octets.
///
/// HPACK dynamic table. Distinct from [`DEFAULT_MAX_HEADER_LIST_SIZE`]
/// (`SETTINGS_MAX_HEADER_LIST_SIZE`, uncompressed header-block cap).
pub const DEFAULT_HEADER_TABLE_SIZE: u32 = 4096;

/// Smallest default per-connection HTTP/2 DATA framing budget: 25,600
/// overhead units. The default grows with the limits a configuration
/// already grants its peer: half the connection window, or 256 units for
/// each of up to 1,024 concurrent streams, whichever is larger.
///
/// On tracked streams, nonempty, non-final DATA smaller than 256 payload
/// bytes consumes this budget unless admitted to the default client response
/// reserve. Queued charges return when read or cleared; larger non-final DATA
/// can replenish it. Empty non-final DATA has a separate lifetime cap. See
/// [`ChannelConfig::data_frame_budget`] for the reserve. This is not a
/// total-memory or frame-rate bound.
pub const DEFAULT_DATA_FRAME_BUDGET: usize = 25_600;

/// Default queue depth between a client-streaming caller and the wire.
///
/// Only outbound streams are queued; received streams are decoded on the
/// reading task.
pub const DEFAULT_STREAM_BUFFER: usize = 16;

/// Shortest interval at which a server accepts client keepalive PINGs.
/// Default 5 min, as in gRFC A8.
pub const DEFAULT_PERMIT_KEEP_ALIVE_TIME: Duration = Duration::from_secs(5 * 60);

/// How long to wait for a keepalive PING acknowledgement. Default 20 s.
pub const DEFAULT_KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a client dial or a server TLS/HTTP/2 preface may take. Default 20 s.
///
/// Covers TCP (or Unix) connect, optional TLS, and the peer's HTTP/2
/// SETTINGS. A peer that accepts the socket and never speaks is dropped
/// instead of hanging the caller forever.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Default outbound gzip deflate level: 1 (`flate2` fast).
///
/// At gRPC message sizes the extra CPU of higher levels often costs more
/// latency than the saved bytes buy back. 0 stores; 9 is best.
pub const DEFAULT_GZIP_COMPRESSION_LEVEL: u32 = 1;

/// Default time for in-flight RPCs to finish after shutdown, maximum
/// connection age or idle timeout.
pub const DEFAULT_MAX_CONNECTION_AGE_GRACE: Duration = Duration::from_secs(10);

/// HTTP/2 rapid-reset cap: remotely-reset streams waiting in the accept queue.
///
/// A peer that opens streams and immediately `RST_STREAM`s them sits in that
/// queue until accepted; exceeding this is `ENHANCE_YOUR_CALM` and the
/// connection is dropped. A client may cancel every call it has open at once,
/// so an endpoint that allows more streams than this gets a higher default,
/// up to 1,024.
pub const DEFAULT_MAX_PENDING_ACCEPT_RESET_STREAMS: usize = DEFAULT_MAX_CONCURRENT_STREAMS as usize;

/// HTTP/2 protocol-error RST cap: locally-reset streams after an invalid frame.
///
/// h2's default, set explicitly. A peer that forces protocol-error RSTs
/// (invalid frames) increments this count; exceeding it is
/// `ENHANCE_YOUR_CALM` and the connection is dropped. Distinct from
/// [`DEFAULT_MAX_PENDING_ACCEPT_RESET_STREAMS`] (rapid reset, remote RSTs).
pub const DEFAULT_MAX_LOCAL_ERROR_RESET_STREAMS: usize = 1024;

/// HTTP/2 locally-reset stream-ID memory: how many reset IDs this endpoint
/// remembers so late frames are ignored (RFC 9113).
///
/// h2's default, set explicitly. When the cap is reached, the oldest ID
/// is purged from memory, not `ENHANCE_YOUR_CALM`. DATA on a purged ID is
/// dropped. Distinct from
/// [`DEFAULT_MAX_PENDING_ACCEPT_RESET_STREAMS`] (rapid reset, remote RSTs)
/// and [`DEFAULT_MAX_LOCAL_ERROR_RESET_STREAMS`] (protocol-error RSTs we
/// send). Zero is allowed.
pub const DEFAULT_MAX_CONCURRENT_RESET_STREAMS: usize = 50;

/// HTTP/2 locally-reset stream-ID memory duration: how long reset IDs
/// this endpoint remembers so late frames are ignored (RFC 9113).
///
/// h2's default, set explicitly. After this duration the ID is forgotten,
/// not `ENHANCE_YOUR_CALM`. DATA on a forgotten ID is dropped. Distinct from [`DEFAULT_MAX_CONCURRENT_RESET_STREAMS`]
/// (how many IDs). Zero is allowed.
pub const DEFAULT_RESET_STREAM_DURATION: Duration = Duration::from_secs(1);

/// The per-stream settings the wire layer needs: message caps plus how much
/// each stream will buffer before a write waits for flow control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wire {
    pub(crate) limits: MessageLimits,
    pub(crate) send_buffer: usize,
    /// Inflate inbound gzip and deflate. Default on;
    /// [`ServerConfig::accept_compressed`] /
    /// [`ChannelConfig::accept_compressed`]`(false)` opts out.
    pub(crate) accept_gzip: bool,
    /// Coding for outbound compressed frames. From
    /// [`ServerConfig::compression_codec`] /
    /// [`ChannelConfig::compression_codec`]; default gzip.
    pub(crate) send_codec: CompressionAlgorithm,
    /// Deflate effort for outbound compressed frames. Default 1.
    pub(crate) gzip_level: u32,
}

/// Both endpoints send the same HTTP/2 settings by default. Stream credit
/// limits a single call and connection credit is shared across all calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Http2Settings {
    pub(crate) initial_stream_window_size: u32,
    pub(crate) initial_connection_window_size: u32,
    pub(crate) adaptive_window: bool,
    pub(crate) adaptive_initial_window_size: u32,
    pub(crate) adaptive_max_window_size: u32,
    pub(crate) max_frame_size: u32,
    pub(crate) max_concurrent_streams: u32,
    pub(crate) max_send_buffer_size: usize,
    pub(crate) max_header_list_size: u32,
    pub(crate) header_table_size: u32,
    /// `None` derives the budget from the other limits.
    pub(crate) data_frame_budget: Option<usize>,
    /// `None` follows the stream limit.
    pub(crate) max_pending_accept_reset_streams: Option<usize>,
    pub(crate) max_local_error_reset_streams: usize,
    pub(crate) max_concurrent_reset_streams: usize,
    pub(crate) reset_stream_duration: Duration,
    pub(crate) keep_alive_interval: Option<Duration>,
    pub(crate) keep_alive_timeout: Duration,
}

impl Default for Http2Settings {
    fn default() -> Self {
        Self {
            initial_stream_window_size: DEFAULT_STREAM_WINDOW_SIZE,
            initial_connection_window_size: DEFAULT_WINDOW_SIZE,
            adaptive_window: false,
            adaptive_initial_window_size: DEFAULT_ADAPTIVE_WINDOW_INITIAL_SIZE,
            adaptive_max_window_size: DEFAULT_ADAPTIVE_WINDOW_MAX_SIZE,
            max_frame_size: DEFAULT_MAX_FRAME_SIZE,
            max_concurrent_streams: DEFAULT_MAX_CONCURRENT_STREAMS,
            max_send_buffer_size: DEFAULT_MAX_SEND_BUFFER_SIZE,
            max_header_list_size: DEFAULT_MAX_HEADER_LIST_SIZE,
            header_table_size: DEFAULT_HEADER_TABLE_SIZE,
            data_frame_budget: None,
            max_pending_accept_reset_streams: None,
            max_local_error_reset_streams: DEFAULT_MAX_LOCAL_ERROR_RESET_STREAMS,
            max_concurrent_reset_streams: DEFAULT_MAX_CONCURRENT_RESET_STREAMS,
            reset_stream_duration: DEFAULT_RESET_STREAM_DURATION,
            keep_alive_interval: None,
            keep_alive_timeout: DEFAULT_KEEP_ALIVE_TIMEOUT,
        }
    }
}

/// Streams counted towards the default framing and reset budgets. A
/// configuration that allows more still shares this allowance.
const BUDGET_STREAMS: u32 = 1024;

/// Covers the bookkeeping for one queued DATA event.
const DATA_EVENT_UNITS: usize = 256;

impl Http2Settings {
    /// A peer inside its stream and window limits must not exhaust the
    /// default. Queued event bookkeeping then stays within half of the
    /// payload memory which the connection window already permits.
    pub(crate) fn data_budget(&self) -> usize {
        self.data_frame_budget.unwrap_or_else(|| {
            let window = if self.adaptive_window {
                self.adaptive_max_window_size
            } else {
                self.initial_connection_window_size
            };
            let streams = self.max_concurrent_streams.min(BUDGET_STREAMS);
            DEFAULT_DATA_FRAME_BUDGET
                .max(window as usize / 2)
                .max(streams as usize * DATA_EVENT_UNITS)
        })
    }

    /// A client that cancels all of its calls must not look like an attack.
    pub(crate) fn pending_accept_resets(&self) -> usize {
        self.max_pending_accept_reset_streams.unwrap_or_else(|| {
            let streams = self.max_concurrent_streams.min(BUDGET_STREAMS);
            DEFAULT_MAX_PENDING_ACCEPT_RESET_STREAMS.max(streams as usize)
        })
    }

    /// How much input a peer can always have in flight on one stream. Adaptive
    /// windows start too small to promise anything.
    pub(crate) fn steady_receive_window(&self) -> u32 {
        if self.adaptive_window {
            0
        } else {
            self.initial_stream_window_size
                .min(self.initial_connection_window_size)
        }
    }

    pub(crate) fn adaptive_flow_control(&self) -> Option<crate::bdp::Config> {
        self.adaptive_window.then(|| {
            crate::bdp::Config::new(
                self.adaptive_initial_window_size,
                self.adaptive_max_window_size,
                self.keep_alive_interval,
                self.keep_alive_timeout,
            )
        })
    }
}

/// HTTP/2 and resource settings for a server.
///
/// Set connection and RPC admission caps for the expected workload.
///
/// ```
/// use pbrs_grpc::ServerConfig;
///
/// let config = ServerConfig::new()
///     .max_decoding_message_size(1024 * 1024)
///     .max_concurrent_streams(1024);
/// assert_eq!(config.limits().max_decoding(), Some(1024 * 1024));
/// assert_eq!(config.concurrent_streams(), 1024);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    limits: MessageLimits,
    http2: Http2Settings,
    tcp_nodelay: bool,
    tcp_keepalive: Option<Duration>,
    tcp_keepalive_interval: Option<Duration>,
    tcp_keepalive_retries: Option<NonZeroU32>,
    handshake_timeout: Duration,
    permit_keep_alive_time: Duration,
    permit_keep_alive_without_calls: bool,
    max_connection_age: Option<Duration>,
    max_connection_idle: Option<Duration>,
    max_connection_age_grace: Duration,
    timeout: Option<Duration>,
    max_concurrent_connections: Option<usize>,
    max_concurrent_rpcs: Option<usize>,
    send_compressed: bool,
    accept_compressed: bool,
    gzip_compression_level: u32,
    compression_codec: Codec,
    compression_algorithm: CompressionAlgorithm,
    #[cfg(feature = "grpc-web")]
    grpc_web_cors: crate::web::CorsPolicy,
    #[cfg(feature = "grpc-web")]
    grpc_web_response_cors: bool,
    /// Settings a caller chose, so a mounted service can keep them.
    chosen: Chosen,
}

/// Which settings were set explicitly.
///
/// A router needs this to tell "this service wants 4 MiB" from "nobody asked".
/// It does not change what a configuration means on its own, so it takes no
/// part in equality.
#[derive(Clone, Copy, Default)]
struct Chosen(u64);

/// Settings that each mounted service can have for itself.
impl Chosen {
    const MAX_DECODING: Self = Self(1);
    const MAX_ENCODING: Self = Self(1 << 1);
    const TIMEOUT: Self = Self(1 << 2);
    const MAX_CONCURRENT_RPCS: Self = Self(1 << 3);
    const SEND_COMPRESSED: Self = Self(1 << 4);
    const ACCEPT_COMPRESSED: Self = Self(1 << 5);
    const GZIP_LEVEL: Self = Self(1 << 6);
    const CODING: Self = Self(1 << 7);
    const FRAME_LIMITS: Self = Self(1 << 8);
    const MAX_SEND_BUFFER_SIZE: Self = Self(1 << 9);
    const PER_RPC: Self = Self((1 << 10) - 1);

    // Not settings of a `ServerConfig`. `Server` sets them on what it reports
    // to a router, which has to refuse them.
    const EXECUTOR: Self = Self(1 << 10);
    const BYTE_BUDGET: Self = Self(1 << 11);
    const PER_MOUNT: Self = Self((1 << 12) - 1);

    fn has(self, setting: Self) -> bool {
        self.0 & setting.0 != 0
    }

    fn add(&mut self, setting: Self) {
        self.0 |= setting.0;
    }
}

/// Settings of a whole connection. A service that shares the connection with
/// others cannot have its own.
macro_rules! connection_settings {
    ($($name:ident = $bit:literal, $setter:literal: $($field:ident).+;)*) => {
        impl Chosen {
            $(pub(super) const $name: Self = Self(1 << $bit);)*
        }

        impl ServerConfig {
            /// `base` with the connection settings chosen on `self`.
            pub(crate) fn connection_settings_over(self, base: Self) -> Self {
                let mut merged = base;
                $(if self.chosen.has(Chosen::$name) {
                    merged.$($field).+ = self.$($field).+;
                    merged.chosen.add(Chosen::$name);
                })*
                merged
            }

            /// Names of settings chosen here that `server` would override.
            fn connection_conflicts(&self, server: &Self) -> Vec<&'static str> {
                let mut names = Vec::new();
                $(if self.chosen.has(Chosen::$name) && self.$($field).+ != server.$($field).+ {
                    names.push($setter);
                })*
                names
            }
        }
    };
}

connection_settings! {
    STREAM_WINDOW = 12, "initial_stream_window_size": http2.initial_stream_window_size;
    CONNECTION_WINDOW = 13, "initial_connection_window_size": http2.initial_connection_window_size;
    ADAPTIVE_WINDOW = 14, "adaptive_window": http2.adaptive_window;
    ADAPTIVE_INITIAL = 15, "adaptive_window_initial_size": http2.adaptive_initial_window_size;
    ADAPTIVE_MAX = 16, "adaptive_window_max_size": http2.adaptive_max_window_size;
    MAX_FRAME_SIZE = 17, "max_frame_size": http2.max_frame_size;
    MAX_CONCURRENT_STREAMS = 18, "max_concurrent_streams": http2.max_concurrent_streams;
    MAX_HEADER_LIST_SIZE = 19, "max_header_list_size": http2.max_header_list_size;
    HEADER_TABLE_SIZE = 20, "header_table_size": http2.header_table_size;
    DATA_FRAME_BUDGET = 21, "data_frame_budget": http2.data_frame_budget;
    PENDING_ACCEPT_RESETS = 22, "max_pending_accept_reset_streams": http2.max_pending_accept_reset_streams;
    LOCAL_ERROR_RESETS = 23, "max_local_error_reset_streams": http2.max_local_error_reset_streams;
    CONCURRENT_RESETS = 24, "max_concurrent_reset_streams": http2.max_concurrent_reset_streams;
    RESET_STREAM_DURATION = 25, "reset_stream_duration": http2.reset_stream_duration;
    KEEP_ALIVE_INTERVAL = 26, "keep_alive_interval": http2.keep_alive_interval;
    KEEP_ALIVE_TIMEOUT = 27, "keep_alive_timeout": http2.keep_alive_timeout;
    TCP_NODELAY = 28, "tcp_nodelay": tcp_nodelay;
    TCP_KEEPALIVE = 29, "tcp_keepalive": tcp_keepalive;
    TCP_KEEPALIVE_INTERVAL = 30, "tcp_keepalive_interval": tcp_keepalive_interval;
    TCP_KEEPALIVE_RETRIES = 31, "tcp_keepalive_retries": tcp_keepalive_retries;
    HANDSHAKE_TIMEOUT = 32, "handshake_timeout": handshake_timeout;
    PERMIT_KEEP_ALIVE_TIME = 33, "permit_keep_alive_time": permit_keep_alive_time;
    PERMIT_WITHOUT_CALLS = 34, "permit_keep_alive_without_calls": permit_keep_alive_without_calls;
    MAX_CONNECTION_AGE = 35, "max_connection_age": max_connection_age;
    MAX_CONNECTION_IDLE = 36, "max_connection_idle": max_connection_idle;
    MAX_CONNECTION_AGE_GRACE = 37, "max_connection_age_grace": max_connection_age_grace;
    MAX_CONCURRENT_CONNECTIONS = 38, "max_concurrent_connections": max_concurrent_connections;
}

#[cfg(feature = "grpc-web")]
impl Chosen {
    const GRPC_WEB: Self = Self(1 << 39);
}

impl PartialEq for Chosen {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Chosen {}

impl std::fmt::Debug for Chosen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            limits: MessageLimits::default(),
            http2: Http2Settings::default(),
            tcp_nodelay: true,
            tcp_keepalive: None,
            tcp_keepalive_interval: None,
            tcp_keepalive_retries: None,
            handshake_timeout: DEFAULT_CONNECT_TIMEOUT,
            permit_keep_alive_time: DEFAULT_PERMIT_KEEP_ALIVE_TIME,
            permit_keep_alive_without_calls: false,
            max_connection_age: None,
            max_connection_idle: None,
            max_connection_age_grace: DEFAULT_MAX_CONNECTION_AGE_GRACE,
            timeout: None,
            max_concurrent_connections: None,
            max_concurrent_rpcs: None,
            send_compressed: false,
            accept_compressed: true,
            gzip_compression_level: DEFAULT_GZIP_COMPRESSION_LEVEL,
            compression_codec: Codec::default(),
            compression_algorithm: CompressionAlgorithm::default(),
            #[cfg(feature = "grpc-web")]
            grpc_web_cors: crate::web::CorsPolicy::DenyAll,
            #[cfg(feature = "grpc-web")]
            grpc_web_response_cors: false,
            chosen: Chosen::default(),
        }
    }
}

impl ServerConfig {
    /// Safe defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Allow gRPC-Web CORS preflight requests from any origin.
    ///
    /// Preflight denies all origins by default. With
    /// [`Self::grpc_web_cors_response_headers`] enabled, this policy also
    /// supplies default response headers. Native gRPC does not use CORS.
    #[cfg(feature = "grpc-web")]
    #[must_use]
    pub fn grpc_web_allow_any_origin(mut self) -> Self {
        self.grpc_web_cors = crate::web::CorsPolicy::AllowAny;
        self.chosen.add(Chosen::GRPC_WEB);
        self
    }

    /// Allow gRPC-Web CORS preflight requests from one static origin.
    ///
    /// Preflight denies all origins by default. With
    /// [`Self::grpc_web_cors_response_headers`] enabled, this policy also
    /// supplies default response headers. Native gRPC does not use CORS.
    #[cfg(feature = "grpc-web")]
    #[must_use]
    pub fn grpc_web_allow_origin(mut self, origin: &'static str) -> Self {
        self.grpc_web_cors = crate::web::CorsPolicy::AllowOrigin(origin);
        self.chosen.add(Chosen::GRPC_WEB);
        self
    }

    /// Configured gRPC-Web CORS policy.
    #[cfg(feature = "grpc-web")]
    #[must_use]
    pub fn grpc_web_cors(&self) -> crate::web::CorsPolicy {
        self.grpc_web_cors
    }

    /// Enable policy-derived CORS headers on gRPC-Web responses.
    ///
    /// Disabled by default, so existing response metadata and CORS proxies
    /// retain their behavior. When enabled, application-supplied allow-origin
    /// and expose-headers metadata remains authoritative. An application
    /// allow-origin prevents automatic exposure. This does not enable
    /// credentialed cross-origin requests.
    #[cfg(feature = "grpc-web")]
    #[must_use]
    pub fn grpc_web_cors_response_headers(mut self, enabled: bool) -> Self {
        self.grpc_web_response_cors = enabled;
        self.chosen.add(Chosen::GRPC_WEB);
        self
    }

    #[cfg(feature = "grpc-web")]
    pub(crate) fn grpc_web_cors_response_headers_enabled(&self) -> bool {
        self.grpc_web_response_cors
    }

    /// Set HTTP/2 `SETTINGS_MAX_CONCURRENT_STREAMS`. Default 256.
    ///
    /// The peer waits before opening additional streams on this connection.
    /// [`Self::max_concurrent_rpcs`] controls application RPC admission.
    #[must_use]
    pub fn max_concurrent_streams(mut self, streams: u32) -> Self {
        self.http2.max_concurrent_streams = streams;
        self.chosen.add(Chosen::MAX_CONCURRENT_STREAMS);
        self
    }

    /// Set the per-connection framing budget for inbound DATA on tracked streams.
    ///
    /// A nonempty frame smaller than 256 bytes consumes `256 - size` units;
    /// a larger frame adds `size - 256` units, up to the budget. Final DATA is
    /// not charged. Empty non-final frames have a separate per-connection
    /// lifetime limit.
    ///
    /// The default is half the connection window (the maximum window with
    /// adaptive flow control), and at least 25,600 units or 256 units for each
    /// of up to 1,024 concurrent streams. With the default limits that is
    /// 8 MiB. Setting a budget here replaces the derived value whatever the
    /// window. Exceeding the budget closes the connection
    /// with `ENHANCE_YOUR_CALM` (`too_many_data_frames`). Queued and discarded
    /// frames share the budget. A successful read of nonempty DATA smaller
    /// than 256 bytes, including a final frame, can credit up to `256 - size`
    /// units of previously discarded charges. This uses overhead units, not
    /// one frame or payload byte per read. Clearing a queue returns only its
    /// queued charges.
    ///
    /// A small frame can still be rejected if the shared budget is insufficient
    /// before a read. Continued reads or large non-final frames can renew
    /// allowance, so this is not a nonempty-frame rate or lifetime limit. The
    /// budget does not bound total memory. Untracked DATA above the local
    /// GOAWAY cutoff bypasses this budget.
    #[must_use]
    pub fn data_frame_budget(mut self, bytes: usize) -> Self {
        self.http2.data_frame_budget = Some(bytes);
        self.chosen.add(Chosen::DATA_FRAME_BUDGET);
        self
    }

    /// Send an HTTP/2 PING every `interval` so a dead peer is noticed before
    /// the next RPC. Disabled by default. Intervals below 1 ms are raised to 1 ms.
    ///
    /// This is not TCP keepalive. PINGs run on Unix sockets and TLS
    /// (including mTLS); they do not reset [`Self::max_connection_idle`]
    /// (idle is outstanding RPCs, not bytes on the wire) and they do not
    /// postpone [`Self::max_connection_age`] (age is wall-clock from
    /// accept). For `SO_KEEPALIVE`
    /// on TCP sockets, see [`Self::tcp_keepalive`]. Applies to every call
    /// shape. [`Self::permit_keep_alive_time`] limits the PINGs that clients
    /// send.
    #[must_use]
    pub fn keep_alive_interval(mut self, interval: Duration) -> Self {
        self.http2.keep_alive_interval = Some(interval.max(Duration::from_millis(1)));
        self.chosen.add(Chosen::KEEP_ALIVE_INTERVAL);
        self
    }

    /// Set the shortest interval at which clients may send PINGs. Default 5
    /// min, as in gRFC A8. Zero permits any rate.
    ///
    /// The third PING that arrives too early closes the connection with GOAWAY
    /// `ENHANCE_YOUR_CALM` and `too_many_pings`, which fails its RPCs. Any
    /// response headers or messages in between start the count again. Each DATA
    /// frame sent also allows one PING, because clients such as grpc-go
    /// measure bandwidth when data arrives. Set this at or below the interval
    /// of clients that send keepalives.
    #[must_use]
    pub fn permit_keep_alive_time(mut self, interval: Duration) -> Self {
        self.permit_keep_alive_time = interval;
        self.chosen.add(Chosen::PERMIT_KEEP_ALIVE_TIME);
        self
    }

    /// Permit PINGs at [`Self::permit_keep_alive_time`] while the connection
    /// has no active RPC. Default `false`, which permits one every two hours.
    #[must_use]
    pub fn permit_keep_alive_without_calls(mut self, permit: bool) -> Self {
        self.permit_keep_alive_without_calls = permit;
        self.chosen.add(Chosen::PERMIT_WITHOUT_CALLS);
        self
    }

    /// Shortest permitted interval between client PINGs. See
    /// [`Self::permit_keep_alive_time`].
    #[must_use]
    pub fn permitted_keep_alive_time(self) -> Duration {
        self.permit_keep_alive_time
    }

    /// Whether clients may send PINGs without an active RPC. See
    /// [`Self::permit_keep_alive_without_calls`].
    #[must_use]
    pub fn permits_keep_alive_without_calls(self) -> bool {
        self.permit_keep_alive_without_calls
    }

    /// Set the TCP keepalive probe count (`TCP_KEEPCNT`).
    ///
    /// Uses the OS default unless configured; zero becomes one. Only takes
    /// effect when [`Self::tcp_keepalive`] is enabled. Applies to TCP sockets,
    /// including TLS.
    #[must_use]
    pub fn tcp_keepalive_retries(mut self, retries: u32) -> Self {
        self.tcp_keepalive_retries = NonZeroU32::new(retries.max(1));
        self.chosen.add(Chosen::TCP_KEEPALIVE_RETRIES);
        self
    }

    /// Limit TLS accept and the HTTP/2 preface separately. Default 20 s each.
    ///
    /// Values below 1 ms become 1 ms. A peer that never finishes either
    /// stage is disconnected. Live connections use the age and idle limits.
    #[must_use]
    pub fn handshake_timeout(mut self, timeout: Duration) -> Self {
        self.handshake_timeout = timeout.max(Duration::from_millis(1));
        self.chosen.add(Chosen::HANDSHAKE_TIMEOUT);
        self
    }

    /// Send GOAWAY this long after the connection is accepted. Disabled by
    /// default. Values below 1 ms are raised to 1 ms.
    ///
    /// The actual lifetime is jittered by ±10% so a process with many
    /// connections does not reconnect in lockstep. In-flight RPCs get
    /// [`Self::max_connection_age_grace`] to finish; a [`crate::Channel`] on
    /// the other end redials the next RPC of every call shape, including over
    /// TLS, mTLS, and Unix. Transparent retry of the same in-flight RPC
    /// after GOAWAY is unary and server-streaming after request bytes;
    /// client-streaming and bidi retry before HEADERS.
    /// A lifetime beyond the platform's monotonic clock range has no finite
    /// timer, rather than overflowing the clock.
    #[must_use]
    pub fn max_connection_age(mut self, age: Duration) -> Self {
        self.max_connection_age = Some(age.max(Duration::from_millis(1)));
        self.chosen.add(Chosen::MAX_CONNECTION_AGE);
        self
    }

    /// Send GOAWAY once the connection has had no outstanding RPCs for this
    /// long. Disabled by default. Values below 1 ms are raised to 1 ms.
    ///
    /// Idle is measured from accept until the first RPC, and from the moment
    /// the last in-flight RPC finishes thereafter. A long-running stream does
    /// not look idle, including over TLS, mTLS, Unix, and
    /// [`crate::Server::serve_connection`]. Keepalive PINGs do not count as
    /// activity. The next RPC
    /// of every call shape redials, including over TLS, mTLS, and Unix.
    /// An idle duration beyond the platform's monotonic clock range has no
    /// finite timer.
    #[must_use]
    pub fn max_connection_idle(mut self, idle: Duration) -> Self {
        self.max_connection_idle = Some(idle.max(Duration::from_millis(1)));
        self.chosen.add(Chosen::MAX_CONNECTION_IDLE);
        self
    }

    /// Give in-flight RPCs this long to finish before closing the socket.
    /// The default is 10 s. Values below 1 ms are raised to 1 ms.
    ///
    /// Each connection starts one grace period when shutdown, maximum age,
    /// or the idle timeout first triggers GOAWAY. Another trigger cannot
    /// restart it. Shutdown uses this limit even if age and idle timers are
    /// disabled. [`crate::Server::serve_connection`] has no shutdown signal
    /// and uses it only for age and idle.
    ///
    /// [`crate::Server::max_connection_age_grace`],
    /// [`crate::Router::max_connection_age_grace`], and generated
    /// `FooServer::max_connection_age_grace` set this without building a
    /// [`ServerConfig`].
    /// A grace duration beyond the platform's monotonic clock range allows
    /// in-flight RPCs to finish without a forced-close timer.
    #[must_use]
    pub fn max_connection_age_grace(mut self, grace: Duration) -> Self {
        self.max_connection_age_grace = grace.max(Duration::from_millis(1));
        self.chosen.add(Chosen::MAX_CONNECTION_AGE_GRACE);
        self
    }

    /// Apply a server deadline to every RPC. Disabled by default.
    ///
    /// The earliest of this duration, the client's `grpc-timeout`, and an
    /// interceptor's [`crate::Rpc::set_timeout`] wins. Values below 1 ms
    /// become 1 ms. Handlers can inspect [`crate::Request::rpc_timeout`].
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout.max(Duration::from_millis(1)));
        self.chosen.add(Chosen::TIMEOUT);
        self
    }

    /// Cap connections served by TCP and Unix accept loops, including TLS.
    ///
    /// Disabled by default. Further accepted sockets are dropped immediately,
    /// before starting a handshake task. Already-connected
    /// [`crate::Server::serve_connection`] calls are outside this accept cap.
    /// Zero rejects every connection. Larger limits saturate at
    /// [`tokio::sync::Semaphore::MAX_PERMITS`].
    #[must_use]
    pub fn max_concurrent_connections(mut self, n: usize) -> Self {
        self.max_concurrent_connections = Some(semaphore_limit(n));
        self.chosen.add(Chosen::MAX_CONCURRENT_CONNECTIONS);
        self
    }

    /// Cap in-flight RPCs in one serving invocation. Disabled by default.
    ///
    /// All listeners in [`crate::Server::serve_per_core`] share the cap.
    /// Separate [`crate::Server::serve_connection`] calls are independent.
    /// To share a cap across custom connections, supply them together via
    /// [`crate::Server::serve_with_incoming`].
    ///
    /// Extra RPCs receive [`crate::Code::ResourceExhausted`] before the handler
    /// runs. The cap is clamped to 1 through [`tokio::sync::Semaphore::MAX_PERMITS`].
    /// HTTP/2 stream admission remains controlled by [`Self::max_concurrent_streams`].
    #[must_use]
    pub fn max_concurrent_rpcs(mut self, n: usize) -> Self {
        self.max_concurrent_rpcs = Some(semaphore_limit(n.max(1)));
        self.chosen.add(Chosen::MAX_CONCURRENT_RPCS);
        self
    }

    /// Compress responses by default when the peer accepts a supported
    /// coding. Disabled by default.
    ///
    /// The server negotiates a coding from `grpc-accept-encoding` and
    /// [`Self::compression_algorithm`]. With no common coding it sends
    /// identity frames. [`crate::Response::set_compress`] overrides the
    /// default for one RPC, including `false` to opt out.
    ///
    /// [`crate::Server::send_compressed`], [`crate::Router::send_compressed`]
    /// and generated `FooServer::send_compressed` enable this setting.
    #[must_use]
    pub fn send_compressed(mut self, enable: bool) -> Self {
        self.send_compressed = enable;
        self.chosen.add(Chosen::SEND_COMPRESSED);
        self
    }

    /// Choose gzip or deflate for outbound compressed messages. Default gzip.
    ///
    /// This selects the codec; [`Self::send_compressed`] enables compression.
    /// Inbound codec acceptance uses [`Self::accept_compressed`]. Servers
    /// negotiate a codec the peer accepts.
    #[must_use]
    pub fn compression_codec(mut self, codec: Codec) -> Self {
        self.compression_codec = codec;
        self.compression_algorithm = codec.into();
        self.chosen.add(Chosen::CODING);
        self
    }

    /// Preferred coding for outbound compressed messages, including optional
    /// Zstd. Default gzip. Applies to every call shape.
    ///
    /// This selects the coding without enabling compression; use
    /// [`Self::send_compressed`] to enable it. Servers fall back to a coding
    /// the peer accepts. [`Self::send_algorithm`] reports this preference;
    /// the response's encoding reports the negotiated coding.
    ///
    /// Selecting gzip or deflate also updates [`Self::send_codec`]. Selecting
    /// an optional coding retains the last legacy selection, which remains
    /// available through that getter. [`Self::compression_codec`] replaces
    /// this preference with the supplied legacy codec.
    #[must_use]
    pub fn compression_algorithm(mut self, algorithm: CompressionAlgorithm) -> Self {
        if let Some(codec) = algorithm.legacy_codec() {
            self.compression_codec = codec;
        }
        self.compression_algorithm = algorithm;
        self.chosen.add(Chosen::CODING);
        self
    }

    /// Configured per-RPC timeout, if any. See [`Self::timeout`].
    /// Interceptors and handlers read this overlay on [`crate::Rpc::rpc_timeout`]
    /// / [`crate::Request::rpc_timeout`].
    #[must_use]
    pub fn rpc_timeout(self) -> Option<Duration> {
        self.timeout
    }

    /// Configured accept-loop connection cap, if any.
    /// See [`Self::max_concurrent_connections`]. Applies to every call shape.
    #[must_use]
    pub fn connection_limit(self) -> Option<usize> {
        self.max_concurrent_connections
    }

    /// Configured server RPC cap, if any. See [`Self::max_concurrent_rpcs`].
    #[must_use]
    pub fn concurrent_rpc_limit(self) -> Option<usize> {
        self.max_concurrent_rpcs
    }

    /// Whether responses use [compression](Self::send_compressed) by default
    /// when the peer accepts a supported coding.
    #[must_use]
    pub fn compresses_outbound(self) -> bool {
        self.send_compressed
    }

    /// Configured TCP keepalive probe count, if any. See
    /// [`Self::tcp_keepalive_retries`]. Applies to every call shape.
    #[must_use]
    pub fn tcp_keepalive_probe_retries(self) -> Option<u32> {
        self.tcp_keepalive_retries.map(NonZeroU32::get)
    }

    /// Concurrent RPCs allowed per connection. See [`Self::max_concurrent_streams`].
    #[must_use]
    pub fn concurrent_streams(self) -> u32 {
        self.http2.max_concurrent_streams
    }

    /// TLS accept and HTTP/2 preface bound. See [`Self::handshake_timeout`].
    #[must_use]
    pub fn handshake_wait(self) -> Duration {
        self.handshake_timeout
    }

    pub(crate) fn io_handshake_timeout(self) -> Duration {
        self.handshake_wait()
    }

    pub(crate) fn connection_lifetime(self) -> (Option<Duration>, Option<Duration>, Duration) {
        (
            self.max_connection_age,
            self.max_connection_idle,
            self.max_connection_age_grace,
        )
    }

    /// Whether any per-RPC setting was chosen explicitly.
    pub(crate) fn has_rpc_settings(&self) -> bool {
        self.chosen.has(Chosen::PER_RPC)
    }

    /// `base` with the per-RPC settings chosen on `self`. Connection settings
    /// always come from `base`, which owns the transport.
    pub(crate) fn rpc_settings_over(self, base: Self) -> Self {
        let mut merged = base;
        let chosen = self.chosen;
        merged.limits = self.limits.over(
            base.limits,
            chosen.has(Chosen::MAX_DECODING),
            chosen.has(Chosen::MAX_ENCODING),
            chosen.has(Chosen::FRAME_LIMITS),
        );
        if chosen.has(Chosen::TIMEOUT) {
            merged.timeout = self.timeout;
        }
        if chosen.has(Chosen::MAX_CONCURRENT_RPCS) {
            merged.max_concurrent_rpcs = self.max_concurrent_rpcs;
        }
        if chosen.has(Chosen::SEND_COMPRESSED) {
            merged.send_compressed = self.send_compressed;
        }
        if chosen.has(Chosen::ACCEPT_COMPRESSED) {
            merged.accept_compressed = self.accept_compressed;
        }
        if chosen.has(Chosen::GZIP_LEVEL) {
            merged.gzip_compression_level = self.gzip_compression_level;
        }
        if chosen.has(Chosen::CODING) {
            merged.compression_codec = self.compression_codec;
            merged.compression_algorithm = self.compression_algorithm;
        }
        if chosen.has(Chosen::MAX_SEND_BUFFER_SIZE) {
            merged.http2.max_send_buffer_size = self.http2.max_send_buffer_size;
        }
        merged.chosen.add(Chosen(chosen.0 & Chosen::PER_MOUNT.0));
        merged
    }

    /// `base` with every setting chosen on `self`.
    pub(crate) fn over(self, base: Self) -> Self {
        let merged = self.connection_settings_over(self.rpc_settings_over(base));
        #[cfg(feature = "grpc-web")]
        let merged = self.grpc_web_over(merged);
        merged
    }

    /// `base` with the transport of `self`, for a router that takes over the
    /// connections of a server.
    pub(crate) fn transport_over(self, base: Self) -> Self {
        let merged = self.connection_settings_over(base);
        #[cfg(feature = "grpc-web")]
        let merged = self.grpc_web_over(merged);
        merged
    }

    #[cfg(feature = "grpc-web")]
    fn grpc_web_over(self, base: Self) -> Self {
        let mut merged = base;
        if self.chosen.has(Chosen::GRPC_WEB) {
            merged.grpc_web_cors = self.grpc_web_cors;
            merged.grpc_web_response_cors = self.grpc_web_response_cors;
            merged.chosen.add(Chosen::GRPC_WEB);
        }
        merged
    }

    /// Forget which connection settings were chosen, once a router has them.
    pub(crate) fn without_transport(mut self) -> Self {
        self.chosen.0 &= Chosen::PER_MOUNT.0;
        self
    }

    /// Settings for the in-memory connection of one call inside a Tower layer.
    /// The real connection keeps the lifetime and keepalive rules.
    #[cfg(feature = "tower")]
    pub(crate) fn for_bridge(mut self) -> Self {
        self.max_connection_age = None;
        self.max_connection_idle = None;
        self.max_concurrent_rpcs = None;
        self.http2.keep_alive_interval = None;
        // The real connection admitted the headers, and layers may add some.
        self.http2.max_header_list_size = self.http2.max_header_list_size.max(16 * 1024 * 1024);
        self
    }

    /// Report that the server has its own executor or byte budget.
    pub(crate) fn with_server_parts(mut self, executor: bool, byte_budget: bool) -> Self {
        if executor {
            self.chosen.add(Chosen::EXECUTOR);
        }
        if byte_budget {
            self.chosen.add(Chosen::BYTE_BUDGET);
        }
        self
    }

    /// Settings of a mounted service that `self`, the server, cannot apply.
    pub(crate) fn unusable(&self, service: &Self) -> Vec<&'static str> {
        let mut names = service.connection_conflicts(self);
        #[cfg(feature = "grpc-web")]
        if service.chosen.has(Chosen::GRPC_WEB)
            && (service.grpc_web_cors, service.grpc_web_response_cors)
                != (self.grpc_web_cors, self.grpc_web_response_cors)
        {
            names.push("grpc_web_allow_origin");
        }
        if service.chosen.has(Chosen::EXECUTOR) {
            names.push("executor");
        }
        if service.chosen.has(Chosen::BYTE_BUDGET) {
            names.push("byte_budget");
        }
        names
    }

    /// Whether [`Self::max_concurrent_rpcs`] was chosen here.
    pub(crate) fn caps_rpcs(&self) -> bool {
        self.chosen.has(Chosen::MAX_CONCURRENT_RPCS)
    }

    /// Settings for one service on a server configured with `self`.
    ///
    /// The server admits a request before it knows the service, so its own
    /// deadline and its refusal of compressed input still apply.
    pub(crate) fn for_mounted(self, service: Self) -> Self {
        let mut merged = service.rpc_settings_over(self);
        merged.timeout = crate::wire::soonest(self.timeout, merged.timeout);
        merged.accept_compressed &= self.accept_compressed;
        merged
    }

    pub(crate) fn h2_builder(&self) -> crate::transport::h2::ServerBuilder {
        crate::transport::h2::ServerBuilder::configured(&self.http2).enforce_pings(
            crate::h2_backend::PingPolicy {
                min_interval: self.permit_keep_alive_time,
                without_streams: self.permit_keep_alive_without_calls,
            },
        )
    }
}

/// Spread `age` by ±10% so a fleet does not GOAWAY in lockstep.
///
/// grpc-go hard-codes the same ratio on `MaxConnectionAge`.
pub(crate) fn jitter_age(age: Duration, seed: u64) -> Duration {
    const SPAN: u64 = 201; // 0..=200 thousandths added to 900
    let thousandths = 900 + (seed % SPAN);
    let nanos = age.as_nanos().saturating_mul(u128::from(thousandths)) / 1000;
    let jittered = match u64::try_from(nanos / 1_000_000_000) {
        Ok(seconds) => {
            // The remainder is below one second and therefore fits u64.
            let remainder = u64::try_from(nanos % 1_000_000_000).unwrap_or_default();
            Duration::from_secs(seconds).saturating_add(Duration::from_nanos(remainder))
        }
        Err(_) => Duration::MAX,
    };
    jittered.max(Duration::from_millis(1))
}

/// HTTP/2 and resource settings for a [`Channel`](crate::Channel).
///
/// Configure transport settings before connecting. Resolver-delivered JSON
/// and retry policies use [`crate::ServiceConfig`] on the channel.
///
/// ```
/// use std::time::Duration;
/// use pbrs_grpc::ChannelConfig;
///
/// let config = ChannelConfig::new()
///     .connections(4)
///     .connect_timeout(Duration::from_secs(5))
///     .max_connection_idle(Duration::from_secs(5 * 60))
///     .max_connection_age(Duration::from_secs(30 * 60));
/// assert_eq!(config.connection_count(), 4);
/// assert_eq!(config.dial_timeout(), Duration::from_secs(5));
/// assert_eq!(config.connection_idle(), Some(Duration::from_secs(5 * 60)));
/// assert_eq!(config.connection_age(), Some(Duration::from_secs(30 * 60)));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelConfig {
    limits: MessageLimits,
    connections: usize,
    connections_per_subchannel: u32,
    connections_per_subchannel_limit: u32,
    http2: Http2Settings,
    data_frame_budget_explicit: bool,
    stream_buffer: usize,
    keep_alive_while_idle: bool,
    tcp_nodelay: bool,
    tcp_keepalive: Option<Duration>,
    tcp_keepalive_interval: Option<Duration>,
    tcp_keepalive_retries: Option<NonZeroU32>,
    // Store milliseconds plus one so zero can select the kernel default.
    tcp_user_timeout_ms_plus_one: Option<NonZeroU32>,
    local_address: Option<SocketAddr>,
    connect_timeout: Duration,
    happy_eyeballs_delay_ms: u16,
    max_connection_idle: Option<Duration>,
    max_connection_age: Option<Duration>,
    max_connection_age_grace: Duration,
    send_compressed: bool,
    accept_compressed: bool,
    gzip_compression_level: u32,
    compression_codec: Codec,
    compression_algorithm: CompressionAlgorithm,
    timeout: Option<Duration>,
    wait_for_ready: bool,
    max_concurrent_rpcs: Option<usize>,
    health_checking: bool,
}

impl Default for ChannelConfig {
    fn default() -> Self {
        Self {
            limits: MessageLimits::default(),
            connections: 1,
            connections_per_subchannel: 1,
            connections_per_subchannel_limit: 10,
            http2: Http2Settings::default(),
            data_frame_budget_explicit: false,
            stream_buffer: DEFAULT_STREAM_BUFFER,
            keep_alive_while_idle: false,
            tcp_nodelay: true,
            tcp_keepalive: None,
            tcp_keepalive_interval: None,
            tcp_keepalive_retries: None,
            tcp_user_timeout_ms_plus_one: None,
            local_address: None,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            happy_eyeballs_delay_ms: 250,
            max_connection_idle: None,
            max_connection_age: None,
            max_connection_age_grace: DEFAULT_MAX_CONNECTION_AGE_GRACE,
            send_compressed: false,
            accept_compressed: true,
            gzip_compression_level: DEFAULT_GZIP_COMPRESSION_LEVEL,
            compression_codec: Codec::default(),
            compression_algorithm: CompressionAlgorithm::default(),
            timeout: None,
            wait_for_ready: false,
            max_concurrent_rpcs: None,
            health_checking: true,
        }
    }
}

impl ChannelConfig {
    /// Defaults: one connection and a 4 MiB inbound message cap.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the number of HTTP/2 connections to a direct target. The default
    /// is one. Zero becomes one.
    ///
    /// RPCs use the pool round-robin. Each connection has a driver task.
    /// Eager setup must succeed for every slot. Lazy channels open each slot
    /// on first use. A failed slot redials on demand.
    /// [`crate::Channel::from_io_with`] always uses one connection.
    #[must_use]
    pub fn connections(mut self, n: usize) -> Self {
        self.connections = n.max(1);
        self
    }

    /// Open up to `n` connections to one backend while calls wait for the
    /// server's `SETTINGS_MAX_CONCURRENT_STREAMS` (gRFC A105). The default is
    /// one, which never adds a connection. Zero becomes one.
    ///
    /// A call uses the oldest connection that has room. If none has, one
    /// more connection is dialed and the call takes the first place that
    /// comes free, in order of arrival. A connection added this way closes
    /// after 30 seconds without a call, or after
    /// [`Self::max_connection_idle`] if that is set.
    ///
    /// This works with every load balancing policy, for each backend. A
    /// direct target counts all of its [`Self::connections`] towards `n`. A
    /// service config from a resolver can set
    /// `connectionScaling.maxConnectionsPerSubchannel`, and an xDS cluster
    /// `per_host_thresholds.max_connections`. Those replace `n`.
    /// [`Self::max_connections_per_subchannel_limit`] bounds all of them.
    #[must_use]
    pub fn max_connections_per_subchannel(mut self, n: u32) -> Self {
        self.connections_per_subchannel = n.max(1);
        self
    }

    /// The most connections per backend that any
    /// [`Self::max_connections_per_subchannel`] setting can ask for. The
    /// default is 10. Zero becomes one.
    #[must_use]
    pub fn max_connections_per_subchannel_limit(mut self, n: u32) -> Self {
        self.connections_per_subchannel_limit = n.max(1);
        self
    }

    pub(crate) fn connections_per_subchannel(&self) -> usize {
        let n = self
            .connections_per_subchannel
            .min(self.connections_per_subchannel_limit);
        usize::try_from(n).unwrap_or(usize::MAX)
    }

    pub(crate) fn connections_per_subchannel_limit(&self) -> usize {
        usize::try_from(self.connections_per_subchannel_limit).unwrap_or(usize::MAX)
    }

    /// Advertise HTTP/2 `SETTINGS_MAX_CONCURRENT_STREAMS`. Default 256.
    ///
    /// The server's SETTINGS control outbound stream admission. Use
    /// [`Self::max_concurrent_rpcs`] to cap this channel's in-flight RPCs.
    #[must_use]
    pub fn max_concurrent_streams(mut self, streams: u32) -> Self {
        self.http2.max_concurrent_streams = streams;
        self
    }

    /// Set the per-connection framing budget for inbound DATA on tracked streams.
    ///
    /// A nonempty frame smaller than 256 bytes consumes `256 - size` units;
    /// a larger frame adds `size - 256` units, up to the budget. Final DATA is
    /// not charged. Empty non-final frames have a separate per-connection
    /// lifetime limit.
    ///
    /// The default is half the connection window (the maximum window with
    /// adaptive flow control), and at least 25,600 units or 256 units for each
    /// of up to 1,024 concurrent streams. Default clients also reserve
    /// up to 1,024 queued non-final small DATA frames per connection, at most
    /// one per stream. They hold at most 261,120 visible payload bytes, plus
    /// event and stream metadata and potentially larger shared backing
    /// allocations; this is not a peak-heap bound. Reading or clearing an
    /// event returns its slot; a reset may retain the event while its handles
    /// remain alive.
    ///
    /// Calling this method disables that reserve, even when `bytes` is 25,600,
    /// and enforces the requested budget alone. Queued and discarded small
    /// DATA share that budget. A successful read of nonempty DATA smaller
    /// than 256 bytes, including a final frame, can credit up to `256 - size`
    /// units of previously discarded charges. This uses overhead units, not
    /// one frame or payload byte per read. Clearing a queue returns only its
    /// queued charges.
    ///
    /// A small frame can still be rejected if the shared budget is insufficient
    /// before a read. Continued reads or large non-final frames can renew
    /// allowance, so this is not a nonempty-frame rate or lifetime limit.
    /// Exceeding the budget closes the connection with `ENHANCE_YOUR_CALM`
    /// (`too_many_data_frames`). These are framing limits, not a bound on
    /// shared backing allocations or total memory. Untracked DATA above the
    /// local GOAWAY cutoff bypasses this budget.
    #[must_use]
    pub fn data_frame_budget(mut self, bytes: usize) -> Self {
        self.http2.data_frame_budget = Some(bytes);
        self.data_frame_budget_explicit = true;
        self
    }

    /// Set the outbound queue capacity for client-streaming and bidirectional
    /// calls. The default is 16 messages. Values are clamped to 1 through
    /// [`tokio::sync::Semaphore::MAX_PERMITS`].
    ///
    /// A deeper queue lets the producer run further ahead at the cost of
    /// memory. The upload task can split queued messages across writes.
    /// Received messages are decoded on the reading task. Use
    /// [`crate::Channel::stream_buffer`] to change this for future calls.
    #[must_use]
    pub fn stream_buffer(mut self, messages: usize) -> Self {
        self.stream_buffer = semaphore_limit(messages.max(1));
        self
    }

    /// Send an HTTP/2 PING every `interval` so a dead peer is noticed before
    /// the next RPC. Disabled by default. Intervals below 1 ms are raised to
    /// 1 ms. gRFC A8 asks clients to stay at 10 s or more, and its servers
    /// permit one PING every 5 min unless they are set to permit more.
    /// [`Self::keep_alive_while_idle`] controls idle connections.
    /// PINGs do not reset [`Self::max_connection_idle`] or postpone
    /// [`Self::max_connection_age`] (age is wall-clock from the handshake).
    ///
    /// When a peer sends `ENHANCE_YOUR_CALM` with `too_many_pings` in a
    /// GOAWAY, new connections on this channel wait at least twice the
    /// reporting connection's interval. Clones share this backoff. Existing
    /// timers and [`Self::keep_alive_ping_interval`] stay unchanged.
    ///
    /// This is not TCP keepalive. PINGs run on Unix sockets, TLS (including
    /// mTLS), and [`crate::Channel::from_io`]. For `SO_KEEPALIVE` on TCP
    /// sockets, see [`Self::tcp_keepalive`]. Applies to every call shape.
    #[must_use]
    pub fn keep_alive_interval(mut self, interval: Duration) -> Self {
        self.http2.keep_alive_interval = Some(interval.max(Duration::from_millis(1)));
        self
    }

    /// Permit HTTP/2 keepalive PINGs when no RPC is outstanding.
    ///
    /// Defaults to `false`, as in gRFC A8. Servers that follow it close idle
    /// connections that send PINGs unless they are set to permit them. This
    /// does not enable keepalive; configure
    /// [`Self::keep_alive_interval`] as well. A response stream remains an
    /// outstanding RPC until it finishes or is dropped. Adaptive-window
    /// DATA probes are independent of this keepalive policy.
    #[must_use]
    pub fn keep_alive_while_idle(mut self, enabled: bool) -> Self {
        self.keep_alive_while_idle = enabled;
        self
    }

    /// Set the TCP keepalive probe count (`TCP_KEEPCNT`).
    ///
    /// Uses the OS default unless configured; zero becomes one. Only takes
    /// effect when [`Self::tcp_keepalive`] is enabled. Applies to TCP sockets,
    /// including TLS.
    #[must_use]
    pub fn tcp_keepalive_retries(mut self, retries: u32) -> Self {
        self.tcp_keepalive_retries = NonZeroU32::new(retries.max(1));
        self
    }

    /// Limit how long Linux TCP tolerates unacknowledged data or data
    /// blocked by the peer's zero receive window before closing a connection.
    ///
    /// Applies to native Linux TCP dials, including TLS and the TCP leg
    /// of an HTTP CONNECT tunnel. Other platforms, Unix sockets, caller
    /// connectors and [`crate::Channel::from_io`] skip this option.
    ///
    /// Overrides `PBRS_TCP_USER_TIMEOUT_MS` for this channel. A zero duration
    /// restores the kernel default. Positive durations use whole milliseconds
    /// and are clamped to 1 through 2,147,483,647 ms. When unset, native Linux
    /// dials use the environment setting, then the HTTP/2 keepalive ACK
    /// timeout if PINGs are enabled, otherwise the kernel default.
    /// When TCP keepalive is enabled, Linux also uses the user timeout to
    /// decide when to close a connection on keepalive failure.
    #[must_use]
    pub fn tcp_user_timeout(mut self, timeout: Duration) -> Self {
        // Linux rejects socket option values above the signed int range.
        const MAX_MILLIS: u32 = 2_147_483_647;
        let millis = if timeout.is_zero() {
            0
        } else {
            u32::try_from(timeout.as_millis())
                .unwrap_or(MAX_MILLIS)
                .clamp(1, MAX_MILLIS)
        };
        self.tcp_user_timeout_ms_plus_one = NonZeroU32::new(millis + 1);
        self
    }

    /// Bind new TCP connections to `addr` before dialing, including lazy
    /// connections and TLS. Port `0` lets the OS choose the source port.
    /// Unix sockets and [`crate::Channel::from_io`] skip this step.
    ///
    /// Use [`Self::local_ip_address`] to bind only the IP or clear the setting.
    /// On the server, [`crate::Rpc::local_addr`] and [`crate::Request::local_addr`]
    /// identify the interface that accepted the connection.
    #[must_use]
    pub fn local_address(mut self, addr: SocketAddr) -> Self {
        self.local_address = Some(addr);
        self
    }

    /// Select a source IP for native TCP dials, using an OS-assigned port.
    ///
    /// `Some(ip)` replaces any source address and port set by [`Self::local_address`].
    /// `None` clears the bind and lets the OS select the source. As with a
    /// fixed socket address, the source must match the dialed address family.
    #[must_use]
    pub fn local_ip_address(mut self, addr: Option<IpAddr>) -> Self {
        self.local_address = addr.map(|ip| SocketAddr::new(ip, 0));
        self
    }

    /// Limit each dial to `timeout`, including TCP or Unix connect, optional
    /// TLS and the peer's HTTP/2 SETTINGS. The default is 20 s. Values below
    /// 1 ms become 1 ms.
    ///
    /// The limit covers initial connections, lazy dials and reconnects.
    /// Connection refusal fails immediately. A stalled handshake returns
    /// [`crate::Code::Unavailable`] when the timer expires.
    /// [`Self::wait_for_ready`] allows another attempt after backoff.
    /// An [RPC deadline](Self::timeout) can expire first.
    #[must_use]
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout.max(Duration::from_millis(1));
        self
    }

    /// Set the delay between address attempts on a native `pick_first` channel.
    ///
    /// The first address starts immediately. If its handshake is still pending,
    /// the next address starts after this delay. The A61 default is 250 ms,
    /// with configured values clamped to 100 ms through 2 s. Like the gRPC
    /// channel argument, this setting uses whole milliseconds (rounded down).
    #[must_use]
    pub fn happy_eyeballs_delay(mut self, delay: Duration) -> Self {
        self.happy_eyeballs_delay_ms = u16::try_from(delay.as_millis())
            .unwrap_or(u16::MAX)
            .clamp(100, 2_000);
        self
    }

    /// Close a connection after `idle` with no outstanding RPCs. Disabled by
    /// default. Values below 1 ms become 1 ms.
    ///
    /// An open stream keeps the connection active. Keepalive PINGs do not.
    /// The timer closes the socket and stops its HTTP/2 driver. It leaves
    /// channel resolution and load balancing in place. The next RPC redials
    /// on demand. A [`crate::Channel::from_io`] channel has no dial target,
    /// so later calls fail with [`crate::Code::Unavailable`].
    ///
    /// To have the server drain idle connections with GOAWAY, set
    /// [`ServerConfig::max_connection_idle`] on the server.
    #[must_use]
    pub fn max_connection_idle(mut self, idle: Duration) -> Self {
        self.max_connection_idle = Some(idle.max(Duration::from_millis(1)));
        self
    }

    /// Start draining a connection after `age`, even with active RPCs.
    /// Disabled by default. Values below 1 ms become 1 ms.
    ///
    /// A random ±10% adjustment spreads reconnects over time. New RPCs
    /// redial on demand or fail with [`crate::Code::Unavailable`] on
    /// [`crate::Channel::from_io`]. Existing RPCs get
    /// [`Self::max_connection_age_grace`] to finish. For an inactivity
    /// timeout, use [`Self::max_connection_idle`].
    #[must_use]
    pub fn max_connection_age(mut self, age: Duration) -> Self {
        self.max_connection_age = Some(age.max(Duration::from_millis(1)));
        self
    }

    /// Give active RPCs this long to finish once [`Self::max_connection_age`]
    /// starts draining a connection. The default is 10 s. Values below 1 ms
    /// become 1 ms. The grace period also applies to [`crate::Channel::from_io`].
    #[must_use]
    pub fn max_connection_age_grace(mut self, grace: Duration) -> Self {
        self.max_connection_age_grace = grace.max(Duration::from_millis(1));
        self
    }

    /// Compress requests by default using [`Self::compression_algorithm`].
    /// Disabled by default. The server must support the selected coding.
    ///
    /// [`crate::Request::set_compress`] overrides this choice for one RPC,
    /// including `false` to opt out. An interceptor can change it with
    /// [`crate::Outgoing::set_compress`]. For streaming uploads the final
    /// choice also sets the default for [`crate::StreamSender::send`].
    ///
    /// [`Self::accept_compressed`] controls which response codings the client
    /// advertises in `grpc-accept-encoding`.
    #[must_use]
    pub fn send_compressed(mut self, enable: bool) -> Self {
        self.send_compressed = enable;
        self
    }

    /// Select gzip or deflate for compressed requests. The default is gzip.
    /// This replaces any previous [`Self::compression_algorithm`] selection.
    /// Use [`Self::send_compressed`] to enable compression by default.
    #[must_use]
    pub fn compression_codec(mut self, codec: Codec) -> Self {
        self.compression_codec = codec;
        self.compression_algorithm = codec.into();
        self
    }

    /// Select the coding for compressed requests. The default is gzip.
    /// The `zstd` feature also enables Zstd. Choosing a coding leaves
    /// [`Self::send_compressed`] unchanged.
    ///
    /// [`Self::send_algorithm`] reports this setting. Selecting gzip or
    /// deflate also updates [`Self::send_codec`]. With Zstd selected,
    /// [`Self::send_codec`] retains the last gzip or deflate choice.
    #[must_use]
    pub fn compression_algorithm(mut self, algorithm: CompressionAlgorithm) -> Self {
        if let Some(codec) = algorithm.legacy_codec() {
            self.compression_codec = codec;
        }
        self.compression_algorithm = algorithm;
        self
    }

    /// Set the default RPC timeout. Disabled by default.
    ///
    /// Applied when the request has no timeout; the client writes
    /// `grpc-timeout` for the server. Values below 1 ms become 1 ms.
    /// Request overrides and later interceptors can set or clear it.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout.max(Duration::from_millis(1)));
        self
    }

    /// Default wait-for-ready when the request omits it. Applies to every
    /// call shape.
    ///
    /// Off by default (gRPC fail-fast). A request that already called
    /// [`crate::Request::set_wait_for_ready`] is left alone; a later interceptor
    /// can still set or clear it.
    ///
    /// [`crate::Channel::wait_for_ready`] and generated `FooClient::wait_for_ready`
    /// set this without building a [`ChannelConfig`].
    #[must_use]
    pub fn wait_for_ready(mut self, wait: bool) -> Self {
        self.wait_for_ready = wait;
        self
    }

    /// Allow client-side health checking on resolver-managed channels.
    /// Enabled by default.
    ///
    /// A service config must also supply `healthCheckConfig` before a `Watch`
    /// starts. Disabling this setting skips health checks even when the config
    /// supplies a [service name](crate::ServiceConfig::health_service_name).
    #[must_use]
    pub fn health_checking(mut self, enable: bool) -> Self {
        self.health_checking = enable;
        self
    }

    /// Cap in-flight RPCs across all pooled connections. Disabled by default.
    ///
    /// Extra RPCs receive [`crate::Code::ResourceExhausted`] before opening
    /// a stream. The cap is clamped to 1 through [`tokio::sync::Semaphore::MAX_PERMITS`].
    /// Streaming RPCs retain their slot until the received stream is dropped.
    #[must_use]
    pub fn max_concurrent_rpcs(mut self, n: usize) -> Self {
        self.max_concurrent_rpcs = Some(semaphore_limit(n.max(1)));
        self
    }

    /// Configured connection count. Applies to every call shape.
    #[must_use]
    pub fn connection_count(self) -> usize {
        self.connections
    }

    /// Configured outbound streaming queue depth. Applies to client-streaming
    /// and bidi request streams. See [`Self::stream_buffer`].
    #[must_use]
    pub fn stream_buffer_size(self) -> usize {
        self.stream_buffer
    }

    /// Whether configured keepalive PINGs are allowed without an RPC.
    /// See [`Self::keep_alive_while_idle`].
    #[must_use]
    pub fn keep_alive_while_idle_enabled(self) -> bool {
        self.keep_alive_while_idle
    }

    /// Configured TCP keepalive probe count, if any. See
    /// [`Self::tcp_keepalive_retries`]. Applies to every call shape.
    #[must_use]
    pub fn tcp_keepalive_probe_retries(self) -> Option<u32> {
        self.tcp_keepalive_retries.map(NonZeroU32::get)
    }

    /// Explicit TCP user timeout after millisecond normalization.
    /// See [`Self::tcp_user_timeout`]. `None` leaves selection to the
    /// environment, HTTP/2 keepalive configuration and kernel default.
    #[must_use]
    pub fn tcp_user_timeout_duration(self) -> Option<Duration> {
        self.tcp_user_timeout_ms_plus_one
            .map(|millis| Duration::from_millis(u64::from(millis.get() - 1)))
    }

    /// Configured TCP source bind, if any. See [`Self::local_address`].
    /// Applies to every TCP call shape; Unix and [`crate::Channel::from_io`]
    /// skip it.
    #[must_use]
    pub fn bound_local_address(self) -> Option<SocketAddr> {
        self.local_address
    }

    /// Advertised limit on peer-initiated streams per connection.
    /// Use [`Self::concurrent_rpc_limit`] for this channel's RPC cap.
    #[must_use]
    pub fn concurrent_streams(self) -> u32 {
        self.http2.max_concurrent_streams
    }

    /// Time allowed for each connection attempt. See [`Self::connect_timeout`].
    #[must_use]
    pub fn dial_timeout(self) -> Duration {
        self.connect_timeout
    }

    /// Effective Happy Eyeballs delay. See [`Self::happy_eyeballs_delay`].
    #[must_use]
    pub fn connection_attempt_delay(self) -> Duration {
        Duration::from_millis(u64::from(self.happy_eyeballs_delay_ms))
    }

    /// Whether requests use [compression](Self::send_compressed) by default.
    #[must_use]
    pub fn compresses_outbound(self) -> bool {
        self.send_compressed
    }

    /// Configured default per-RPC deadline, if any. See [`Self::timeout`].
    #[must_use]
    pub fn rpc_timeout(self) -> Option<Duration> {
        self.timeout
    }

    /// Configured default wait-for-ready. See [`Self::wait_for_ready`].
    #[must_use]
    pub fn waits_for_ready(self) -> bool {
        self.wait_for_ready
    }

    /// Whether [client-side health checking](Self::health_checking) is allowed.
    #[must_use]
    pub fn health_checking_enabled(self) -> bool {
        self.health_checking
    }

    /// Configured channel-wide RPC cap, if any. See [`Self::max_concurrent_rpcs`].
    #[must_use]
    pub fn concurrent_rpc_limit(self) -> Option<usize> {
        self.max_concurrent_rpcs
    }

    /// Bound used by the client handshake. Named apart from
    /// [`Self::connect_timeout`] so the setter stays the gRPC name.
    pub(crate) fn handshake_timeout(self) -> Duration {
        self.dial_timeout()
    }

    pub(crate) fn h2_builder(&self) -> crate::transport::h2::ClientBuilder {
        crate::transport::h2::ClientBuilder::configured(
            &self.http2,
            !self.data_frame_budget_explicit,
        )
    }
}

#[cfg(test)]
mod tests;
