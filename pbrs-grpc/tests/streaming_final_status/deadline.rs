//! A completed response is different from a message with an unread OK trailer.
use super::*;
use pbrs_grpc::{CodecMessage, Metadata};

const TIMEOUT: Duration = Duration::from_secs(3);
const LATE: Duration = Duration::from_secs(4);

async fn open<T: CodecMessage + Send + 'static>(
    channel: &Channel,
    path: &'static str,
) -> Streaming<T> {
    let call = if path == SERVER_STREAM {
        channel.server_streaming(path, Request::new(request()))
    } else {
        let (sender, call) = channel.bidi::<HelloRequest, T>(path, Request::new(()));
        sender.close();
        call
    };
    bounded(call).await.expect("response headers").into_inner()
}

fn check_metadata(trailers: &Metadata) {
    assert_eq!(trailers.get("x-terminal"), Some("kept"));
    assert_eq!(
        trailers.get_bin("x-terminal-bin").as_deref(),
        Some([0, 1, 255].as_slice())
    );
}

async fn completed_stream(path: &'static str, drain: bool) {
    for scope in [RetryScope::All, RetryScope::ProbeOnly] {
        // At two tokens a single +1 credit leaves three. The probe's first
        // failure should stop it at two. A second credit would let it retry.
        for (at_threshold, credit, retries) in [(false, 4, true), (true, 4, true), (true, 1, false)]
        {
            let (channel, peer) =
                budget_peer_with_credit(Reply::ok(path), at_threshold, scope, credit).await;
            let channel = channel.timeout(TIMEOUT);
            let mut replies = open::<HelloReply>(&channel, path).await;
            if drain {
                check_metadata(&bounded(replies.trailers()).await.expect("drain to OK"));
            } else {
                let reply = bounded(replies.message())
                    .await
                    .expect("read")
                    .expect("reply");
                assert_reply(reply, "reply");
                assert!(
                    bounded(replies.message())
                        .await
                        .expect("clean end")
                        .is_none()
                );
            }

            tokio::time::advance(LATE).await;
            for _ in 0..2 {
                check_metadata(
                    &bounded(replies.trailers())
                        .await
                        .expect("completed trailers"),
                );
                assert!(bounded(replies.message()).await.expect("fused").is_none());
            }
            check_probe(&channel, peer, at_threshold, retries).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn after_server_streaming_eof() {
    completed_stream(SERVER_STREAM, false).await;
}

#[tokio::test(start_paused = true)]
async fn after_bidi_eof() {
    completed_stream(BIDI, false).await;
}

#[tokio::test(start_paused = true)]
async fn after_server_streaming_trailers() {
    completed_stream(SERVER_STREAM, true).await;
}

#[tokio::test(start_paused = true)]
async fn after_bidi_trailers() {
    completed_stream(BIDI, true).await;
}

async fn check_probe(channel: &Channel, peer: Peer, at_threshold: bool, retries: bool) {
    assert_upload_probe(channel, &peer, at_threshold, retries).await;
    peer.finish(2 * usize::from(at_threshold) + 2 + usize::from(retries))
        .await;
}

pub(super) fn advance_in_decoder(elapsed: Duration) {
    // The first poll advances paused time synchronously, before the codec returns.
    let mut advance = std::pin::pin!(tokio::time::advance(elapsed));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let _advanced = advance.as_mut().poll(&mut cx);
}

async fn decode(path: &'static str, channel: &Channel, read_trailers: bool) -> Result<(), Status> {
    if path == UNARY || path == CLIENT_STREAM {
        let call = if path == UNARY {
            channel.unary::<HelloRequest, CodecReply>(path, Request::new(request()))
        } else {
            let (sender, call) =
                channel.client_streaming::<HelloRequest, CodecReply>(path, Request::new(()));
            sender.close();
            call
        };
        check_metadata(call.await?.trailers());
    } else {
        let mut replies = open::<CodecReply>(channel, path).await;
        replies
            .message()
            .await
            .expect("first read")
            .expect("decoded reply");
        if read_trailers {
            check_metadata(&replies.trailers().await?);
        } else {
            assert!(replies.message().await?.is_none());
        }
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn expiry_during_a_successful_decode() {
    for (path, read_trailers) in [
        (UNARY, false),
        (CLIENT_STREAM, false),
        (SERVER_STREAM, false),
        (SERVER_STREAM, true),
        (BIDI, false),
        (BIDI, true),
    ] {
        for elapsed in [Duration::from_secs(1), LATE] {
            let expired = elapsed >= TIMEOUT && matches!(path, SERVER_STREAM | BIDI);
            for at_threshold in [false, true] {
                for bytes in [REPLY, SECOND] {
                    let target = Reply {
                        chunks: vec![Bytes::from_static(bytes)],
                        ..Reply::ok(path)
                    };
                    let (channel, peer) = upload_budget_peer(target, at_threshold).await;
                    let channel = channel.timeout(TIMEOUT);
                    let start = tokio::time::Instant::now();
                    let decoder = move || {
                        advance_in_decoder(elapsed);
                        Ok(CodecReply)
                    };
                    let result = DECODE_REPLY
                        .scope(
                            Box::new(decoder),
                            bounded(decode(path, &channel, read_trailers)),
                        )
                        .await;
                    assert_eq!(start.elapsed(), elapsed);
                    assert_eq!(
                        result.err().map(|s| s.code()),
                        expired.then_some(Code::DeadlineExceeded),
                        "{path}"
                    );
                    check_probe(&channel, peer, at_threshold, !expired || !at_threshold).await;
                }
            }
        }
    }
}
