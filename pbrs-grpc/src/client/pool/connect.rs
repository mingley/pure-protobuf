//! Establish TCP, Unix and TLS connections and drive the HTTP/2 handshake.

use super::*;
use crate::tls::TlsTcp;
use crate::transport::hosted::Host;

#[cfg(unix)]
pub(super) async fn handshake(
    endpoint: &Endpoint,
    config: &DialConfig,
    tls: Option<&ClientTls>,
) -> Result<Dialed, Status> {
    handshake_with_executor(
        endpoint,
        config,
        tls,
        &crate::executor::TaskExecutor::default(),
    )
    .await
}

pub(super) async fn handshake_with_executor(
    endpoint: &Endpoint,
    config: &DialConfig,
    tls: Option<&ClientTls>,
    executor: &crate::executor::TaskExecutor,
) -> Result<Dialed, Status> {
    let timeout = config.base.handshake_timeout();
    let dial = handshake_io(endpoint, config, tls, executor);
    let result = tokio::time::timeout(timeout, dial).await;
    counted(
        config,
        result.unwrap_or_else(|_| {
            Err(Status::unavailable(format!(
                "connect {}: timed out after {timeout:?}",
                endpoint.describe()
            )))
        }),
    )
}

/// Count a failed attempt. An attempt that is dropped counts as neither
/// failed nor successful (A94), and a successful one once HTTP/2 is ready.
pub(super) fn counted<T>(config: &DialConfig, result: Result<T, Status>) -> Result<T, Status> {
    if let (Err(_), Some(subchannel)) = (&result, &config.subchannel) {
        subchannel.failed();
    }
    result
}

pub(super) async fn dial_tcp(
    host: &str,
    config: &DialConfig,
    tls: Option<&ClientTls>,
    executor: &crate::executor::TaskExecutor,
) -> Result<Dialed, Status> {
    let begun = tokio::time::Instant::now();
    let tcp = crate::tcp::connect(host, config.base.bound_local_address())
        .await
        .map_err(|e| Status::unavailable(format!("connect {host}: {e}")))?;
    finish_tcp(tcp, begun, config, tls, executor).await
}

pub(super) async fn handshake_io(
    endpoint: &Endpoint,
    config: &DialConfig,
    tls: Option<&ClientTls>,
    executor: &crate::executor::TaskExecutor,
) -> Result<Dialed, Status> {
    match endpoint {
        Endpoint::Tcp(host) => dial_tcp(host, config, tls, executor).await,
        Endpoint::Resolved {
            display, current, ..
        } => {
            let snapshot = current.borrow().clone();
            let addr = snapshot.addresses().first().cloned().ok_or_else(|| {
                Status::unavailable(format!(
                    "resolve {display}: no addresses in current snapshot"
                ))
            })?;
            dial_resolved_with_executor(display, addr, config, tls, executor).await
        }
        #[cfg(unix)]
        Endpoint::Unix(path) => {
            if tls.is_some() {
                return Err(Status::invalid_argument(
                    "TLS over a Unix socket is not supported",
                ));
            }
            let io = UnixStream::connect(path).await.map_err(|e| {
                Status::unavailable(format!("connect {}: {e}", endpoint.describe()))
            })?;
            finish_h2_with_executor(config, io, executor).await
        }
        Endpoint::Custom { connect, .. } => connect(config.clone(), executor.clone()).await,
        Endpoint::Once => Err(Status::unavailable("channel has no address to redial")),
        Endpoint::Balanced(_) => Err(Status::unavailable(
            "balanced endpoints require an endpoint identity to dial",
        )),
        #[cfg(feature = "xds")]
        Endpoint::Xds(_) => Err(Status::unavailable("the request has no xDS route")),
    }
}

/// Tune a connected TCP stream, then run TLS (when configured) and the
/// HTTP/2 handshake. Shared by plain and resolver-managed dials. `begun` is
/// when the dial started.
async fn finish_tcp(
    tcp: tokio::net::TcpStream,
    begun: tokio::time::Instant,
    config: &DialConfig,
    tls: Option<&ClientTls>,
    executor: &crate::executor::TaskExecutor,
) -> Result<Dialed, Status> {
    crate::tcp::tune_client(&tcp, config.base).map_err(|e| Status::unavailable(e.to_string()))?;
    // Captured before the stream moves into the handshake: channelz
    // socket addresses.
    let local_addr = tcp
        .local_addr()
        .ok()
        .map(crate::channelz::EndpointAddr::Tcp);
    let peer_addr = tcp.peer_addr().ok();
    let mut dialed = match tls {
        None => {
            let io = crate::bulk_read::BulkTcp::new(tcp, config.base.steady_receive_window());
            finish_h2_with_executor(config, io, executor).await?
        }
        Some(tls) => {
            let limit = config.base.handshake_timeout();
            let tls_stream = tls.connect_reported(tcp, begun, limit).await?;
            let io = TlsTcp::client(tls_stream, config.base.steady_receive_window());
            finish_h2_with_executor(config, io, executor)
                .await
                .map_err(|e| {
                    if e.to_string().contains("connection closed") {
                        Status::unauthenticated("tls: peer closed after handshake")
                    } else {
                        e
                    }
                })?
        }
    };
    dialed.local_addr = local_addr;
    if let Some(peer) = peer_addr {
        dialed.send.set_tcp_peer(peer);
    }
    dialed.peer_addr = peer_addr.map(crate::channelz::EndpointAddr::Tcp);
    Ok(dialed)
}

/// Dial one resolver-chosen address. Unix paths reject TLS, matching
/// the plain Unix dial; abstract names dial on Linux only.
async fn dial_resolved(
    display: &str,
    addr: ResolvedAddress,
    config: &DialConfig,
    tls: Option<&ClientTls>,
) -> Result<Dialed, Status> {
    dial_resolved_with_executor(
        display,
        addr,
        config,
        tls,
        &crate::executor::TaskExecutor::default(),
    )
    .await
}

async fn dial_resolved_with_executor(
    display: &str,
    addr: ResolvedAddress,
    config: &DialConfig,
    tls: Option<&ClientTls>,
    executor: &crate::executor::TaskExecutor,
) -> Result<Dialed, Status> {
    match addr {
        ResolvedAddress::Tcp(sock) => {
            let begun = tokio::time::Instant::now();
            let tcp = crate::tcp::connect_addr(sock, config.base.bound_local_address())
                .await
                .map_err(|e| Status::unavailable(format!("connect {display} [{sock}]: {e}")))?;
            finish_tcp(tcp, begun, config, tls, executor).await
        }
        ResolvedAddress::Unix(path) => {
            #[cfg(unix)]
            {
                if tls.is_some() {
                    return Err(Status::invalid_argument(
                        "TLS over a Unix socket is not supported",
                    ));
                }
                let io = UnixStream::connect(path)
                    .await
                    .map_err(|e| Status::unavailable(format!("connect {display}: {e}")))?;
                finish_h2_with_executor(config, io, executor).await
            }
            #[cfg(not(unix))]
            {
                let _ = (path, tls);
                Err(Status::unavailable(format!(
                    "connect {display}: unix: is not supported on this platform"
                )))
            }
        }
        ResolvedAddress::UnixAbstract(name) => {
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::ffi::OsStrExt as _;

                if tls.is_some() {
                    return Err(Status::invalid_argument(
                        "TLS over a Unix socket is not supported",
                    ));
                }
                // tokio has no abstract-namespace constructor; socket2
                // builds one from a leading-NUL path instead.
                let mut raw = Vec::with_capacity(name.len() + 1);
                raw.push(0u8);
                raw.extend_from_slice(&name);
                let addr = socket2::SockAddr::unix(std::path::Path::new(
                    std::ffi::OsStr::from_bytes(&raw),
                ))
                .map_err(|e| Status::unavailable(format!("connect {display}: {e}")))?;
                let socket =
                    socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)
                        .map_err(|e| Status::unavailable(format!("connect {display}: {e}")))?;
                socket
                    .set_nonblocking(true)
                    .map_err(|e| Status::unavailable(format!("connect {display}: {e}")))?;
                // EINPROGRESS means "wait for writable"; anything else
                // fails fast. (`ErrorKind::InProgress` is still
                // unstable, so match the errno: 36 on every Linux arch.)
                const EINPROGRESS: i32 = 36;
                match socket.connect(&addr) {
                    Ok(()) => {}
                    Err(e) if e.raw_os_error() == Some(EINPROGRESS) => {}
                    Err(e) => {
                        return Err(Status::unavailable(format!("connect {display}: {e}")));
                    }
                }
                let std_stream: std::os::unix::net::UnixStream = socket.into();
                let io = UnixStream::from_std(std_stream)
                    .map_err(|e| Status::unavailable(format!("connect {display}: {e}")))?;
                io.ready(tokio::io::Interest::WRITABLE)
                    .await
                    .map_err(|e| Status::unavailable(format!("connect {display}: {e}")))?;
                // A failed nonblocking connect surfaces here, not above.
                io.peer_addr()
                    .map_err(|e| Status::unavailable(format!("connect {display}: {e}")))?;
                finish_h2_with_executor(config, io, executor).await
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (name, tls);
                Err(Status::unavailable(format!(
                    "connect {display}: unix-abstract: is Linux-only"
                )))
            }
        }
    }
}

/// Race full dials over the policy's ordered plan (A61). Attempts start
/// staggered by [`ChannelConfig::happy_eyeballs_delay`]. Failure of the latest
/// attempt starts the next address immediately. The first fully READY dial wins
/// (TCP, TLS, and HTTP/2 all complete). Losers are aborted and any
/// already-completed loser connection is shut down, so no duplicate
/// established connection leaks. Each attempt is bounded by the
/// handshake timeout, matching the direct dial path. All-failed
/// returns the last error.
pub(super) async fn dial_racing(
    display: &str,
    plan: Vec<ResolvedAddress>,
    config: &DialConfig,
    tls: Option<&ClientTls>,
) -> Result<(ResolvedAddress, Dialed), Status> {
    let mut rest = plan.into_iter();
    let Some(first) = rest.next() else {
        return Err(Status::unavailable(format!(
            "resolve {display}: no ready address"
        )));
    };
    let timeout = config.base.handshake_timeout();
    let mut pending: JoinSet<Result<(ResolvedAddress, Dialed), Status>> = JoinSet::new();
    let delay = config.base.connection_attempt_delay();
    let mut latest = spawn_dial_attempt(&mut pending, display, first, config, tls, timeout);
    let mut stagger = Box::pin(tokio::time::sleep(delay));
    let mut last_error: Option<Status> = None;
    loop {
        tokio::select! {
            () = &mut stagger, if rest.len() > 0 => {}
            Some(result) = pending.join_next_with_id() => {
                let (failed, status) = match result {
                    Ok((_, Ok(won))) => {
                        pending.abort_all();
                        while let Some(done) = pending.join_next().await {
                            if let Ok(Ok((_, dialed))) = done {
                                dialed.stop.send(true).ok();
                            }
                        }
                        return Ok(won);
                    }
                    Ok((id, Err(status))) => (id, status),
                    Err(error) => (error.id(), last_error.take().unwrap_or_else(|| {
                        Status::unavailable(format!("connect {display}: dial task ended"))
                    })),
                };
                if pending.is_empty() && rest.len() == 0 {
                    return Err(status);
                }
                last_error = Some(status);
                // Only the attempt that started the current timer can advance it.
                if failed != latest {
                    continue;
                }
            }
        }
        if let Some(next) = rest.next() {
            latest = spawn_dial_attempt(&mut pending, display, next, config, tls, timeout);
            stagger.as_mut().reset(tokio::time::Instant::now() + delay);
        }
    }
}

/// Spawn one bounded dial attempt onto the race set.
fn spawn_dial_attempt(
    pending: &mut JoinSet<Result<(ResolvedAddress, Dialed), Status>>,
    display: &str,
    addr: ResolvedAddress,
    config: &DialConfig,
    tls: Option<&ClientTls>,
    timeout: Duration,
) -> tokio::task::Id {
    let display = display.to_owned();
    let mut config = config.clone();
    if let Some(subchannel) = &mut config.subchannel {
        subchannel.at(&addr);
    }
    let owned_tls = tls.cloned();
    pending
        .spawn(async move {
            let dial = dial_resolved(&display, addr.clone(), &config, owned_tls.as_ref());
            let result = tokio::time::timeout(timeout, dial).await;
            if !matches!(result, Ok(Ok(_))) {
                if let Some(subchannel) = &config.subchannel {
                    subchannel.failed();
                }
            }
            match result {
                Ok(Ok(dialed)) => Ok((addr, dialed)),
                Ok(Err(status)) => Err(status),
                Err(_) => Err(Status::unavailable(format!(
                    "connect {display} [{addr:?}]: timed out after {timeout:?}"
                ))),
            }
        })
        .id()
}

pub(crate) async fn finish_h2_with_executor<IO>(
    dial: &DialConfig,
    io: IO,
    executor: &crate::executor::TaskExecutor,
) -> Result<Dialed, Status>
where
    IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    // Both the adaptive window driver and the standalone ticker must see
    // the interval used by this particular transport.
    let mut config = dial.base;
    if let Some(interval) = &dial.interval {
        config = config.keep_alive_interval(interval.current());
    }
    let (send, mut conn) = config
        .h2_builder()
        .handshake(io)
        .await
        .map_err(|e| Status::unavailable(e.to_string()))?;
    let (interval, timeout) = config.keepalive();
    if let (Some(shared), Some(used)) = (&dial.interval, interval) {
        conn.observe_keepalive(shared.clone(), used);
    }
    let active_keepalive = interval.is_some() && !config.keep_alive_while_idle_enabled();
    let busy = (config.connection_idle().is_some()
        || config.connection_age().is_some()
        || config.connections_per_subchannel() > 1
        || active_keepalive)
        .then(|| {
            if active_keepalive && config.adaptive_window_enabled() {
                crate::keepalive::Busy::new_for_adaptive_keepalive()
            } else {
                crate::keepalive::Busy::new()
            }
        });
    let activity = if active_keepalive { busy.clone() } else { None };
    conn.set_keepalive_activity(activity.clone());
    let dead = crate::keepalive::spawn_if(|| conn.ping_pong(), interval, timeout, activity);
    // `SendRequest::ready` does not wait for SETTINGS. Drive the connection
    // until send capacity leaves 0, which is when the peer's preface has
    // been applied. Dropping this future on connect_timeout drops `conn`.
    std::future::poll_fn(|cx| {
        if send.current_max_send_streams() > 0 {
            return Poll::Ready(Ok(()));
        }
        match Pin::new(&mut conn).poll(cx) {
            Poll::Ready(result) => {
                drop(result);
                Poll::Ready(Err(Status::unavailable(
                    "http/2 preface: connection closed",
                )))
            }
            Poll::Pending => {
                if send.current_max_send_streams() > 0 {
                    Poll::Ready(Ok(()))
                } else {
                    Poll::Pending
                }
            }
        }
    })
    .await?;
    let (stop_tx, mut stop_rx) = watch::channel(false);
    // A custom executor runs only the connection. Uploads stay on Tokio.
    let mut conn = crate::coalesced::Coalesced::new(Host::new(conn, !executor.is_custom()));
    #[cfg(feature = "copy-counts")]
    crate::copy_counts::note_spawn(crate::copy_counts::SpawnSite::ClientConnectionDriver);
    let ended = busy.clone();
    let mut open = dial.subchannel.as_ref().and_then(|s| s.connected());
    executor.spawn(async move {
        let keepalive = dead.is_some();
        tokio::select! {
            r = &mut conn => {
                if let Some(open) = &mut open {
                    open.because(conn.get_ref().connection().end_reason(r.err()));
                }
            }
            // Disabled keepalive is `pending()`. Leave it out of the poll
            // set so a connection wake does not touch it.
            _ = crate::keepalive::wait_opt(dead), if keepalive => {
                if let Some(open) = &mut open {
                    let error = conn.get_ref().connection().end_reason(None);
                    // An idle GOAWAY can come before the silence.
                    open.because(if error == "unknown" {
                        "connection timed out".into()
                    } else {
                        error
                    });
                }
            }
            // `wait_for` locked the value and caught a panic on every poll
            // to read a bool that stays false. A version change is the stop.
            _ = stop_rx.changed() => {}
        }
        if let Some(busy) = ended {
            busy.nudge();
        }
    });
    Ok(Dialed {
        send,
        stop: stop_tx,
        busy,
        local_addr: None,
        peer_addr: None,
    })
}
