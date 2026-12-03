//! Native socket policy works for plaintext TCP and TLS.
#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    unreachable_pub,
    missing_docs,
    reason = "loopback transport assertions"
)]
mod common;

use common::{Echo, ServerGuard, name_of, req};
use pbrs_grpc::{
    Channel, ChannelConfig, ClientTls, Endpoint, GreeterClient, GreeterServer, Identity, Request,
    ServerTls,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

const CA: &str = include_str!("tls_data/ca.crt");
const CERT: &str = include_str!("tls_data/server.crt");
const KEY: &str = include_str!("tls_data/server.key");

#[tokio::test]
async fn configurable_nodelay_serves_plaintext_and_tls_with_either_setting() {
    for tls in [false, true] {
        for enabled in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("address");
            let server = GreeterServer::new(Echo).tcp_nodelay(enabled);
            let task = tokio::spawn(async move {
                if tls {
                    server
                        .serve_tls_with_shutdown(
                            listener,
                            std::future::pending(),
                            ServerTls::new(Identity::from_pem(CERT, KEY).expect("identity"))
                                .expect("TLS"),
                        )
                        .await
                        .expect("serve TLS");
                } else {
                    server.serve_listener(listener).await.expect("serve TCP");
                }
            });
            let config = ChannelConfig::new().tcp_nodelay(enabled);
            let channel = if tls {
                Channel::connect_tls_with(
                    addr,
                    config,
                    ClientTls::ca("localhost", CA).expect("client TLS"),
                )
                .await
            } else {
                Channel::connect_with(addr, config).await
            }
            .expect("connect");
            let client = GreeterClient::new(channel);
            let reply = client
                .say_hello(Request::new(req("socket policy")))
                .await
                .expect("unary reply");
            assert_eq!(name_of(reply.get_ref()), "socket policy");
            task.abort();
            let _ = task.await;
        }
    }
}

async fn observing_server(
    bind_ip: IpAddr,
) -> (SocketAddr, oneshot::Receiver<SocketAddr>, ServerGuard) {
    let listener = TcpListener::bind((bind_ip, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (send, observed) = oneshot::channel();
    let guard = ServerGuard(tokio::spawn(async move {
        let (tcp, peer) = listener.accept().await.unwrap();
        send.send(peer).unwrap();
        GreeterServer::new(Echo)
            .serve_connection(tcp)
            .await
            .unwrap();
    }));
    (addr, observed, guard)
}

fn source_ip_cases() -> [(IpAddr, Option<IpAddr>); 4] {
    let v4 = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let v6 = IpAddr::V6(Ipv6Addr::LOCALHOST);
    let source_v4 = if cfg!(target_os = "linux") {
        IpAddr::from([127, 0, 0, 2])
    } else {
        v4
    };

    [
        (v4, Some(source_v4)),
        (v4, None),
        (v6, Some(v6)),
        (v6, None),
    ]
}

#[tokio::test]
async fn source_ip_replaces_fixed_port_and_none_restores_os_selection() {
    enum Dial {
        Eager,
        Lazy,
        Balanced,
    }

    for (destination, source) in source_ip_cases() {
        for dial in [Dial::Eager, Dial::Lazy, Dial::Balanced] {
            let (addr, observed, _server) = observing_server(destination).await;
            // Retaining this port would conflict with the listener.
            let config = ChannelConfig::new().local_address(addr);
            let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
            let channel = match dial {
                Dial::Eager => {
                    endpoint
                        .with_config(config)
                        .local_address(source)
                        .connect()
                        .await
                }
                Dial::Lazy => endpoint
                    .with_config(config)
                    .local_address(source)
                    .connect_lazy(),
                Dial::Balanced => {
                    let shared = config.local_ip_address(source);
                    assert_eq!(
                        shared.bound_local_address(),
                        source.map(|ip| SocketAddr::new(ip, 0))
                    );
                    Endpoint::balance_list([endpoint], shared).await
                }
            }
            .expect("native endpoint dial");

            let reply = GreeterClient::new(channel)
                .say_hello(Request::new(req("source IP")))
                .await
                .expect("native unary call");
            assert_eq!(name_of(reply.get_ref()), "source IP");
            let peer = tokio::time::timeout(Duration::from_secs(5), observed)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(peer.ip(), source.unwrap_or(destination));
            assert_ne!(peer.port(), 0);
        }
    }
}

#[cfg(feature = "tonic")]
#[tokio::test]
async fn tonic_uses_the_same_source_ip_for_loopback_dials() {
    for (destination, configured) in source_ip_cases() {
        let (addr, observed, _server) = observing_server(destination).await;
        let endpoint = tonic::transport::Endpoint::from_shared(format!("http://{addr}"))
            .unwrap()
            .local_address(Some(destination))
            .local_address(configured);
        let _channel = endpoint.connect().await.expect("Tonic endpoint dial");
        let peer = tokio::time::timeout(Duration::from_secs(5), observed)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(peer.ip(), configured.unwrap_or(destination));
        assert_ne!(peer.port(), 0);
    }
}
