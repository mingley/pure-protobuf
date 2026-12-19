//! Cancel an open upload without dropping Tonic's response stream.
//! Hyper maps an h2 error in the request body to RST_STREAM with that
//! reason. Only the request carries this signal. The next response read
//! must independently report the transport's local CANCEL reset.

use super::{Body, Bytes, Channel, Frame, HttpRequest, HttpResponse, Request, Service, Status};
use futures_util::{FutureExt, StreamExt, future::Shared, stream};
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::sync::oneshot;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Stop = Option<h2::Reason>; // None is an ordinary request half-close.

#[derive(Clone)]
struct Signal(Shared<oneshot::Receiver<Stop>>);

#[derive(Clone)]
pub(super) struct ResetChannel(pub Channel);

impl Service<HttpRequest<Body>> for ResetChannel {
    type Response = HttpResponse<Body>;
    type Error = tonic::transport::Error;
    type Future = <Channel as Service<HttpRequest<Body>>>::Future;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<std::result::Result<(), Self::Error>> {
        self.0.poll_ready(cx)
    }

    fn call(&mut self, mut req: HttpRequest<Body>) -> Self::Future {
        if let Some(Signal(stop)) = req.extensions_mut().remove() {
            req = req.map(|body| Body::new(Upload { body, stop }));
        }
        self.0.call(req)
    }
}

struct Upload {
    body: Body,
    stop: Shared<oneshot::Receiver<Stop>>,
}

impl http_body::Body for Upload {
    type Data = Bytes;
    type Error = Box<dyn Error + Send + Sync>;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, Self::Error>>> {
        match Pin::new(&mut self.stop).poll(cx) {
            Poll::Pending => Pin::new(&mut self.body).poll_frame(cx).map_err(Into::into),
            Poll::Ready(Ok(Some(reason))) => Poll::Ready(Some(Err(h2::Error::from(reason).into()))),
            Poll::Ready(Ok(None)) => Poll::Ready(None),
            Poll::Ready(Err(error)) => Poll::Ready(Some(Err(error.into()))),
        }
    }
}

fn request<T>(
    message: T,
) -> (
    Request<impl futures_util::Stream<Item = T>>,
    oneshot::Sender<Stop>,
) {
    let (tx, rx) = oneshot::channel();
    let mut request = Request::new(stream::iter([message]).chain(stream::pending()));
    request.extensions_mut().insert(Signal(rx.shared()));
    (request, tx)
}

async fn after_first<T>(
    mut replies: tonic::Streaming<T>,
    tx: oneshot::Sender<Stop>,
    stop: Stop,
    payload: impl Fn(&T) -> &[u8],
) -> Result<Option<Status>> {
    let first = replies.message().await?.ok_or("missing first reply")?;
    let body = payload(&first);
    if body.len() != 31_415 || body.iter().any(|&byte| byte != 0) {
        return Err("expected a 31415-byte zero-filled reply".into());
    }
    tx.send(stop)
        .map_err(|_| "upload ended before cancellation")?;
    match replies.message().await {
        Ok(Some(_)) => Err("unexpected second reply".into()),
        Ok(None) => Ok(None),
        Err(status) => Ok(Some(status)),
    }
}

pub(super) async fn pbrs(
    client: &mut super::TestServiceClient,
    stop: Stop,
) -> Result<Option<Status>> {
    use super::{Payload, ResponseParameters, StreamingOutputCallRequest};
    let mut msg = StreamingOutputCallRequest::new();
    let mut size = ResponseParameters::new();
    size.set_size(31_415);
    msg.response_parameters_mut().push(size);
    let mut body = Payload::new();
    body.set_body(vec![0u8; 27_182]);
    msg.set_payload(body);
    let (req, tx) = request(msg);
    let replies = client.full_duplex_call(req).await?.into_inner();
    after_first(replies, tx, stop, |msg| msg.payload().body()).await
}

pub(super) async fn prost(
    client: &mut super::prost_mode::TestServiceClient,
    stop: Stop,
) -> Result<Option<Status>> {
    use super::prost_mode::prost_msgs::{Payload, ResponseParameters, StreamingOutputCallRequest};
    let (req, tx) = request(StreamingOutputCallRequest {
        response_parameters: vec![ResponseParameters {
            size: 31_415,
            ..Default::default()
        }],
        payload: Some(Payload {
            body: vec![0; 27_182],
            ..Default::default()
        }),
        ..Default::default()
    });
    let replies = client.full_duplex_call(req).await?.into_inner();
    after_first(replies, tx, stop, |msg| {
        msg.payload.as_ref().map_or(&[], |p| p.body.as_slice())
    })
    .await
}

fn local_reset(status: &Status) -> Option<h2::Reason> {
    let mut source = status.source();
    while let Some(error) = source {
        if let Some(err) = error.downcast_ref::<h2::Error>() {
            // A bare reason from the outbound body is not itself a stream reset.
            if err.is_reset() && !err.is_remote() && !err.is_library() {
                return err.reason();
            }
        }
        source = error.source();
    }
    None
}

pub(super) fn require_cancel(status: Option<Status>) -> Result<()> {
    let status = status.ok_or("clean EOF after cancellation")?;
    if status.code() != tonic::Code::Cancelled || local_reset(&status) != Some(h2::Reason::CANCEL) {
        return Err(
            format!("expected CANCELLED from a local HTTP/2 CANCEL reset, got {status:?}").into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CodecMode, TestServiceClient, prost_mode};
    use pbrs_grpc::{
        CallLabels, CancellationEvent, CancellationReason, Code, InteropTestService,
        LifecycleObserver, Server, TestServiceServer,
    };
    use std::time::Duration;
    use tokio::sync::mpsc;

    #[derive(Debug, PartialEq)]
    enum Event {
        Cancel(CancellationReason),
        End(Code),
    }

    struct Observe(mpsc::UnboundedSender<Event>);

    impl LifecycleObserver for Observe {
        fn on_cancellation(&self, event: &CancellationEvent<'_>) {
            assert_eq!(event.call.path, "/grpc.testing.TestService/FullDuplexCall");
            self.0.send(Event::Cancel(event.reason)).unwrap();
        }

        fn on_server_call_end(
            &self,
            call: &CallLabels<'_>,
            status: &pbrs_grpc::Status,
            _: Duration,
        ) {
            assert_eq!(call.path, "/grpc.testing.TestService/FullDuplexCall");
            self.0.send(Event::End(status.code())).unwrap();
        }
    }

    #[test]
    fn status_alone_cannot_prove_a_reset() {
        assert!(require_cancel(Some(Status::cancelled("from the server"))).is_err());
        let bare_reason = h2::Error::from(h2::Reason::CANCEL);
        assert!(require_cancel(Some(Status::from(bare_reason))).is_err());
    }

    #[tokio::test]
    async fn native_server_observes_cancel_after_first_reply() {
        tokio::time::timeout(Duration::from_secs(10), async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let (tx, mut events) = mpsc::unbounded_channel();
            let server =
                Server::new(TestServiceServer::new(InteropTestService)).observer(Observe(tx));
            let task = tokio::spawn(async move { server.serve_listener(listener).await.unwrap() });
            let mut prost_client = prost_mode::TestServiceClient::connect("127.0.0.1", port)
                .await
                .unwrap();
            let mut pbrs_client = TestServiceClient::connect("127.0.0.1", port).await.unwrap();
            for codec in [CodecMode::Prost, CodecMode::Pbrs] {
                for (stop, expected) in [
                    (None, Code::Ok),
                    (Some(h2::Reason::PROTOCOL_ERROR), Code::Internal),
                    (Some(h2::Reason::CANCEL), Code::Cancelled),
                ] {
                    let status = match codec {
                        CodecMode::Prost => prost(&mut prost_client, stop).await,
                        CodecMode::Pbrs => pbrs(&mut pbrs_client, stop).await,
                    }
                    .unwrap();
                    if let Some(reason) = stop {
                        assert_eq!(local_reset(status.as_ref().unwrap()), Some(reason));
                        assert_eq!(
                            events.recv().await,
                            Some(Event::Cancel(CancellationReason::PeerReset))
                        );
                    } else {
                        assert!(status.is_none(), "expected clean EOF");
                    }
                    assert_eq!(require_cancel(status).is_ok(), expected == Code::Cancelled);
                    assert_eq!(events.recv().await, Some(Event::End(expected)));
                    assert!(events.try_recv().is_err());
                }
            }
            task.abort();
        })
        .await
        .expect("native cancellation witness stalled");
    }
}
