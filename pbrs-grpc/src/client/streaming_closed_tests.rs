//! Unit coverage for closed producer transport failures and budget ownership.

use super::{
    CallSignals, ClosedUpload, closed_upload_transport_failure, prefer_closed_deadline,
    write_closed_upload,
};
use crate::config::Wire;
use crate::hello::HelloRequest;
use crate::limits::ByteBudgetTracker;
use crate::rpc_cancel::RpcCancel;
use crate::status::{Code, Status};
use crate::stream::Framed;
use crate::transport::{SendRequest, SendStream, h2 as backend};
use std::time::Duration;

fn upload_wire(limit: usize) -> Wire {
    crate::ChannelConfig::new()
        .max_send_buffer_size(limit)
        .wire()
}

fn open_upload(
    sender: &mut backend::SendRequest,
) -> (backend::ResponseFuture, backend::SendStream) {
    let request = http::Request::builder()
        .uri("http://localhost/closed-empty")
        .body(())
        .expect("request");
    sender.send_request(request, false).expect("open stream")
}

#[tokio::test]
async fn closed_upload_checks_the_call_limit_after_validation() {
    let message = || Ok(Framed::new(HelloRequest::new()));
    let failure = Err(Box::new(crate::stream::ItemError::SenderFailure(
        Status::unavailable("producer failed"),
    )));
    for (limit, items, expected) in [
        (0, vec![], None),
        (5, vec![message()], None),
        (0, vec![message()], Some(Code::InvalidArgument)),
        (0, vec![message(), failure], Some(Code::Unavailable)),
        (0, vec![message(), message()], Some(Code::ResourceExhausted)),
    ] {
        let (client, _peer) = tokio::io::duplex(1024);
        let (mut sender, _driver) = backend::ClientBuilder::new()
            .handshake(client)
            .await
            .expect("client handshake");
        let (_response, mut send) = open_upload(&mut sender);
        let budget = ByteBudgetTracker::with_limit(5);
        let result = write_closed_upload(
            &mut send,
            items,
            upload_wire(limit),
            &budget,
            &None,
            None,
            CallSignals {
                cancel: &RpcCancel::new(),
                deadline: None,
            },
        );
        match expected {
            Some(code) => assert!(matches!(result, Err(status) if status.code() == code)),
            None => assert!(matches!(result, Ok(ClosedUpload::Sent))),
        }
        assert_eq!(budget.allocated(), 0);
        assert!(send.send_data(bytes::Bytes::new(), false).is_err());
    }
}

#[tokio::test]
async fn closed_upload_keeps_the_oversized_segment_and_suffix_until_half_close() {
    use crate::testing::Payload;

    tokio::time::timeout(Duration::from_secs(3), async {
        let (client, peer) = tokio::io::duplex(64 * 1024);
        let (mut sender, connection) = backend::ClientBuilder::new()
            .handshake(client)
            .await
            .expect("client handshake");
        let driver = tokio::spawn(connection);
        let mut server = h2::server::handshake(peer).await.expect("server handshake");
        let (_response, mut send) = open_upload(&mut sender);
        let (request, _reply) = server.accept().await.expect("request").expect("headers");
        let peer = tokio::spawn(async move { while let Some(Ok(_)) = server.accept().await {} });

        let wire = upload_wire(1024);
        let mut first = Payload::new();
        first.set_body(vec![42; pbrs::rt::SHARED_SEND_THRESHOLD]);
        let original = first.body().as_ptr();
        let mut expected = crate::wire::encode_msg(&first, None, wire.limits, 1)
            .expect("reference frame")
            .concat();
        expected.extend_from_slice(&[0; 5]);
        let items = vec![Ok(Framed::new(first)), Ok(Framed::new(Payload::new()))];
        let budget = ByteBudgetTracker::with_limit(expected.len());
        let Ok(ClosedUpload::Rest(rest)) = write_closed_upload(
            &mut send,
            items,
            wire,
            &budget,
            &None,
            None,
            CallSignals {
                cancel: &RpcCancel::new(),
                deadline: None,
            },
        ) else {
            panic!("the first message exceeds the call limit");
        };
        let [_prefix, payload, last] = rest.segments.as_slice() else {
            panic!("expected both parts of the first message and the last one");
        };
        assert_eq!(payload.as_ptr(), original);
        assert_eq!(last.as_ref(), &[0; 5]);
        assert_eq!(budget.allocated(), expected.len());
        assert!(matches!(
            super::pump_encoded_rest(&mut send, rest, wire, None).await,
            super::PumpEnd::HalfClosed
        ));
        assert_eq!(budget.allocated(), 0);
        let mut body = request.into_body();
        let mut received = Vec::new();
        while let Some(bytes) = body.data().await {
            received.extend_from_slice(&bytes.expect("DATA"));
        }
        assert_eq!(received, expected);
        driver.abort();
        peer.abort();
    })
    .await
    .expect("closed upload stalled");
}

#[tokio::test]
async fn closed_upload_preserves_reset_reason_and_budget() {
    tokio::time::timeout(Duration::from_secs(30), async {
        for nonempty in [false, true] {
            for (reason, expected_reason) in [
                (h2::Reason::CANCEL, crate::transport::Reason::CANCEL),
                (
                    h2::Reason::REFUSED_STREAM,
                    crate::transport::Reason::REFUSED_STREAM,
                ),
                (h2::Reason::NO_ERROR, crate::transport::Reason::NO_ERROR),
            ] {
                let (client_io, peer_io) = tokio::io::duplex(64 * 1024);
                let peer = tokio::spawn(async move {
                    let mut connection = h2::server::handshake(peer_io)
                        .await
                        .expect("server handshake");
                    let (_request, mut respond) = connection
                        .accept()
                        .await
                        .expect("request")
                        .expect("request headers");
                    respond.send_reset(reason);
                    while let Some(Ok(_)) = connection.accept().await {}
                });
                let (sender, connection) = backend::ClientBuilder::new()
                    .handshake(client_io)
                    .await
                    .expect("client handshake");
                let driver = tokio::spawn(async move { drop(connection.await) });
                let mut sender = sender.ready().await.expect("sender ready");
                let (response, mut send) = open_upload(&mut sender);
                let observed = std::future::poll_fn(|cx| send.poll_reset(cx))
                    .await
                    .expect("peer reset");
                assert_eq!(observed, expected_reason);

                let wire = upload_wire(1024);
                let budget = ByteBudgetTracker::unlimited();
                let items = if nonempty {
                    vec![Ok(Framed::new(HelloRequest::new()))]
                } else {
                    Vec::new()
                };
                let outcome = write_closed_upload::<HelloRequest>(
                    &mut send,
                    items,
                    wire,
                    &budget,
                    &None,
                    None,
                    CallSignals {
                        cancel: &RpcCancel::new(),
                        deadline: None,
                    },
                );
                if reason == h2::Reason::NO_ERROR {
                    assert!(matches!(outcome, Ok(ClosedUpload::PeerFinished)));
                    assert_eq!(budget.allocated(), 0);
                } else {
                    let (status, permit) = match outcome {
                        Ok(ClosedUpload::TransportFailed { status, permit }) => (status, permit),
                        _ => panic!("expected a transport failure from END_STREAM"),
                    };
                    assert_eq!(budget.allocated(), if nonempty { 5 } else { 0 });
                    let status = closed_upload_transport_failure(
                        response,
                        &mut send,
                        &RpcCancel::new(),
                        None,
                        status,
                        permit,
                        None,
                    );
                    assert_eq!(
                        status.code(),
                        if reason == h2::Reason::CANCEL {
                            Code::Cancelled
                        } else {
                            Code::Unavailable
                        }
                    );
                    assert_eq!(
                        status.is_transparent_retryable(),
                        reason == h2::Reason::REFUSED_STREAM
                    );
                    assert_eq!(budget.allocated(), 0);
                }
                driver.abort();
                peer.abort();
            }
        }
    })
    .await
    .expect("closed upload reset test timed out");
}

// This isolates the final preference rule; the integration test covers
// signals already ready at the response-probe boundary.
#[tokio::test(start_paused = true)]
async fn selected_application_error_survives_late_deadline() {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    tokio::time::advance(Duration::from_secs(2)).await;
    let status = prefer_closed_deadline(Status::resource_exhausted("peer"), Some(deadline));
    assert_eq!(status.code(), Code::ResourceExhausted);
    let status = prefer_closed_deadline(Status::unavailable("transport"), Some(deadline));
    assert_eq!(status.code(), Code::DeadlineExceeded);
    let status = prefer_closed_deadline(Status::cancelled(), Some(deadline));
    assert_eq!(status.code(), Code::DeadlineExceeded);
}
