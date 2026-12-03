//! TCP connect (optional source bind) and socket options after accept or connect.
//!
//! `socket2` is a safe wrapper around the same libc syscalls tokio already
//! issues. It does not compile C. Unix domain sockets skip this module.
//! `TCP_NODELAY` defaults on and is configurable on both client and server.

use crate::config::{ChannelConfig, ServerConfig};
use std::io::{Error, ErrorKind};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::{TcpSocket, TcpStream};

/// Dial `host`, optionally binding `local` first.
///
/// `local` `None` is [`TcpStream::connect`]. A bound address must share the
/// remote's family; otherwise the dial fails with [`ErrorKind::AddrNotAvailable`].
/// When `HTTPS_PROXY` is set and `host` is not bypassed, dials the proxy
/// and tunnels with `CONNECT` (A1, CH-09).
pub(crate) async fn connect(host: &str, local: Option<SocketAddr>) -> std::io::Result<TcpStream> {
    if let Some(tunneled) = dial_via_proxy(host, local).await? {
        return Ok(tunneled);
    }
    match local {
        None => TcpStream::connect(host).await,
        Some(local) => connect_bound(host, local).await,
    }
}

/// Dial a resolved address, optionally binding `local` first. Skips
/// name resolution: the resolver already chose `remote`. Proxying uses
/// the IP literal as the `CONNECT` target and for `NO_PROXY` matching;
/// domain rules cannot match here because the name is already resolved.
pub(crate) async fn connect_addr(
    remote: SocketAddr,
    local: Option<SocketAddr>,
) -> std::io::Result<TcpStream> {
    if let Some(tunneled) = dial_via_proxy(&remote.to_string(), local).await? {
        return Ok(tunneled);
    }
    match local {
        None => TcpStream::connect(remote).await,
        Some(local) => {
            if local.is_ipv4() != remote.is_ipv4() {
                return Err(Error::new(
                    ErrorKind::AddrNotAvailable,
                    format!("connect {remote} from {local}: address family mismatch"),
                ));
            }
            bind_connect(local, remote).await
        }
    }
}

/// Dial `target` (`host:port`) through the env-configured proxy, or
/// `None` when no proxy applies. `local` binds the proxy leg.
async fn dial_via_proxy(
    target: &str,
    local: Option<SocketAddr>,
) -> std::io::Result<Option<TcpStream>> {
    let Some(proxy) = crate::proxy::ProxyConfig::from_env() else {
        return Ok(None);
    };
    if proxy.bypasses(target) {
        return Ok(None);
    }
    let dial = proxy.dial();
    let stream = match local {
        None => TcpStream::connect(dial).await?,
        Some(local) => connect_bound(&dial, local).await?,
    };
    crate::proxy::tunnel(stream, target, &proxy).await.map(Some)
}

async fn connect_bound(host: &str, local: SocketAddr) -> std::io::Result<TcpStream> {
    let mut last_err = None;
    for remote in tokio::net::lookup_host(host).await? {
        if local.is_ipv4() != remote.is_ipv4() {
            continue;
        }
        match bind_connect(local, remote).await {
            Ok(stream) => return Ok(stream),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        Error::new(
            ErrorKind::AddrNotAvailable,
            format!("connect {host} from {local}: no usable address"),
        )
    }))
}

async fn bind_connect(local: SocketAddr, remote: SocketAddr) -> std::io::Result<TcpStream> {
    let socket = if local.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    socket.bind(local)?;
    socket.connect(remote).await
}

/// Tune a native accepted socket before the TLS or HTTP/2 handshake.
pub(crate) fn tune_server(tcp: &TcpStream, config: ServerConfig) -> std::io::Result<()> {
    tune_with_user_timeout(
        tcp,
        config.tcp_nodelay_enabled(),
        config.tcp_keepalive_period(),
        config.tcp_keepalive_probe_interval(),
        config.tcp_keepalive_probe_retries(),
        user_timeout(None, config.keepalive()),
    )
}

/// Tune a native client socket using its channel configuration.
pub(crate) fn tune_client(tcp: &TcpStream, config: ChannelConfig) -> std::io::Result<()> {
    tune_with_user_timeout(
        tcp,
        config.tcp_nodelay_enabled(),
        config.tcp_keepalive_period(),
        config.tcp_keepalive_probe_interval(),
        config.tcp_keepalive_probe_retries(),
        user_timeout(config.tcp_user_timeout_duration(), config.keepalive()),
    )
}

/// Apply `TCP_NODELAY`, the Linux user timeout, and optional `SO_KEEPALIVE`.
fn tune_with_user_timeout(
    tcp: &TcpStream,
    nodelay: bool,
    keepalive: Option<Duration>,
    keepalive_interval: Option<Duration>,
    keepalive_retries: Option<u32>,
    user_timeout: Option<Duration>,
) -> std::io::Result<()> {
    tcp.set_nodelay(nodelay)?;
    if let Some(timeout) = user_timeout {
        crate::proxy::set_user_timeout(tcp, timeout)?;
    }
    if let Some(time) = keepalive {
        let ka = socket2::TcpKeepalive::new().with_time(time);
        let ka = apply_keepalive_interval(ka, keepalive_interval);
        let ka = apply_keepalive_retries(ka, keepalive_retries);
        socket2::SockRef::from(tcp).set_tcp_keepalive(&ka)?;
    } else {
        let _ = (keepalive_interval, keepalive_retries);
    }
    Ok(())
}

// A18 uses the HTTP/2 ACK timeout only when the endpoint sends keepalive PINGs.
fn user_timeout(
    explicit: Option<Duration>,
    (interval, ack_timeout): (Option<Duration>, Duration),
) -> Option<Duration> {
    explicit.or_else(user_timeout_from_env).or_else(|| {
        // An interval without a representable first tick never arms PINGs.
        crate::timeout::deadline_from(interval).map(|_| ack_timeout)
    })
}

/// Parse the user-timeout env value (pure; milliseconds).
fn parse_user_timeout_ms(raw: &str) -> Option<Duration> {
    let ms: u64 = raw.trim().parse().ok()?;
    if ms == 0 {
        return None;
    }
    Some(Duration::from_millis(ms))
}

/// Read the user-timeout env var from the process environment.
fn user_timeout_from_env() -> Option<Duration> {
    std::env::var("PBRS_TCP_USER_TIMEOUT_MS")
        .ok()
        .and_then(|raw| parse_user_timeout_ms(&raw))
}

#[cfg(any(
    target_os = "android",
    target_os = "dragonfly",
    target_os = "emscripten",
    target_os = "freebsd",
    target_os = "fuchsia",
    target_os = "illumos",
    target_os = "ios",
    target_os = "visionos",
    target_os = "linux",
    target_os = "macos",
    target_os = "netbsd",
    target_os = "tvos",
    target_os = "watchos",
    target_os = "windows",
    target_os = "nuttx",
    all(target_os = "wasi", not(target_env = "p1")),
))]
fn apply_keepalive_interval(
    ka: socket2::TcpKeepalive,
    interval: Option<Duration>,
) -> socket2::TcpKeepalive {
    match interval {
        Some(interval) => ka.with_interval(interval),
        None => ka,
    }
}

#[cfg(not(any(
    target_os = "android",
    target_os = "dragonfly",
    target_os = "emscripten",
    target_os = "freebsd",
    target_os = "fuchsia",
    target_os = "illumos",
    target_os = "ios",
    target_os = "visionos",
    target_os = "linux",
    target_os = "macos",
    target_os = "netbsd",
    target_os = "tvos",
    target_os = "watchos",
    target_os = "windows",
    target_os = "nuttx",
    all(target_os = "wasi", not(target_env = "p1")),
)))]
fn apply_keepalive_interval(
    ka: socket2::TcpKeepalive,
    _interval: Option<Duration>,
) -> socket2::TcpKeepalive {
    ka
}

#[cfg(any(
    target_os = "android",
    target_os = "dragonfly",
    target_os = "emscripten",
    target_os = "freebsd",
    target_os = "fuchsia",
    target_os = "illumos",
    target_os = "ios",
    target_os = "visionos",
    target_os = "linux",
    target_os = "macos",
    target_os = "netbsd",
    target_os = "tvos",
    target_os = "watchos",
    target_os = "windows",
    target_os = "nuttx",
    all(target_os = "wasi", not(target_env = "p1")),
))]
fn apply_keepalive_retries(
    ka: socket2::TcpKeepalive,
    retries: Option<u32>,
) -> socket2::TcpKeepalive {
    match retries {
        Some(retries) => ka.with_retries(retries),
        None => ka,
    }
}

#[cfg(not(any(
    target_os = "android",
    target_os = "dragonfly",
    target_os = "emscripten",
    target_os = "freebsd",
    target_os = "fuchsia",
    target_os = "illumos",
    target_os = "ios",
    target_os = "visionos",
    target_os = "linux",
    target_os = "macos",
    target_os = "netbsd",
    target_os = "tvos",
    target_os = "watchos",
    target_os = "windows",
    target_os = "nuttx",
    all(target_os = "wasi", not(target_env = "p1")),
)))]
fn apply_keepalive_retries(
    ka: socket2::TcpKeepalive,
    _retries: Option<u32>,
) -> socket2::TcpKeepalive {
    ka
}

#[cfg(test)]
mod tests {
    use super::{connect, tune_client, tune_server};
    use crate::config::{ChannelConfig, ServerConfig};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::time::Duration;
    use tokio::net::{TcpListener, TcpStream};

    const PROVE_TIMEOUT: Duration = Duration::from_secs(2);

    /// macOS `lo0` has only `127.0.0.1`; `127.0.0.2` is `AddrNotAvailable`.
    fn loopback_alias() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2))
    }

    /// Kernel-chosen IPv4 toward a public address is a candidate, not a proof.
    fn udp_route_ipv4() -> Option<Ipv4Addr> {
        let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        socket.connect((Ipv4Addr::new(8, 8, 8, 8), 443)).ok()?;
        match socket.local_addr().ok()?.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
            _ => None,
        }
    }

    fn source_bind_candidates() -> impl Iterator<Item = IpAddr> {
        let alias = loopback_alias();
        let routed = udp_route_ipv4()
            .map(IpAddr::V4)
            .filter(move |ip| *ip != alias);
        std::iter::once(alias).chain(routed)
    }

    async fn prove_bound_source(source: IpAddr) -> bool {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
            return false;
        };
        let Ok(addr) = listener.local_addr() else {
            return false;
        };
        let bind = SocketAddr::new(source, 0);
        let client =
            match tokio::time::timeout(PROVE_TIMEOUT, connect(&addr.to_string(), Some(bind))).await
            {
                Ok(Ok(stream)) => stream,
                Ok(Err(_)) | Err(_) => return false,
            };
        let peer = match tokio::time::timeout(PROVE_TIMEOUT, listener.accept()).await {
            Ok(Ok((_, peer))) => peer,
            Ok(Err(_)) | Err(_) => return false,
        };
        peer.ip() == source
            && client
                .local_addr()
                .is_ok_and(|local| local.ip() == peer.ip())
    }

    async fn proven_bound_source_ip() -> IpAddr {
        let mut last = None;
        for source in source_bind_candidates() {
            if prove_bound_source(source).await {
                return source;
            }
            last = Some(source);
        }
        panic!("no candidate proves source bind (last {last:?}); AddrNotAvailable is not success");
    }

    #[tokio::test]
    async fn tune_sets_nodelay_and_optional_keepalive() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = TcpStream::connect(addr).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();

        tune_client(
            &client,
            ChannelConfig::new()
                .tcp_keepalive(Duration::from_secs(15))
                .tcp_keepalive_interval(Duration::from_secs(5))
                .tcp_keepalive_retries(3),
        )
        .unwrap();
        assert!(client.nodelay().unwrap());
        assert!(socket2::SockRef::from(&client).keepalive().unwrap());

        tune_server(
            &server,
            ServerConfig::new()
                .tcp_nodelay(false)
                .tcp_keepalive_interval(Duration::from_secs(5))
                .tcp_keepalive_retries(3),
        )
        .unwrap();
        assert!(!server.nodelay().unwrap());
        tune_server(&server, ServerConfig::new()).unwrap();
        assert!(server.nodelay().unwrap());
        assert!(!socket2::SockRef::from(&server).keepalive().unwrap());
    }

    #[tokio::test]
    async fn tune_client_sets_tcp_user_timeout_independently_of_keepalive() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (_server, _) = listener.accept().await.unwrap();

        let config = ChannelConfig::new();
        tune_client(&client, config).unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(
            crate::proxy::get_user_timeout(&client).unwrap(),
            super::user_timeout_from_env()
                .map(|timeout| timeout.min(Duration::from_millis(2_147_483_647)))
        );

        let timeout = Duration::from_millis(1_250);
        tune_client(&client, config.tcp_user_timeout(timeout)).unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(
            crate::proxy::get_user_timeout(&client).unwrap(),
            Some(timeout)
        );
        assert!(!socket2::SockRef::from(&client).keepalive().unwrap());

        tune_client(&client, config.tcp_user_timeout(Duration::ZERO)).unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(crate::proxy::get_user_timeout(&client).unwrap(), None);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a18_uses_http2_keepalive_timeout_on_native_client_and_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (server, _) = listener.accept().await.unwrap();
        let interval = Duration::from_secs(60);
        let client_config = ChannelConfig::new().keep_alive_interval(interval);
        let server_config = ServerConfig::new().keep_alive_interval(interval);
        // An environment override remains authoritative, even when PINGs are enabled.
        let expected = |duration| {
            Some(
                super::user_timeout_from_env()
                    .unwrap_or(duration)
                    .min(Duration::from_millis(2_147_483_647)),
            )
        };
        tune_server(
            &server,
            ServerConfig::new().keep_alive_interval(Duration::MAX),
        )
        .unwrap();
        assert_eq!(
            crate::proxy::get_user_timeout(&server).unwrap(),
            super::user_timeout_from_env()
                .map(|timeout| timeout.min(Duration::from_millis(2_147_483_647)))
        );
        tune_client(&client, client_config).unwrap();
        assert_eq!(
            crate::proxy::get_user_timeout(&client).unwrap(),
            expected(Duration::from_secs(20))
        );
        for timeout in [Duration::from_millis(1_250), Duration::MAX] {
            tune_server(&server, server_config.keep_alive_timeout(timeout)).unwrap();
            tune_client(&client, client_config.keep_alive_timeout(timeout)).unwrap();
            for socket in [&server, &client] {
                assert_eq!(
                    crate::proxy::get_user_timeout(socket).unwrap(),
                    expected(timeout)
                );
                assert!(!socket2::SockRef::from(socket).keepalive().unwrap());
            }
        }
        tune_client(&client, client_config.tcp_user_timeout(Duration::ZERO)).unwrap();
        assert_eq!(crate::proxy::get_user_timeout(&client).unwrap(), None);
    }

    #[tokio::test]
    async fn connect_bound_source_is_the_peer_ip() {
        let bound_source = SocketAddr::new(proven_bound_source_ip().await, 0);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::time::timeout(
            PROVE_TIMEOUT,
            connect(&addr.to_string(), Some(bound_source)),
        )
        .await
        .expect("bound connect timed out")
        .unwrap();
        let (_server, peer) = listener.accept().await.unwrap();
        assert_eq!(peer.ip(), bound_source.ip());
        assert_eq!(client.local_addr().unwrap().ip(), peer.ip());
    }

    #[tokio::test]
    async fn connect_unbound_still_dials() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = connect(&addr.to_string(), None).await.unwrap();
        let (_server, peer) = listener.accept().await.unwrap();
        assert_eq!(peer.ip(), client.local_addr().unwrap().ip());
    }

    #[tokio::test]
    async fn connect_bound_literal_mismatch_is_no_usable_address() {
        // A lone literal of the wrong family is skipped by the lookup
        // loop, leaving "no usable address" (no dial is attempted).
        // Locks the error a future literal fast path must preserve.
        let local = SocketAddr::new(loopback_alias(), 0);
        let err = connect("[::1]:1", Some(local)).await.expect_err("mismatch");
        assert_eq!(err.kind(), std::io::ErrorKind::AddrNotAvailable);
        assert!(
            err.to_string().contains("no usable address"),
            "{}",
            err.to_string()
        );
    }

    #[tokio::test]
    async fn absent_proxy_env_means_direct_dial() {
        // No env mutation (which would need cross-test serialization):
        // when neither proxy variable is set, the full config parse
        // yields no proxy and the dial path skips tunneling. The
        // proxy-set paths are covered by tests/proxy.rs.
        if std::env::var_os("HTTPS_PROXY").is_none() && std::env::var_os("https_proxy").is_none() {
            assert!(crate::proxy::ProxyConfig::from_env().is_none());
            let tunneled = super::dial_via_proxy("127.0.0.1:9", None).await.unwrap();
            assert!(tunneled.is_none());
        }
    }
}
