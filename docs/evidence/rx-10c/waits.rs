//! Scratch build only. Record the events seen in one synchronous poll.
use std::{cell::Cell, future::poll_fn, task::Poll};

#[derive(Default)]
struct Events {
    wait: Cell<Option<&'static str>>,
    refill: Cell<Option<bool>>,
}

tokio::task_local! {
    static EVENTS: Events;
}

/// Return the poll, its wait site and the outcome of any previous producer yield.
pub fn observe<T>(poll: impl FnOnce() -> Poll<T>) -> (Poll<T>, Option<&'static str>, Option<bool>) {
    // sync_scope restores the previous slot on return or unwind. Two calls
    // polled by the same connection task cannot share a marker.
    EVENTS.sync_scope(Events::default(), || {
        let result = poll();
        EVENTS.with(|e| (result, e.wait.get(), e.refill.get()))
    })
}

pub(crate) fn refill(messages: usize) {
    let _ = EVENTS.try_with(|e| assert!(e.refill.replace(Some(messages > 0)).is_none()));
}

pub(crate) fn at<T>(name: &'static str, result: Poll<T>) -> Poll<T> {
    if result.is_pending() {
        let _ = EVENTS.try_with(|e| {
            if e.wait.replace(Some(name)).is_some() {
                e.wait.set(Some("multiple"));
            }
        });
    }
    result
}

pub(crate) async fn track<F: Future>(name: &'static str, future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    poll_fn(|cx| at(name, future.as_mut().poll(cx))).await
}
