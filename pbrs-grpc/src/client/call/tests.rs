use super::{first_of_in, prefer_deadline_in, prefer_peer_rejection_after_send};
use crate::rt::manual::{ManualGuard, ManualRuntime};
use crate::rt::{Runtime, TokioRuntime};
use crate::status::{Code, Status, TransportEvidence};
use crate::transport::h2 as backend;
use crate::transport::{
    Reason, RecvStream, SendRequest, SendResponse, SendStream, ServerConnection,
};
use std::time::Duration;

#[tokio::test]
async fn refused_response_overrides_ambiguous_request_send_error() {
    let status = tokio::time::timeout(Duration::from_secs(3), async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let peer = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            let mut connection = backend::ServerBuilder::new()
                .handshake(socket)
                .await
                .expect("handshake");
            let (_, mut respond) = connection
                .accept()
                .await
                .expect("request")
                .expect("headers");
            respond.send_reset(Reason::REFUSED_STREAM);
            while let Some(result) = connection.accept().await {
                result.expect("drive reset");
            }
        });

        let socket = tokio::net::TcpStream::connect(addr).await.expect("connect");
        let (sender, connection) = backend::ClientBuilder::new()
            .handshake(socket)
            .await
            .expect("handshake");
        let driver = tokio::spawn(async move { drop(connection.await) });
        let mut sender = sender.ready().await.expect("ready");
        let (response, _send) = sender
            .send_request(
                http::Request::builder()
                    .uri("http://localhost/first")
                    .body(())
                    .expect("request"),
                false,
            )
            .expect("send headers");
        let result =
            prefer_peer_rejection_after_send::<()>(response, Status::stream_closed()).await;
        driver.abort();
        peer.abort();
        result.expect_err("REFUSED_STREAM must not be reported as an ambiguous send loss")
    })
    .await
    .expect("HTTP/2 refusal stalled");
    assert_eq!(
        status.transport_evidence(),
        Some(TransportEvidence::RefusedStream)
    );
}

#[tokio::test(flavor = "current_thread")]
async fn manual_runtime_drives_deadlines_without_wall_waits() {
    let now = TokioRuntime::now();
    let _guard = ManualGuard::install(now);
    // An already-expired deadline resolves on first poll, off the manual
    // clock rather than a wall wait.
    let cancel_rx = crate::rpc_cancel::RpcCancel::new();
    let expired =
        first_of_in::<ManualRuntime, ()>(std::future::pending(), &cancel_rx, Some(now)).await;
    assert_eq!(expired.unwrap_err().code(), Code::DeadlineExceeded);
    // The deadline still wins over local cancellation or a transport loss.
    for status in [
        Status::cancelled(),
        Status::unavailable("raced"),
        Status::stream_closed(),
    ] {
        let result = prefer_deadline_in::<ManualRuntime, ()>(Err(status), Some(now));
        assert_eq!(result.unwrap_err().code(), Code::DeadlineExceeded);
    }
    // A future deadline parks until the manual clock advances.
    let cancel_rx = crate::rpc_cancel::RpcCancel::new();
    let (done_tx, mut done_rx) = tokio::sync::oneshot::channel();
    ManualRuntime::spawn(async move {
        let outcome = first_of_in::<ManualRuntime, ()>(
            std::future::pending(),
            &cancel_rx,
            Some(now + Duration::from_secs(10)),
        )
        .await;
        done_tx.send(outcome).ok();
    });
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;
    done_rx
        .try_recv()
        .expect_err("deadline race must not finish before the clock moves");
    ManualRuntime::advance(Duration::from_secs(10));
    let outcome = done_rx.await.expect("deadline race must finish");
    assert_eq!(outcome.unwrap_err().code(), Code::DeadlineExceeded);
}

async fn response_after_closed_upload(
    http_status: http::StatusCode,
    grpc_status: Option<&str>,
) -> (http::Response<backend::RecvStream>, Status) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (headers_tx, headers_rx) = tokio::sync::oneshot::channel();
    let grpc_status = grpc_status.map(str::to_owned);
    let peer = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let mut connection = backend::ServerBuilder::new()
            .handshake(socket)
            .await
            .expect("handshake");
        let (request, mut respond) = connection
            .accept()
            .await
            .expect("request")
            .expect("headers");
        let mut response = http::Response::builder()
            .status(http_status)
            .header("x-terminal", "kept")
            .header("x-trace-bin", "AAH/");
        if let Some(code) = grpc_status {
            response = response
                .header("grpc-status", code)
                .header("grpc-message", "busy");
        }
        let send = respond
            .send_response(response.body(()).expect("response"), true)
            .expect("send headers");
        tokio::select! {
            result = headers_rx => result.expect("client received headers"),
            request = connection.accept() => panic!("unexpected request while flushing response: {request:?}"),
        }
        respond.send_reset(Reason::NO_ERROR);
        drop(send);
        drop(request);
        drop(respond);
        while let Some(result) = connection.accept().await {
            result.expect("drive reset");
        }
    });
    let socket = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let (sender, connection) = backend::ClientBuilder::new()
        .handshake(socket)
        .await
        .expect("handshake");
    let driver = tokio::spawn(async move { drop(connection.await) });
    let mut sender = sender.ready().await.expect("ready");
    let (response, mut send) = sender
        .send_request(
            http::Request::builder()
                .uri("http://localhost/rejected")
                .body(())
                .expect("request"),
            false,
        )
        .expect("request headers");
    let response = response.await.expect("response headers");
    headers_tx.send(()).expect("release peer");
    std::future::poll_fn(|cx| send.poll_reset(cx))
        .await
        .expect("reset");
    let error = send
        .send_data(bytes::Bytes::from_static(b"unfinished"), true)
        .expect_err("closed send half");
    let status = Status::from_h2_send(error);
    assert_eq!(status.code(), Code::Internal);
    assert!(!status.is_transport());
    driver.abort();
    peer.abort();
    (response, status)
}

#[tokio::test]
async fn cached_trailers_only_classification_survives_local_reset() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let peer = tokio::spawn(async move {
            let mut connection = backend::ServerBuilder::new()
                .handshake(server)
                .await
                .expect("server handshake");
            let (request, mut respond) = connection
                .accept()
                .await
                .expect("request")
                .expect("headers");
            let send = respond
                .send_response(
                    http::Response::builder()
                        .header("grpc-status", "1")
                        .header("grpc-message", "peer%20cancelled")
                        .header("x-terminal", "kept")
                        .body(())
                        .expect("response"),
                    true,
                )
                .expect("response headers");
            let held = (request, respond, send);
            while let Some(result) = connection.accept().await {
                result.expect("drive peer connection");
            }
            drop(held);
        });
        let (sender, connection) = backend::ClientBuilder::new()
            .handshake(client)
            .await
            .expect("client handshake");
        let driver = tokio::spawn(async move { drop(connection.await) });
        let mut sender = sender.ready().await.expect("ready");
        let (mut response, mut send) = sender
            .send_request(
                http::Request::builder()
                    .uri("http://localhost/rejected")
                    .body(())
                    .expect("request"),
                false,
            )
            .expect("request headers");
        let head = (&mut response).await.expect("response headers");
        let mut saved = super::UploadHead::default();
        saved.capture(Ok(head));
        assert_eq!(saved.committed, Some(false));

        send.send_reset(Reason::CANCEL);
        saved.reset = true;
        assert!(
            !saved
                .head
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .body()
                .is_end_stream(),
            "local reset must erase the live EOS state for this regression"
        );
        // The response future has already returned Ready. These probes
        // must not poll it again, including after a reset.
        super::capture_ready_response(&mut response, &mut saved);
        super::capture_ready_response(&mut response, &mut saved);

        let cached = saved.committed;
        let mut post_reset = super::UploadHead {
            reset: true,
            ..Default::default()
        };
        post_reset.capture(saved.head.take().expect("saved response"));
        assert_eq!(post_reset.committed, Some(true));
        let mut committed = true;
        let status = super::prefer_peer_rejection_with_commitment::<()>(
            std::future::ready(post_reset.head.take().expect("response")),
            Status::stream_closed(),
            &mut committed,
            cached,
        )
        .await
        .expect_err("peer rejection");
        assert_eq!(status.code(), Code::Cancelled);
        assert_eq!(status.message(), "peer cancelled");
        assert_eq!(status.metadata().get("x-terminal"), Some("kept"));
        assert!(!committed, "pre-reset trailers-only decision must survive");

        // A completed error is also a consumed response future.
        let mut sender = sender.ready().await.expect("ready for another stream");
        let (mut response, mut send) = sender
            .send_request(
                http::Request::builder()
                    .uri("http://localhost/cancelled")
                    .body(())
                    .expect("request"),
                false,
            )
            .expect("request headers");
        send.send_reset(Reason::CANCEL);
        let error = (&mut response).await.expect_err("local reset");
        let mut terminal = super::UploadHead::default();
        terminal.capture(Err(error));
        assert_eq!(terminal.committed, None);
        super::capture_ready_response(&mut response, &mut terminal);
        super::capture_ready_response(&mut response, &mut terminal);
        assert!(matches!(terminal.head, Some(Err(_))));

        driver.abort();
        peer.abort();
    })
    .await
    .expect("trailers-only reset test stalled");
}

#[tokio::test]
async fn only_known_non_ok_trailers_only_codes_keep_a_retry_open() {
    let (mut response, _) = tokio::time::timeout(
        Duration::from_secs(3),
        response_after_closed_upload(http::StatusCode::OK, None),
    )
    .await
    .expect("trailers-only response");
    assert!(response.body().is_end_stream());
    assert!(super::response_commits(&response));
    for (value, committed) in [
        ("0", true),
        ("1", false),
        ("16", false),
        ("17", true),
        ("-1", true),
        ("bad", true),
    ] {
        response
            .headers_mut()
            .insert("grpc-status", http::HeaderValue::from_static(value));
        assert_eq!(super::response_commits(&response), committed, "{value}");
    }
}

#[tokio::test]
async fn queued_peer_rejection_overrides_inactive_upload_error() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let (response, send_error) =
            response_after_closed_upload(http::StatusCode::OK, Some("8")).await;
        let mut committed = false;
        let status = super::prefer_peer_rejection_with_commitment::<()>(
            std::future::ready(Ok(response)),
            send_error,
            &mut committed,
            None,
        )
        .await
        .expect_err("peer rejection");
        assert_eq!(status.code(), Code::ResourceExhausted);
        assert_eq!(status.message(), "busy");
        assert!(
            !committed,
            "trailers-only rejection remains policy retry eligible"
        );
        assert!(!status.is_transport());
    })
    .await
    .expect("closed upload stalled");
}

#[tokio::test]
async fn queued_http_rejection_overrides_transport_sourced_upload_error() {
    tokio::time::timeout(Duration::from_secs(3), async {
        for (grpc_status, expected) in [
            (None, Code::Unavailable),
            (Some("8"), Code::ResourceExhausted),
            (Some("bad"), Code::Unknown),
            (Some("17"), Code::Unknown),
        ] {
            let (response, send_error) =
                response_after_closed_upload(http::StatusCode::SERVICE_UNAVAILABLE, grpc_status)
                    .await;
            let mut committed = false;
            let status = super::prefer_peer_rejection_with_commitment::<()>(
                std::future::ready(Ok(response)),
                send_error,
                &mut committed,
                None,
            )
            .await
            .expect_err("peer rejection");
            assert_eq!(status.code(), expected);
            assert_eq!(status.metadata().get("x-terminal"), Some("kept"));
            assert_eq!(
                status.metadata().get_bin("x-trace-bin"),
                Some(vec![0, 1, 255])
            );
            assert!(committed, "HTTP error headers must remain committed");
            assert!(!status.is_transport());
        }
    })
    .await
    .expect("closed upload stalled");
}

#[tokio::test]
async fn transport_cancel_can_yield_to_a_queued_http_rejection() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let peer = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            let mut connection = backend::ServerBuilder::new()
                .handshake(socket)
                .await
                .expect("handshake");
            let (_, mut respond) = connection
                .accept()
                .await
                .expect("request")
                .expect("headers");
            respond.send_reset(Reason::CANCEL);
            while let Some(result) = connection.accept().await {
                result.expect("drive reset");
            }
        });
        let socket = tokio::net::TcpStream::connect(addr).await.expect("connect");
        let (sender, connection) = backend::ClientBuilder::new()
            .handshake(socket)
            .await
            .expect("handshake");
        let driver = tokio::spawn(async move { drop(connection.await) });
        let mut sender = sender.ready().await.expect("ready");
        let (response, _send) = sender
            .send_request(
                http::Request::builder()
                    .uri("http://localhost/cancelled")
                    .body(())
                    .expect("request"),
                false,
            )
            .expect("request headers");
        let error = response.await.expect_err("peer reset");
        let transport_cancel = Status::from_h2_post_dispatch(error);
        assert_eq!(transport_cancel.code(), Code::Cancelled);
        assert!(!super::is_direct_cancellation(&transport_cancel));
        assert!(super::is_direct_cancellation(&Status::cancelled()));
        assert!(super::is_direct_cancellation(&Status::deadline_exceeded()));
        driver.abort();
        peer.abort();

        let (response, _) =
            response_after_closed_upload(http::StatusCode::SERVICE_UNAVAILABLE, Some("8")).await;
        let mut committed = false;
        let status = super::prefer_peer_rejection_with_commitment::<()>(
            std::future::ready(Ok(response)),
            transport_cancel,
            &mut committed,
            None,
        )
        .await
        .expect_err("peer rejection");
        assert_eq!(status.code(), Code::ResourceExhausted);
        assert_eq!(status.metadata().get("x-terminal"), Some("kept"));
        assert!(committed);
    })
    .await
    .expect("transport CANCEL test stalled");
}

#[tokio::test]
async fn closed_upload_never_becomes_success_or_waits_for_local_send_error() {
    tokio::time::timeout(Duration::from_secs(3), async {
        for (http_status, grpc_status) in [
            (http::StatusCode::OK, Some("0")),
            (http::StatusCode::OK, None),
            (http::StatusCode::OK, Some("bad")),
            (http::StatusCode::SERVICE_UNAVAILABLE, Some("0")),
        ] {
            let (response, send_error) =
                response_after_closed_upload(http_status, grpc_status).await;
            let message = send_error.message().to_owned();
            let mut committed = false;
            let status = super::prefer_peer_rejection_with_commitment::<()>(
                std::future::ready(Ok(response)),
                send_error,
                &mut committed,
                None,
            )
            .await
            .expect_err("incomplete upload must fail");
            assert_eq!(status.code(), Code::Internal);
            assert_eq!(status.message(), message);
            assert!(std::error::Error::source(&status).is_some());
            assert!(committed, "non-terminal headers commit the response");
        }
        let (_, send_error) = response_after_closed_upload(http::StatusCode::OK, Some("8")).await;
        let status = super::prefer_peer_rejection_with_commitment::<()>(
            std::future::pending(),
            send_error,
            &mut false,
            None,
        )
        .await
        .expect_err("no queued response");
        assert_eq!(status.code(), Code::Internal);
        let status = super::prefer_peer_rejection_with_commitment::<()>(
            std::future::pending(),
            Status::internal("local validation"),
            &mut false,
            None,
        )
        .await
        .expect_err("local error must not await response");
        assert_eq!(status.message(), "local validation");
    })
    .await
    .expect("local send error waited for headers");
}
