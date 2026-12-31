//! Retries of requests whose bodies tonic owns (A6).
//!
//! The first attempt reads the caller's body through [`Attempt`], which keeps
//! a reference to every frame. A later attempt sends those frames again and
//! then goes on reading the same body. Response headers end the recording.

use super::{Answer, Failure};
use crate::Channel;
use crate::client::call::RpcPermit;
use crate::client::retry::{
    POLICY_REPLAY_BYTES, PolicyAttempt, PolicyDecision, RetryWindow, policy_retry_delay,
};
use crate::service_config::RetryPolicy;
use crate::transport::RecvStream;
use bytes::Bytes;
use http::{HeaderValue, Request, Response, StatusCode};
use http_body::{Body, Frame};
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, PoisonError};
use std::task::{Context, Poll};
use tokio::time::Instant;
use tonic::Status;

/// Send `request` until an attempt succeeds or `policy` gives up. The caller
/// enforces `deadline`; attempts only announce it.
pub(super) async fn call(
    channel: Channel,
    request: Request<tonic::body::Body>,
    deadline: Option<Instant>,
    routed: Option<&crate::Metadata>,
    mut permit: Option<RpcPermit>,
    policy: &RetryPolicy,
) -> Result<Response<tonic::body::Body>, Status> {
    let (parts, body) = request.into_parts();
    let recording = Recording::new(body);
    let mut attempts = 1;
    let mut backoff = 0;
    let mut resent = false;
    loop {
        let mut request = Request::from_parts(parts.clone(), recording.attempt());
        if attempts > 1 {
            request.headers_mut().insert(
                "grpc-previous-rpc-attempts",
                HeaderValue::from(attempts - 1),
            );
        }
        let outcome = super::call(&channel, request, deadline, routed, &mut permit).await;
        let error = match &outcome {
            Ok(answer) => match rejection(answer) {
                Some(error) => error,
                None => {
                    recording.stop();
                    return outcome.map(Answer::into_response).map_err(Status::from);
                }
            },
            Err(Failure::Stream(error, _)) => error,
            Err(Failure::Local(_)) => {
                return outcome.map(Answer::into_response).map_err(Status::from);
            }
        };
        let transparent = outcome.is_err()
            && !resent
            && recording.is_complete()
            && error.is_transparent_retryable();
        let delay = if transparent {
            // The peer never processed it, so this one is free.
            resent = true;
            None
        } else {
            let attempt = if recording.is_complete() {
                PolicyAttempt::Retained(attempts)
            } else {
                PolicyAttempt::ReplayOverflow
            };
            // Routes have no retry throttling (A44).
            let decision = policy_retry_delay(
                None,
                Some(policy),
                error,
                attempt,
                &mut backoff,
                false,
                RetryWindow::Open,
            );
            let PolicyDecision::Proceed { delay, .. } = decision else {
                recording.stop();
                return outcome.map(Answer::into_response).map_err(Status::from);
            };
            attempts += 1;
            Some(delay)
        };
        match outcome {
            // The request keeps its place in the channel's limits.
            Ok(mut answer) => permit = answer.body.rpc_permit.take(),
            Err(Failure::Stream(error, route)) if error.is_transport() => {
                channel.inner.discard_conn(&route).await;
            }
            Err(_) => {}
        }
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
    }
}

/// The status of a trailers-only rejection. Any other answer commits.
fn rejection(answer: &Answer) -> Option<&crate::Status> {
    answer
        .body
        .initial_status
        .as_ref()
        .filter(|status| status.code() != crate::Code::Ok)
        .filter(|_| answer.parts.status == StatusCode::OK && answer.body.recv.is_end_stream())
}

/// The caller's body and what attempts have read of it.
struct Recording(Arc<Shared>);

#[expect(
    clippy::disallowed_types,
    reason = "held for one poll of the body, and only the current attempt polls"
)]
type Shared = std::sync::Mutex<State>;

struct State {
    body: tonic::body::Body,
    frames: VecDeque<Bytes>,
    bytes: usize,
    recording: bool,
    /// `body` has nothing more.
    ended: bool,
    /// The only attempt that may read.
    current: u32,
}

impl Recording {
    fn new(body: tonic::body::Body) -> Self {
        Self(Arc::new(Shared::new(State {
            body,
            frames: VecDeque::new(),
            bytes: 0,
            recording: true,
            ended: false,
            current: 0,
        })))
    }

    /// A body for the next attempt. Earlier ones stop reading.
    fn attempt(&self) -> tonic::body::Body {
        let number = {
            let mut state = lock(&self.0);
            state.current += 1;
            state.current
        };
        tonic::body::Body::new(Attempt {
            shared: Arc::clone(&self.0),
            number,
            read: 0,
        })
    }

    /// Whether another attempt could send everything that was read.
    fn is_complete(&self) -> bool {
        lock(&self.0).recording
    }

    /// Keep nothing more. The current attempt still gets all of its frames.
    fn stop(&self) {
        lock(&self.0).recording = false;
    }
}

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The caller's body as one attempt reads it.
struct Attempt {
    shared: Arc<Shared>,
    number: u32,
    /// How many of the recorded frames it has read.
    read: usize,
}

impl Body for Attempt {
    type Data = Bytes;
    type Error = Status;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
        let this = self.get_mut();
        let mut state = lock(&this.shared);
        if state.current != this.number {
            return Poll::Ready(Some(Err(Status::cancelled(
                "another attempt replaced this",
            ))));
        }
        if !state.recording && this.read > 0 {
            let read = this.read.min(state.frames.len());
            drop(state.frames.drain(..read));
            this.read = 0;
        }
        let saved = if state.recording {
            let saved = state.frames.get(this.read).cloned();
            this.read += usize::from(saved.is_some());
            saved
        } else {
            state.frames.pop_front()
        };
        if let Some(saved) = saved {
            return Poll::Ready(Some(Ok(Frame::data(saved))));
        }
        if state.ended {
            return Poll::Ready(None);
        }
        let Poll::Ready(next) = Pin::new(&mut state.body).poll_frame(cx) else {
            return Poll::Pending;
        };
        match &next {
            None => state.ended = true,
            Some(Ok(frame)) if state.recording => match frame.data_ref() {
                Some(data) if data.len() <= POLICY_REPLAY_BYTES.saturating_sub(state.bytes) => {
                    state.bytes += data.len();
                    state.frames.push_back(data.clone());
                    this.read += 1;
                }
                _ => {
                    // This attempt has read everything that is dropped here.
                    state.recording = false;
                    state.frames.clear();
                    this.read = 0;
                }
            },
            Some(Ok(_)) => {}
            // The caller's own failure ends the request.
            Some(Err(_)) => state.recording = false,
        }
        Poll::Ready(next)
    }

    fn is_end_stream(&self) -> bool {
        let state = lock(&self.shared);
        state.current == self.number
            && self.read >= state.frames.len()
            && (state.ended || state.body.is_end_stream())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::poll_fn;
    use tokio::sync::mpsc;

    struct Queue(mpsc::Receiver<Result<Frame<Bytes>, Status>>);

    impl Body for Queue {
        type Data = Bytes;
        type Error = Status;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
            self.0.poll_recv(cx)
        }
    }

    async fn next(body: &mut tonic::body::Body) -> Option<Bytes> {
        let frame = poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await?;
        Some(frame.expect("frame").into_data().expect("data"))
    }

    fn queue() -> (mpsc::Sender<Result<Frame<Bytes>, Status>>, Recording) {
        let (tx, rx) = mpsc::channel(8);
        (tx, Recording::new(tonic::body::Body::new(Queue(rx))))
    }

    async fn send(tx: &mpsc::Sender<Result<Frame<Bytes>, Status>>, data: impl Into<Bytes>) {
        tx.send(Ok(Frame::data(data.into()))).await.expect("send");
    }

    #[tokio::test]
    async fn a_later_attempt_resends_and_goes_on() {
        let (tx, recording) = queue();
        let mut first = recording.attempt();
        send(&tx, "a").await;
        send(&tx, "b").await;
        assert_eq!(next(&mut first).await.expect("a"), "a");
        assert_eq!(next(&mut first).await.expect("b"), "b");
        let mut second = recording.attempt();
        let stale = poll_fn(|cx| Pin::new(&mut first).poll_frame(cx)).await;
        assert!(matches!(stale, Some(Err(_))), "the first must stop reading");
        assert_eq!(next(&mut second).await.expect("a"), "a");
        // The rest of a replay survives the end of the recording.
        recording.stop();
        send(&tx, "c").await;
        drop(tx);
        assert_eq!(next(&mut second).await.expect("b"), "b");
        assert_eq!(next(&mut second).await.expect("c"), "c");
        assert!(next(&mut second).await.is_none());
        assert!(second.is_end_stream());
        assert!(!recording.is_complete());
        assert!(lock(&recording.0).frames.is_empty());
    }

    #[tokio::test]
    async fn a_large_body_is_sent_once() {
        let (tx, recording) = queue();
        let mut first = recording.attempt();
        send(&tx, vec![0; POLICY_REPLAY_BYTES]).await;
        assert!(next(&mut first).await.is_some());
        assert!(recording.is_complete());
        send(&tx, "x").await;
        assert_eq!(next(&mut first).await.expect("x"), "x");
        assert!(!recording.is_complete());
        assert!(lock(&recording.0).frames.is_empty());
        send(&tx, "y").await;
        assert_eq!(next(&mut first).await.expect("y"), "y");
    }
}
