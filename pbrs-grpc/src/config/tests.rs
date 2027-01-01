use super::{ChannelConfig, ServerConfig};
use std::time::Duration;

#[test]
fn explicit_default_disables_automatic_response_reserve() {
    let defaults = ChannelConfig::new();
    assert!(!defaults.data_frame_budget_explicit);
    let first_connection_builder = defaults.h2_builder();
    let later_connection_builder = defaults.h2_builder();
    assert!(first_connection_builder.default_small_data_reserve_enabled());
    assert!(later_connection_builder.default_small_data_reserve_enabled());
    let explicit = defaults.data_frame_budget(super::DEFAULT_DATA_FRAME_BUDGET);
    assert!(explicit.data_frame_budget_explicit);
    assert!(!explicit.h2_builder().default_small_data_reserve_enabled());
    let zero = defaults.data_frame_budget(0);
    assert!(zero.data_frame_budget_explicit);
    assert!(!zero.h2_builder().default_small_data_reserve_enabled());
}

#[test]
fn socket_and_idle_ping_policies_preserve_defaults_and_remain_independent() {
    assert!(ServerConfig::new().tcp_nodelay_enabled());
    assert!(ChannelConfig::new().tcp_nodelay_enabled());
    assert!(!ServerConfig::new().tcp_nodelay(false).tcp_nodelay_enabled());
    assert!(
        !ChannelConfig::new()
            .tcp_nodelay(false)
            .tcp_nodelay_enabled()
    );
    assert!(!ChannelConfig::new().keep_alive_while_idle_enabled());
    let while_idle = ChannelConfig::new().keep_alive_while_idle(true);
    assert!(while_idle.keep_alive_while_idle_enabled());
    assert_eq!(while_idle.keep_alive_ping_interval(), None);
    assert_eq!(
        while_idle
            .keep_alive_interval(Duration::ZERO)
            .keep_alive_ping_interval(),
        Some(Duration::from_millis(1)),
    );
    assert_eq!(
        ServerConfig::new()
            .keep_alive_interval(Duration::ZERO)
            .keep_alive_ping_interval(),
        Some(Duration::from_millis(1)),
    );
}

#[test]
fn fixed_window_overrides_are_independent() {
    let stream = 12 * 1024 * 1024;
    let connection = 15 * 1024 * 1024;
    let client = ChannelConfig::new().initial_stream_window_size(stream);
    let server = ServerConfig::new().initial_stream_window_size(stream);
    assert_eq!(client.connection_window(), super::DEFAULT_WINDOW_SIZE);
    assert_eq!(server.connection_window(), super::DEFAULT_WINDOW_SIZE);
    let client = client.initial_connection_window_size(connection);
    let server = server.initial_connection_window_size(connection);
    assert_eq!(client.stream_window(), stream);
    assert_eq!(server.stream_window(), stream);
    assert_eq!(client.connection_window(), connection);
    assert_eq!(server.connection_window(), connection);
}

#[test]
fn server_defaults_are_safe() {
    let config = ServerConfig::new();
    assert_eq!(config.limits().max_decoding(), Some(4 * 1024 * 1024));
    assert_eq!(config.send_buffer_size(), 1024 * 1024);
    assert_eq!(config.rpc_timeout(), None);
    assert_eq!(config.connection_limit(), None);
    assert_eq!(config.concurrent_rpc_limit(), None);
    assert_eq!(config.tcp_keepalive_period(), None);
    assert_eq!(config.tcp_keepalive_probe_interval(), None);
    assert_eq!(config.tcp_keepalive_probe_retries(), None);
    assert_eq!(ChannelConfig::new().tcp_keepalive_probe_interval(), None);
    assert_eq!(ChannelConfig::new().tcp_keepalive_probe_retries(), None);
    assert_eq!(ChannelConfig::new().bound_local_address(), None);
    assert_eq!(config.keep_alive_ping_interval(), None);
    assert_eq!(config.stream_window(), super::DEFAULT_STREAM_WINDOW_SIZE);
    assert_eq!(ChannelConfig::new().stream_window(), config.stream_window());
    assert_eq!(
        ChannelConfig::new().connection_window(),
        config.connection_window()
    );
    assert_eq!(config.connection_window(), super::DEFAULT_WINDOW_SIZE);
    assert!(!config.adaptive_window_enabled());
    assert_eq!(
        config.adaptive_window_initial(),
        super::DEFAULT_ADAPTIVE_WINDOW_INITIAL_SIZE
    );
    assert_eq!(
        config.adaptive_window_max(),
        super::DEFAULT_ADAPTIVE_WINDOW_MAX_SIZE
    );
    assert!(!ChannelConfig::new().adaptive_window_enabled());
    assert_eq!(
        ChannelConfig::new().adaptive_window_initial(),
        super::DEFAULT_ADAPTIVE_WINDOW_INITIAL_SIZE
    );
    assert_eq!(
        ChannelConfig::new().adaptive_window_max(),
        super::DEFAULT_ADAPTIVE_WINDOW_MAX_SIZE
    );
    assert!(
        ServerConfig::new()
            .adaptive_window(true)
            .adaptive_window_enabled()
    );
    assert!(
        ChannelConfig::new()
            .adaptive_window(true)
            .adaptive_window_enabled()
    );
    assert_eq!(
        ServerConfig::new()
            .adaptive_window_initial_size(0)
            .adaptive_window_initial(),
        1
    );
    assert_eq!(
        ChannelConfig::new()
            .adaptive_window_max_size(0)
            .adaptive_window_max(),
        1
    );
    assert_eq!(config.frame_size(), super::DEFAULT_MAX_FRAME_SIZE);
    assert_eq!(
        config.concurrent_streams(),
        super::DEFAULT_MAX_CONCURRENT_STREAMS
    );
    assert_eq!(
        config.header_list_size(),
        super::DEFAULT_MAX_HEADER_LIST_SIZE
    );
    assert_eq!(config.header_table(), super::DEFAULT_HEADER_TABLE_SIZE);
    assert_eq!(
        ChannelConfig::new().header_table(),
        super::DEFAULT_HEADER_TABLE_SIZE
    );
    assert_eq!(ServerConfig::new().header_table_size(0).header_table(), 0);
    assert_eq!(ChannelConfig::new().header_table_size(0).header_table(), 0);
    assert_eq!(
        ServerConfig::new().header_table_size(8192).header_table(),
        8192
    );
    assert_eq!(
        ChannelConfig::new().header_table_size(8192).header_table(),
        8192
    );
    // The derived budget covers what the other limits already allow.
    assert_eq!(config.data_budget(), 8 * 1024 * 1024);
    assert_eq!(ChannelConfig::new().data_budget(), 8 * 1024 * 1024);
    let small = ServerConfig::new().initial_connection_window_size(65_535);
    assert_eq!(small.data_budget(), 256 * 256);
    assert_eq!(small.max_concurrent_streams(1000).data_budget(), 256_000);
    assert_eq!(
        small.max_concurrent_streams(u32::MAX).data_budget(),
        256 * 1024
    );
    assert_eq!(small.max_concurrent_streams(1).data_budget(), 65_535 / 2);
    assert_eq!(
        small
            .initial_connection_window_size(1)
            .max_concurrent_streams(1)
            .data_budget(),
        super::DEFAULT_DATA_FRAME_BUDGET
    );
    assert_eq!(
        small
            .adaptive_window(true)
            .adaptive_window_max_size(4 * 1024 * 1024)
            .data_budget(),
        2 * 1024 * 1024
    );
    assert_eq!(
        ServerConfig::new().data_frame_budget(512).data_budget(),
        512
    );
    assert_eq!(
        ChannelConfig::new().data_frame_budget(512).data_budget(),
        512
    );
    assert_eq!(ServerConfig::new().data_frame_budget(0).data_budget(), 0);
    assert_eq!(
        config.pending_accept_reset_streams(),
        super::DEFAULT_MAX_PENDING_ACCEPT_RESET_STREAMS
    );
    assert_eq!(
        config.local_error_reset_streams(),
        super::DEFAULT_MAX_LOCAL_ERROR_RESET_STREAMS
    );
    assert_eq!(
        ChannelConfig::new().pending_accept_reset_streams(),
        super::DEFAULT_MAX_PENDING_ACCEPT_RESET_STREAMS
    );
    assert_eq!(
        ChannelConfig::new().local_error_reset_streams(),
        super::DEFAULT_MAX_LOCAL_ERROR_RESET_STREAMS
    );
    assert_eq!(
        ServerConfig::new()
            .max_concurrent_streams(1000)
            .pending_accept_reset_streams(),
        1000
    );
    assert_eq!(
        ServerConfig::new()
            .max_concurrent_streams(u32::MAX)
            .pending_accept_reset_streams(),
        1024
    );
    assert_eq!(
        ServerConfig::new()
            .max_pending_accept_reset_streams(5)
            .pending_accept_reset_streams(),
        5
    );
    assert_eq!(
        ChannelConfig::new()
            .max_pending_accept_reset_streams(5)
            .pending_accept_reset_streams(),
        5
    );
    assert_eq!(
        ServerConfig::new()
            .max_pending_accept_reset_streams(0)
            .pending_accept_reset_streams(),
        0
    );
    assert_eq!(
        ServerConfig::new()
            .max_local_error_reset_streams(5)
            .local_error_reset_streams(),
        5
    );
    assert_eq!(
        ChannelConfig::new()
            .max_local_error_reset_streams(5)
            .local_error_reset_streams(),
        5
    );
    assert_eq!(
        ServerConfig::new()
            .max_local_error_reset_streams(0)
            .local_error_reset_streams(),
        0
    );
    assert_eq!(
        config.concurrent_reset_streams(),
        super::DEFAULT_MAX_CONCURRENT_RESET_STREAMS
    );
    assert_eq!(
        ChannelConfig::new().concurrent_reset_streams(),
        super::DEFAULT_MAX_CONCURRENT_RESET_STREAMS
    );
    assert_eq!(
        ServerConfig::new()
            .max_concurrent_reset_streams(1)
            .concurrent_reset_streams(),
        1
    );
    assert_eq!(
        ChannelConfig::new()
            .max_concurrent_reset_streams(1)
            .concurrent_reset_streams(),
        1
    );
    assert_eq!(
        ServerConfig::new()
            .max_concurrent_reset_streams(0)
            .concurrent_reset_streams(),
        0
    );
    assert_eq!(
        ChannelConfig::new()
            .max_concurrent_reset_streams(0)
            .concurrent_reset_streams(),
        0
    );
    assert_eq!(
        config.reset_stream_ttl(),
        super::DEFAULT_RESET_STREAM_DURATION
    );
    assert_eq!(
        ChannelConfig::new().reset_stream_ttl(),
        super::DEFAULT_RESET_STREAM_DURATION
    );
    assert_eq!(
        ServerConfig::new()
            .reset_stream_duration(Duration::from_secs(10))
            .reset_stream_ttl(),
        Duration::from_secs(10)
    );
    assert_eq!(
        ChannelConfig::new()
            .reset_stream_duration(Duration::from_secs(10))
            .reset_stream_ttl(),
        Duration::from_secs(10)
    );
    assert_eq!(
        ServerConfig::new()
            .reset_stream_duration(Duration::ZERO)
            .reset_stream_ttl(),
        Duration::ZERO
    );
    assert_eq!(
        ChannelConfig::new()
            .reset_stream_duration(Duration::ZERO)
            .reset_stream_ttl(),
        Duration::ZERO
    );
    assert_eq!(config.handshake_wait(), super::DEFAULT_CONNECT_TIMEOUT);
    assert_eq!(config.connection_age(), None);
    assert_eq!(config.connection_idle(), None);
    assert_eq!(config.age_grace(), super::DEFAULT_MAX_CONNECTION_AGE_GRACE);
    assert!(!config.compresses_outbound());
    assert!(config.accepts_compressed());
    assert_eq!(ChannelConfig::new().connection_idle(), None);
    assert_eq!(ChannelConfig::new().connection_age(), None);
    assert_eq!(
        ChannelConfig::new().age_grace(),
        super::DEFAULT_MAX_CONNECTION_AGE_GRACE
    );
    assert_eq!(ChannelConfig::new().rpc_timeout(), None);
    assert_eq!(ChannelConfig::new().concurrent_rpc_limit(), None);
    assert!(!ChannelConfig::new().waits_for_ready());
    assert!(ChannelConfig::new().wait_for_ready(true).waits_for_ready());
    assert!(ChannelConfig::new().accepts_compressed());
    assert!(
        !ChannelConfig::new()
            .accept_compressed(false)
            .accepts_compressed()
    );
    assert!(
        !ServerConfig::new()
            .accept_compressed(false)
            .accepts_compressed()
    );
    assert_eq!(config.gzip_level(), super::DEFAULT_GZIP_COMPRESSION_LEVEL);
    assert_eq!(
        ChannelConfig::new().gzip_level(),
        super::DEFAULT_GZIP_COMPRESSION_LEVEL
    );
    assert_eq!(
        ServerConfig::new().gzip_compression_level(9).gzip_level(),
        9
    );
    assert_eq!(
        ServerConfig::new().gzip_compression_level(0).gzip_level(),
        0
    );
    assert_eq!(
        ServerConfig::new().gzip_compression_level(10).gzip_level(),
        9
    );
    assert_eq!(
        ChannelConfig::new().gzip_compression_level(9).gzip_level(),
        9
    );
    assert_eq!(
        ChannelConfig::new().gzip_compression_level(10).gzip_level(),
        9
    );
    assert_eq!(ServerConfig::new().wire().gzip_level, 1);
    assert_eq!(
        ServerConfig::new()
            .gzip_compression_level(9)
            .wire()
            .gzip_level,
        9
    );
    assert_eq!(
        ChannelConfig::new()
            .gzip_compression_level(0)
            .wire()
            .gzip_level,
        0
    );
}

#[test]
fn channel_rpc_cap_never_zero() {
    assert_eq!(
        ChannelConfig::new()
            .max_concurrent_rpcs(0)
            .concurrent_rpc_limit(),
        Some(1)
    );
}

#[test]
fn server_timeout_and_connection_cap_round_trip() {
    let config = ServerConfig::new()
        .timeout(Duration::from_millis(0))
        .max_concurrent_connections(4)
        .max_concurrent_rpcs(0);
    assert_eq!(config.rpc_timeout(), Some(Duration::from_millis(1)));
    assert_eq!(config.connection_limit(), Some(4));
    assert_eq!(config.concurrent_rpc_limit(), Some(1));
}

#[test]
fn channel_timeout_never_zero() {
    assert_eq!(
        ChannelConfig::new()
            .timeout(Duration::from_millis(0))
            .rpc_timeout(),
        Some(Duration::from_millis(1))
    );
}

#[test]
fn channel_tcp_user_timeout_preserves_zero_and_bounds_positive_values() {
    let config = ChannelConfig::new();
    assert_eq!(config.tcp_user_timeout_duration(), None);
    for (configured, expected) in [
        (Duration::ZERO, Duration::ZERO),
        (Duration::from_nanos(1), Duration::from_millis(1)),
        (Duration::from_micros(1_500), Duration::from_millis(1)),
        (Duration::from_secs(3), Duration::from_secs(3)),
        (Duration::MAX, Duration::from_millis(2_147_483_647)),
    ] {
        assert_eq!(
            config
                .tcp_user_timeout(configured)
                .tcp_user_timeout_duration(),
            Some(expected)
        );
    }
}

#[test]
fn tcp_keepalive_never_zero() {
    assert_eq!(
        ServerConfig::new()
            .tcp_keepalive(Duration::from_millis(0))
            .tcp_keepalive_period(),
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        ChannelConfig::new()
            .tcp_keepalive(Duration::from_millis(0))
            .tcp_keepalive_period(),
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        ServerConfig::new()
            .tcp_keepalive_interval(Duration::from_millis(0))
            .tcp_keepalive_probe_interval(),
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        ChannelConfig::new()
            .tcp_keepalive_interval(Duration::from_millis(0))
            .tcp_keepalive_probe_interval(),
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        ChannelConfig::new()
            .tcp_keepalive_interval(Duration::from_secs(5))
            .tcp_keepalive_period(),
        None
    );
    assert_eq!(
        ServerConfig::new()
            .tcp_keepalive_retries(0)
            .tcp_keepalive_probe_retries(),
        Some(1)
    );
    assert_eq!(
        ChannelConfig::new()
            .tcp_keepalive_retries(0)
            .tcp_keepalive_probe_retries(),
        Some(1)
    );
    assert_eq!(
        ChannelConfig::new()
            .tcp_keepalive_retries(5)
            .tcp_keepalive_period(),
        None
    );
}

#[test]
fn channel_connections_never_zero() {
    assert_eq!(ChannelConfig::new().connections(0).connection_count(), 1);
}

#[test]
fn stream_buffer_never_zero() {
    assert_eq!(
        ChannelConfig::new().stream_buffer(0).stream_buffer_size(),
        1
    );
}

#[test]
fn keep_alive_timeout_never_zero() {
    assert_eq!(
        ServerConfig::new()
            .keep_alive_timeout(Duration::from_millis(0))
            .keepalive()
            .1,
        Duration::from_millis(1)
    );
    assert_eq!(
        ChannelConfig::new()
            .keep_alive_timeout(Duration::from_millis(0))
            .keepalive()
            .1,
        Duration::from_millis(1)
    );
}

#[test]
fn connect_timeout_never_zero() {
    assert_eq!(
        ChannelConfig::new()
            .connect_timeout(Duration::from_millis(0))
            .dial_timeout(),
        Duration::from_millis(1)
    );
    assert_eq!(
        ServerConfig::new()
            .handshake_timeout(Duration::from_millis(0))
            .handshake_wait(),
        Duration::from_millis(1)
    );
}

#[test]
fn connection_age_never_zero() {
    let config = ServerConfig::new()
        .max_connection_age(Duration::from_millis(0))
        .max_connection_idle(Duration::from_millis(0))
        .max_connection_age_grace(Duration::from_millis(0));
    let (age, idle, grace) = config.connection_lifetime();
    assert_eq!(age, Some(Duration::from_millis(1)));
    assert_eq!(idle, Some(Duration::from_millis(1)));
    assert_eq!(grace, Duration::from_millis(1));
    assert_eq!(config.connection_age(), Some(Duration::from_millis(1)));
    assert_eq!(config.connection_idle(), Some(Duration::from_millis(1)));
    assert_eq!(config.age_grace(), Duration::from_millis(1));
    assert_eq!(
        ChannelConfig::new()
            .max_connection_idle(Duration::from_millis(0))
            .connection_idle(),
        Some(Duration::from_millis(1))
    );
    let channel_age = ChannelConfig::new()
        .max_connection_age(Duration::from_millis(0))
        .max_connection_age_grace(Duration::from_millis(0));
    assert_eq!(channel_age.connection_age(), Some(Duration::from_millis(1)));
    assert_eq!(channel_age.age_grace(), Duration::from_millis(1));
}

#[test]
fn http2_knobs_round_trip() {
    let server = ServerConfig::new()
        .initial_stream_window_size(1)
        .initial_connection_window_size(2)
        .max_frame_size(16_384)
        .max_concurrent_streams(8)
        .max_header_list_size(32)
        .header_table_size(2048)
        .data_frame_budget(512)
        .max_pending_accept_reset_streams(3)
        .max_local_error_reset_streams(7)
        .max_concurrent_reset_streams(5)
        .reset_stream_duration(Duration::from_secs(10));
    assert_eq!(server.stream_window(), 1);
    assert_eq!(server.connection_window(), 2);
    assert_eq!(server.frame_size(), 16_384);
    assert_eq!(server.concurrent_streams(), 8);
    assert_eq!(server.header_list_size(), 32);
    assert_eq!(server.header_table(), 2048);
    assert_eq!(server.data_budget(), 512);
    assert_eq!(server.pending_accept_reset_streams(), 3);
    assert_eq!(server.local_error_reset_streams(), 7);
    assert_eq!(server.concurrent_reset_streams(), 5);
    assert_eq!(server.reset_stream_ttl(), Duration::from_secs(10));

    let channel = ChannelConfig::new()
        .initial_stream_window_size(3)
        .initial_connection_window_size(4)
        .max_frame_size(16_384)
        .max_concurrent_streams(9)
        .max_header_list_size(64)
        .header_table_size(1024)
        .data_frame_budget(768)
        .max_pending_accept_reset_streams(11)
        .max_local_error_reset_streams(13)
        .max_concurrent_reset_streams(17)
        .reset_stream_duration(Duration::from_secs(4));
    assert_eq!(channel.stream_window(), 3);
    assert_eq!(channel.connection_window(), 4);
    assert_eq!(channel.frame_size(), 16_384);
    assert_eq!(channel.concurrent_streams(), 9);
    assert_eq!(channel.header_list_size(), 64);
    assert_eq!(channel.header_table(), 1024);
    assert_eq!(channel.data_budget(), 768);
    assert_eq!(channel.pending_accept_reset_streams(), 11);
    assert_eq!(channel.local_error_reset_streams(), 13);
    assert_eq!(channel.concurrent_reset_streams(), 17);
    assert_eq!(channel.reset_stream_ttl(), Duration::from_secs(4));
    assert!(!ChannelConfig::new().compresses_outbound());
    assert!(
        ChannelConfig::new()
            .send_compressed(true)
            .compresses_outbound()
    );
    assert!(
        ServerConfig::new()
            .send_compressed(true)
            .compresses_outbound()
    );
    assert!(ChannelConfig::new().wire().accept_gzip);
    assert!(
        !ChannelConfig::new()
            .accept_compressed(false)
            .wire()
            .accept_gzip
    );
    assert!(ServerConfig::new().wire().accept_gzip);
    assert!(
        !ServerConfig::new()
            .accept_compressed(false)
            .wire()
            .accept_gzip
    );
}

#[test]
fn age_jitter_is_plus_or_minus_ten_percent() {
    let age = Duration::from_secs(100);
    assert_eq!(super::jitter_age(age, 0), Duration::from_secs(90));
    assert_eq!(super::jitter_age(age, 200), Duration::from_secs(110));
    assert_ne!(super::jitter_age(age, 1), super::jitter_age(age, 2));
}

#[test]
fn age_jitter_preserves_durations_beyond_u64_nanoseconds() {
    let age = Duration::from_secs(20_000_000_000);
    assert_eq!(
        super::jitter_age(age, 0),
        Duration::from_secs(18_000_000_000)
    );
    assert_eq!(
        super::jitter_age(age, 200),
        Duration::from_secs(22_000_000_000)
    );
    let fractional = age + Duration::from_nanos(1_000);
    assert_eq!(
        super::jitter_age(fractional, 200),
        Duration::from_secs(22_000_000_000) + Duration::from_nanos(1_100)
    );
}

#[test]
fn age_jitter_only_saturates_at_duration_maximum() {
    assert!(super::jitter_age(Duration::MAX, 0) < Duration::MAX);
    assert_eq!(super::jitter_age(Duration::MAX, 100), Duration::MAX);
    assert_eq!(super::jitter_age(Duration::MAX, 200), Duration::MAX);
}

#[test]
fn local_address_round_trips() {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 2], 0));
    assert_eq!(
        ChannelConfig::new()
            .local_address(addr)
            .bound_local_address(),
        Some(addr)
    );
}

#[test]
fn fixed_settings_respect_http2_ranges_before_handshake() {
    // RFC 9113 sections 5.2 and 6.5.2. The connection's initial credit
    // and a single stream's initial credit are independent.
    for (requested, frame, window) in [
        (0, 16_384, 0),
        (16_383, 16_384, 16_383),
        (16_384, 16_384, 16_384),
        (16_385, 16_385, 16_385),
        (16_777_215, 16_777_215, 16_777_215),
        (16_777_216, 16_777_215, 16_777_216),
        (u32::MAX, 16_777_215, (1 << 31) - 1),
    ] {
        let channel = ChannelConfig::new()
            .initial_stream_window_size(requested)
            .initial_connection_window_size(requested)
            .max_frame_size(requested)
            .max_send_buffer_size(usize::MAX);
        let server = ServerConfig::new()
            .initial_stream_window_size(requested)
            .initial_connection_window_size(requested)
            .max_frame_size(requested)
            .max_send_buffer_size(usize::MAX);
        assert_eq!(channel.http2, server.http2);
        assert_eq!(channel.stream_window(), window);
        assert_eq!(channel.connection_window(), window);
        assert_eq!(channel.frame_size(), frame);
        assert_eq!(channel.wire().send_buffer, u32::MAX as usize);
        assert_eq!(server.send_buffer_size(), channel.send_buffer_size());
        let _ = (channel.h2_builder(), server.h2_builder());
    }
}
