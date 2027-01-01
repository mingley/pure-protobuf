//! Settings with identical semantics on both public builders.
//!
//! Keep the fluent API inherent to each type. Connection establishment,
//! admission, method defaults and compression negotiation stay role-specific.

use super::{
    ChannelConfig, Chosen, Codec, CompressionAlgorithm, Duration, MessageLimits, ServerConfig, Wire,
};

macro_rules! both {
    ($($method:item)*) => {
        impl ServerConfig { $($method)* }
        impl ChannelConfig { $($method)* }
    };
}

impl ServerConfig {
    fn choose(&mut self, setting: Chosen) {
        self.chosen.add(setting);
    }
}

impl ChannelConfig {
    // One client has one configuration, so nothing has to be merged.
    fn choose(&mut self, _: Chosen) {
        let _ = self;
    }
}

both! {
    /// Cap each inbound payload and its uncompressed size. Default 4 MiB.
    #[must_use]
    pub fn max_decoding_message_size(mut self, limit: usize) -> Self {
        self.limits = self.limits.with_max_decoding(limit);
        self.choose(Chosen::MAX_DECODING);
        self
    }

    /// Cap uncompressed outbound messages. The default has no limit.
    #[must_use]
    pub fn max_encoding_message_size(mut self, limit: usize) -> Self {
        self.limits = self.limits.with_max_encoding(limit);
        self.choose(Chosen::MAX_ENCODING);
        self
    }

    /// Set both inbound and outbound message-size limits.
    ///
    /// An oversize message returns [`crate::Code::ResourceExhausted`]. Inbound
    /// limits cover frame payloads and uncompressed bytes. Outbound limits cover
    /// uncompressed message bytes. These limits apply to every RPC shape.
    #[must_use]
    pub fn message_limits(mut self, limits: MessageLimits) -> Self {
        self.limits = limits;
        self.choose(Chosen::MAX_DECODING);
        self.choose(Chosen::MAX_ENCODING);
        self.choose(Chosen::FRAME_LIMITS);
        self
    }

    /// Set the HTTP/2 receive window for each stream. Default 8 MiB.
    ///
    /// The peer waits for WINDOW_UPDATE when it uses the available credit.
    /// HTTP/2 caps this at 2³¹ − 1 bytes. Enabling [`Self::adaptive_window`]
    /// overrides the fixed size.
    #[must_use]
    pub fn initial_stream_window_size(mut self, bytes: u32) -> Self {
        self.http2.initial_stream_window_size = bytes.min(crate::bdp::MAX_WINDOW_SIZE);
        self.choose(Chosen::STREAM_WINDOW);
        self
    }

    /// Set the HTTP/2 receive window shared by a connection. Default 16 MiB.
    ///
    /// HTTP/2 caps this at 2³¹ − 1 bytes. Enabling [`Self::adaptive_window`]
    /// overrides the fixed size.
    #[must_use]
    pub fn initial_connection_window_size(mut self, bytes: u32) -> Self {
        self.http2.initial_connection_window_size = bytes.min(crate::bdp::MAX_WINDOW_SIZE);
        self.choose(Chosen::CONNECTION_WINDOW);
        self
    }

    /// Enable or disable adaptive HTTP/2 receive windows. Disabled by default.
    ///
    /// Each stream then starts with
    /// [`crate::DEFAULT_ADAPTIVE_WINDOW_INITIAL_SIZE`] and grows from BDP PING
    /// samples to at most half of [`Self::adaptive_window_max_size`], which is
    /// the window of the connection. This overrides
    /// [`Self::initial_stream_window_size`] and
    /// [`Self::initial_connection_window_size`].
    ///
    /// A client sends such a PING only after the server sent more data, so
    /// servers that refuse frequent PINGs accept them.
    #[must_use]
    pub fn adaptive_window(mut self, enable: bool) -> Self {
        self.http2.adaptive_window = enable;
        self.choose(Chosen::ADAPTIVE_WINDOW);
        self
    }

    /// Adaptive receive-window starting point. Default 65,535 bytes.
    ///
    /// Only used when [`Self::adaptive_window`] is enabled. Values above
    /// [`Self::adaptive_window_max_size`] are clamped to that cap at
    /// handshake time.
    #[must_use]
    pub fn adaptive_window_initial_size(mut self, bytes: u32) -> Self {
        self.http2.adaptive_initial_window_size = bytes.clamp(1, crate::bdp::MAX_WINDOW_SIZE);
        self.choose(Chosen::ADAPTIVE_INITIAL);
        self
    }

    /// Adaptive receive-window cap. Default 16 MiB.
    ///
    /// Only used when [`Self::adaptive_window`] is enabled. The connection
    /// has this window from the start, so that a response nobody reads does
    /// not stop other calls. The window of each stream grows to half of it.
    #[must_use]
    pub fn adaptive_window_max_size(mut self, bytes: u32) -> Self {
        self.http2.adaptive_max_window_size = bytes.clamp(1, crate::bdp::MAX_WINDOW_SIZE);
        self.choose(Chosen::ADAPTIVE_MAX);
        self
    }

    /// Set HTTP/2 `SETTINGS_MAX_FRAME_SIZE`. Default 1,088 KiB.
    ///
    /// RFC 9113 limits this to 16,384 through 16,777,215 bytes. Values
    /// outside that range use the nearest limit. The peer splits larger
    /// payloads into multiple DATA frames.
    #[must_use]
    pub fn max_frame_size(mut self, bytes: u32) -> Self {
        self.http2.max_frame_size = bytes.clamp(16_384, 16_777_215);
        self.choose(Chosen::MAX_FRAME_SIZE);
        self
    }

    /// Set the HTTP/2 send buffer cap per stream. Default 1 MiB.
    ///
    /// The configured value is capped at `u32::MAX`. The transport queues
    /// at most `2^31 - 1` bytes per stream. Writes wait when full. An empty
    /// queue takes one whole message of up to three times this size, or
    /// 1,088 KiB if that is less. Larger messages are split. Account for all
    /// active streams when budgeting memory.
    #[must_use]
    pub fn max_send_buffer_size(mut self, bytes: usize) -> Self {
        self.http2.max_send_buffer_size = bytes.min(u32::MAX as usize);
        self.choose(Chosen::MAX_SEND_BUFFER_SIZE);
        self
    }

    /// Set the uncompressed HTTP/2 header-list cap. Default 16 KiB.
    ///
    /// Oversize metadata is refused.
    #[must_use]
    pub fn max_header_list_size(mut self, bytes: u32) -> Self {
        self.http2.max_header_list_size = bytes;
        self.choose(Chosen::MAX_HEADER_LIST_SIZE);
        self
    }

    /// Set the HPACK dynamic-table size. Default 4,096 bytes.
    ///
    /// [`Self::max_header_list_size`] caps the decoded header list.
    #[must_use]
    pub fn header_table_size(mut self, bytes: u32) -> Self {
        self.http2.header_table_size = bytes;
        self.choose(Chosen::HEADER_TABLE_SIZE);
        self
    }

    /// Cap remotely reset streams waiting in the accept queue. The default is
    /// 256, or the stream limit up to 1,024 if that is higher.
    ///
    /// Exceeding the cap closes the connection with `ENHANCE_YOUR_CALM`.
    #[must_use]
    pub fn max_pending_accept_reset_streams(mut self, n: usize) -> Self {
        self.http2.max_pending_accept_reset_streams = Some(n);
        self.choose(Chosen::PENDING_ACCEPT_RESETS);
        self
    }

    /// Cap locally issued protocol-error resets. Default 1,024.
    ///
    /// Exceeding the cap closes the connection with `ENHANCE_YOUR_CALM`.
    #[must_use]
    pub fn max_local_error_reset_streams(mut self, n: usize) -> Self {
        self.http2.max_local_error_reset_streams = n;
        self.choose(Chosen::LOCAL_ERROR_RESETS);
        self
    }

    /// Cap the remembered IDs of locally reset streams. Default 50.
    ///
    /// At the cap, the oldest ID is forgotten. A later frame on a forgotten
    /// ID is a connection `PROTOCOL_ERROR`. Zero is allowed.
    #[must_use]
    pub fn max_concurrent_reset_streams(mut self, n: usize) -> Self {
        self.http2.max_concurrent_reset_streams = n;
        self.choose(Chosen::CONCURRENT_RESETS);
        self
    }

    /// Set how long locally reset stream IDs are remembered. Default 1 s.
    ///
    /// A later frame on a forgotten ID is a connection `PROTOCOL_ERROR`.
    /// Zero is allowed.
    #[must_use]
    pub fn reset_stream_duration(mut self, dur: Duration) -> Self {
        self.http2.reset_stream_duration = dur;
        self.choose(Chosen::RESET_STREAM_DURATION);
        self
    }

    /// How long to wait for a PING acknowledgement before dropping the
    /// connection. Default 20 s. Values below 1 ms are raised to 1 ms.
    /// With HTTP/2 keepalive enabled, native Linux TCP sockets also use this
    /// duration as their user timeout unless separately overridden.
    /// Applies to every call shape.
    #[must_use]
    pub fn keep_alive_timeout(mut self, timeout: Duration) -> Self {
        self.http2.keep_alive_timeout = timeout.max(Duration::from_millis(1));
        self.choose(Chosen::KEEP_ALIVE_TIMEOUT);
        self
    }

    /// Set TCP_NODELAY on connected or accepted TCP sockets, including TLS.
    ///
    /// Defaults to `true`, disabling Nagle's algorithm. Unix sockets and
    /// caller-provided I/O do not have TCP options applied.
    #[must_use]
    pub fn tcp_nodelay(mut self, enabled: bool) -> Self {
        self.tcp_nodelay = enabled;
        self.choose(Chosen::TCP_NODELAY);
        self
    }

    /// Enable TCP keepalive after an idle period. It is off by default.
    ///
    /// Values below 1 ms are raised to 1 ms. Probe spacing and count use
    /// [`Self::tcp_keepalive_interval`] and [`Self::tcp_keepalive_retries`].
    /// This applies to TCP sockets, including TLS. Unix and in-memory I/O
    /// skip TCP tuning. See [`Self::tcp_nodelay`] for Nagle's algorithm.
    #[must_use]
    pub fn tcp_keepalive(mut self, time: Duration) -> Self {
        self.tcp_keepalive = Some(time.max(Duration::from_millis(1)));
        self.choose(Chosen::TCP_KEEPALIVE);
        self
    }

    /// Set TCP keepalive probe spacing (`TCP_KEEPINTVL`).
    ///
    /// Uses the OS default unless configured. Values below 1 ms become 1 ms.
    /// Only takes effect when [`Self::tcp_keepalive`] is enabled. Applies to
    /// TCP sockets, including TLS.
    #[must_use]
    pub fn tcp_keepalive_interval(mut self, interval: Duration) -> Self {
        self.tcp_keepalive_interval = Some(interval.max(Duration::from_millis(1)));
        self.choose(Chosen::TCP_KEEPALIVE_INTERVAL);
        self
    }

    /// Set gzip/deflate compression effort. Default 1.
    ///
    /// Zero stores data without compression. Level 9 is the highest effort.
    /// Values above 9 become 9. Only used when outbound compression is enabled.
    #[must_use]
    pub fn gzip_compression_level(mut self, level: u32) -> Self {
        self.gzip_compression_level = level.min(9);
        self.choose(Chosen::GZIP_LEVEL);
        self
    }

    /// Accept supported inbound compression algorithms. Enabled by default.
    ///
    /// Disabling this advertises only `identity` and rejects compressed
    /// messages with [`crate::Code::Unimplemented`] without inflating them.
    /// Outbound compression is configured separately.
    #[must_use]
    pub fn accept_compressed(mut self, accept: bool) -> Self {
        self.accept_compressed = accept;
        self.choose(Chosen::ACCEPT_COMPRESSED);
        self
    }

    /// Inbound and outbound message limits.
    #[must_use]
    pub fn limits(self) -> MessageLimits {
        self.limits
    }

    /// Per-stream send buffer cap in bytes. See [`Self::max_send_buffer_size`].
    #[must_use]
    pub fn send_buffer_size(self) -> usize {
        self.http2.max_send_buffer_size
    }

    /// Configured outbound gzip deflate level. See [`Self::gzip_compression_level`].
    #[must_use]
    pub fn gzip_level(self) -> u32 {
        self.gzip_compression_level
    }

    /// Last configured gzip/deflate selection. See [`Self::compression_codec`].
    /// An optional coding selected by [`Self::compression_algorithm`] cannot
    /// be represented by [`Codec`]. Use [`Self::send_algorithm`] to inspect
    /// the current outbound preference.
    #[must_use]
    pub fn send_codec(self) -> Codec {
        self.compression_codec
    }

    /// Configured outbound compression algorithm.
    #[must_use]
    pub fn send_algorithm(self) -> CompressionAlgorithm {
        self.compression_algorithm
    }

    /// Whether the endpoint accepts compressed messages.
    #[must_use]
    pub fn accepts_compressed(self) -> bool {
        self.accept_compressed
    }

    /// Configured HTTP/2 PING interval, if any. See [`Self::keep_alive_interval`].
    #[must_use]
    pub fn keep_alive_ping_interval(self) -> Option<Duration> {
        self.http2.keep_alive_interval
    }

    /// How long to wait for a PING acknowledgement. See [`Self::keep_alive_timeout`].
    #[must_use]
    pub fn keep_alive_ack_timeout(self) -> Duration {
        self.http2.keep_alive_timeout
    }

    /// Whether TCP_NODELAY is enabled. See [`Self::tcp_nodelay`].
    #[must_use]
    pub fn tcp_nodelay_enabled(self) -> bool {
        self.tcp_nodelay
    }

    /// Configured TCP keepalive idle time, if any. See [`Self::tcp_keepalive`].
    #[must_use]
    pub fn tcp_keepalive_period(self) -> Option<Duration> {
        self.tcp_keepalive
    }

    /// Configured TCP keepalive probe interval, if any. See
    /// [`Self::tcp_keepalive_interval`]. Applies to every call shape.
    #[must_use]
    pub fn tcp_keepalive_probe_interval(self) -> Option<Duration> {
        self.tcp_keepalive_interval
    }

    /// HTTP/2 per-stream receive window. See [`Self::initial_stream_window_size`].
    #[must_use]
    pub fn stream_window(self) -> u32 {
        self.http2.initial_stream_window_size
    }

    /// HTTP/2 per-connection receive window. See [`Self::initial_connection_window_size`].
    #[must_use]
    pub fn connection_window(self) -> u32 {
        self.http2.initial_connection_window_size
    }

    /// Whether adaptive receive windows are enabled. See [`Self::adaptive_window`].
    #[must_use]
    pub fn adaptive_window_enabled(self) -> bool {
        self.http2.adaptive_window
    }

    /// Adaptive receive-window starting point. See [`Self::adaptive_window_initial_size`].
    #[must_use]
    pub fn adaptive_window_initial(self) -> u32 {
        self.http2.adaptive_initial_window_size
    }

    /// Adaptive receive-window cap. See [`Self::adaptive_window_max_size`].
    #[must_use]
    pub fn adaptive_window_max(self) -> u32 {
        self.http2.adaptive_max_window_size
    }

    /// HTTP/2 `SETTINGS_MAX_FRAME_SIZE`. See [`Self::max_frame_size`].
    #[must_use]
    pub fn frame_size(self) -> u32 {
        self.http2.max_frame_size
    }

    /// HTTP/2 `SETTINGS_MAX_HEADER_LIST_SIZE`. See [`Self::max_header_list_size`].
    #[must_use]
    pub fn header_list_size(self) -> u32 {
        self.http2.max_header_list_size
    }

    /// HTTP/2 `SETTINGS_HEADER_TABLE_SIZE`. See [`Self::header_table_size`].
    #[must_use]
    pub fn header_table(self) -> u32 {
        self.http2.header_table_size
    }

    pub(crate) fn steady_receive_window(&self) -> u32 {
        self.http2.steady_receive_window()
    }

    /// Shared allowance for small DATA frames. See [`Self::data_frame_budget`].
    #[must_use]
    pub fn data_budget(self) -> usize {
        self.http2.data_budget()
    }

    /// Remotely-reset HTTP/2 streams waiting in the accept queue.
    /// See [`Self::max_pending_accept_reset_streams`]. Applies to every call shape.
    #[must_use]
    pub fn pending_accept_reset_streams(self) -> usize {
        self.http2.pending_accept_resets()
    }

    /// Locally-reset HTTP/2 streams caused by a peer protocol error.
    /// See [`Self::max_local_error_reset_streams`]. Applies to every call shape.
    #[must_use]
    pub fn local_error_reset_streams(self) -> usize {
        self.http2.max_local_error_reset_streams
    }

    /// Remembered locally-reset HTTP/2 stream IDs.
    /// See [`Self::max_concurrent_reset_streams`]. Applies to every call shape.
    #[must_use]
    pub fn concurrent_reset_streams(self) -> usize {
        self.http2.max_concurrent_reset_streams
    }

    /// Time locally-reset HTTP/2 stream IDs stay in memory.
    /// See [`Self::reset_stream_duration`]. Applies to every call shape.
    #[must_use]
    pub fn reset_stream_ttl(self) -> Duration {
        self.http2.reset_stream_duration
    }

    /// Configured maximum connection age, before jitter.
    #[must_use]
    pub fn connection_age(self) -> Option<Duration> {
        self.max_connection_age
    }

    /// Configured max connection idle, if any. See [`Self::max_connection_idle`].
    #[must_use]
    pub fn connection_idle(self) -> Option<Duration> {
        self.max_connection_idle
    }

    /// Time for accepted calls to drain after reaching the connection age limit.
    #[must_use]
    pub fn age_grace(self) -> Duration {
        self.max_connection_age_grace
    }

    pub(crate) fn keepalive(self) -> (Option<Duration>, Duration) {
        (self.http2.keep_alive_interval, self.http2.keep_alive_timeout)
    }

    pub(crate) fn wire(self) -> Wire {
        Wire {
            limits: self.limits,
            send_buffer: self.http2.max_send_buffer_size,
            accept_gzip: self.accept_compressed,
            send_codec: self.compression_algorithm,
            gzip_level: self.gzip_compression_level,
        }
    }
}
