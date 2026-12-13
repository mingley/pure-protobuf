//! A caller may drop a pending call as soon as a competing branch wins.
use super::*;
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, LogRecord, Payload, Sink};
use std::future::poll_fn;
use std::sync::atomic::AtomicBool;
use std::task::{Context, Poll, Waker};

fn exhaust_budget() {
    let mut cx = Context::from_waker(Waker::noop());
    // Bound the loop so an unconstrained task fails instead of hanging.
    for _ in 0..1024 {
        match tokio::task::coop::poll_proceed(&mut cx) {
            Poll::Ready(budget) => budget.made_progress(),
            Poll::Pending => return,
        }
    }
    panic!("expected a cooperative task");
}

// Run in a cooperative task. Model a competing branch winning if the
// call returns Pending after the synchronous response or trailer callback.
async fn drop_if_pending<T: Send + 'static>(
    seen: Arc<AtomicBool>,
    call: impl Future<Output = T> + Send + 'static,
) -> Option<T> {
    tokio::spawn(async move {
        let mut call = std::pin::pin!(call);
        poll_fn(|cx| match call.as_mut().poll(cx) {
            Poll::Ready(result) => {
                assert!(seen.load(Ordering::SeqCst), "callback skipped");
                Poll::Ready(Some(result))
            }
            Poll::Pending if seen.load(Ordering::SeqCst) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        })
        .await
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn unary_credit_survives_an_exhausted_poll_budget() {
    for (ratio, reject, retry) in [(2, false, true), (1, false, false), (2, true, false)] {
        let config = r#"{"methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":2,
            "initialBackoff":"0s","maxBackoff":"0s","backoffMultiplier":1,
            "retryableStatusCodes":["UNAVAILABLE"]}}],"retryThrottling":{"maxTokens":4,"tokenRatio":R}}"#
            .replace(":R", &format!(":{ratio}"));
        let (service, channel, _guard) = channel_with(
            Scripted::new(vec![
                Step::Fail(Code::Unavailable),
                Step::Fail(Code::Unavailable),
                Step::Ok("credit"),
                Step::Fail(Code::Unavailable),
                Step::Ok("retried"),
            ]),
            &config,
        )
        .await;
        assert_eq!(
            say_hello(&channel).await.unwrap_err().code(),
            Code::Unavailable
        );
        assert_eq!(service.calls(), 2);

        let seen = Arc::new(AtomicBool::new(false));
        let hook = seen.clone();
        let client = channel
            .clone()
            .on_response(move |_: &mut pbrs_grpc::ResponseParts| {
                exhaust_budget();
                assert!(!hook.swap(true, Ordering::SeqCst));
                if reject {
                    Err(Status::internal("rejected"))
                } else {
                    Ok(())
                }
            });
        let reply = drop_if_pending(seen, async move { say_hello(&client).await }).await;
        assert_eq!(service.calls(), 3);

        // Two tokens remain before the hook. Only one credit of two lets
        // the next failure leave more than half the four-token capacity.
        let probe = say_hello(&channel).await;
        assert_eq!(
            service.calls(),
            if retry { 5 } else { 4 },
            "ratio={ratio}, reject={reject}"
        );
        if retry {
            assert_eq!(name_of(probe.unwrap().get_ref()), "retried");
        } else {
            assert_eq!(probe.unwrap_err().code(), Code::Unavailable);
        }
        let reply = reply.expect("unary yielded after the response hook");
        if reject {
            assert_eq!(reply.unwrap_err().code(), Code::Internal);
        } else {
            assert_eq!(name_of(reply.unwrap().get_ref()), "credit");
        }
    }
}

#[derive(Debug)]
struct ExhaustOnTrailer(Arc<AtomicBool>);

impl Sink for ExhaustOnTrailer {
    fn emit(&self, record: &LogRecord) {
        if record.entry.event == EventType::ServerTrailer {
            let Some(Payload::Trailer(trailer)) = &record.entry.payload else {
                panic!("missing server trailer");
            };
            assert_eq!(trailer.status_code, Code::Unavailable as u32);
            exhaust_budget();
            assert!(!self.0.swap(true, Ordering::SeqCst));
        }
    }
}

async fn check_refusal(stream: bool) {
    for (capacity, refused, expected) in [(4, true, 1), (6, true, 2), (4, false, 2)] {
        // Only the follow-up method has a retry policy. An explicit refusal
        // on the other method still counts against the shared budget.
        let probe = if stream { "SayHello" } else { "ServerHello" };
        let config = serde_json::json!({
            "methodConfig": [{
                "name": [{"service": "helloworld.Greeter", "method": probe}],
                "retryPolicy": {"maxAttempts": 2, "initialBackoff": "0s",
                    "maxBackoff": "0s", "backoffMultiplier": 1,
                    "retryableStatusCodes": ["UNAVAILABLE"]}
            }],
            "retryThrottling": {"maxTokens": capacity, "tokenRatio": 1}
        });
        let unary = if !stream && refused {
            Step::FailPushback(Code::Unavailable, Pushback::DoNotRetry)
        } else {
            Step::Fail(Code::Unavailable)
        };
        let streaming = if stream && refused {
            StreamStep::FailPushback(Code::Unavailable, Pushback::DoNotRetry)
        } else {
            StreamStep::Fail(Code::Unavailable)
        };
        let service = Scripted::new(vec![unary]).with_streams(vec![streaming]);
        let (service, channel, _guard) = channel_with(service, &config.to_string()).await;
        let seen = Arc::new(AtomicBool::new(false));
        let client = channel.clone().binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            Arc::new(ExhaustOnTrailer(seen.clone())),
        ));
        let direct = drop_if_pending(seen, async move {
            if stream {
                collect_stream(&client).await.unwrap_err()
            } else {
                say_hello(&client).await.unwrap_err()
            }
        })
        .await;
        // A single debit plus the probe's failure reaches half of four
        // tokens. A duplicate debit would wrongly reach half of six.
        let status = if stream {
            assert_eq!(service.stream_calls(), 1);
            say_hello(&channel).await.unwrap_err()
        } else {
            assert_eq!(service.calls(), 1);
            collect_stream(&channel).await.unwrap_err()
        };
        assert_eq!(status.code(), Code::Unavailable);
        assert_eq!(
            service.calls() + service.stream_calls(),
            1 + expected,
            "capacity={capacity}, refused={refused}"
        );
        let direct = direct.expect("yielded after logging a direct response");
        assert_eq!(direct.code(), Code::Unavailable);
        assert_eq!(
            direct.retry_pushback(),
            refused.then_some(Pushback::DoNotRetry)
        );
    }
}

#[tokio::test]
async fn unary_refusal_survives_an_exhausted_poll_budget() {
    check_refusal(false).await;
}

#[tokio::test]
async fn server_stream_refusal_survives_an_exhausted_poll_budget() {
    check_refusal(true).await;
}
