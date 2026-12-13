//! A caller may drop a pending unary future as soon as a competing branch wins.
use super::*;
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
        let reply = tokio::spawn(async move {
            let mut call = std::pin::pin!(say_hello(&client));
            poll_fn(|cx| match call.as_mut().poll(cx) {
                Poll::Ready(result) => {
                    assert!(seen.load(Ordering::SeqCst), "response hook skipped");
                    Poll::Ready(Some(result))
                }
                Poll::Pending if seen.load(Ordering::SeqCst) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            })
            .await
        })
        .await
        .unwrap();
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
