//! Run ready calls on the connection and join only suspended workers.
use super::super::drain::CancelOnDrop;
use crate::keepalive::Busy;
use crate::rt::Runtime;
use futures_util::stream::FuturesUnordered;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::task::JoinHandle;

/// Keep socket accounting alive while an aborted worker leaves user code.
pub(super) struct Scope {
    pub(super) parallel: bool,
    pub(super) workers: Option<Arc<Busy>>,
    pub(super) socket: Option<crate::channelz::SocketHandle>,
}

impl Scope {
    pub(super) fn new(parallel: bool) -> Self {
        Self {
            parallel,
            workers: None,
            socket: None,
        }
    }
}

/// A connection has one scheduling policy for its whole lifetime.
pub(super) enum Calls<F> {
    Inline(FuturesUnordered<F>),
    Workers(FuturesUnordered<Worker>),
}

impl<F: Future<Output = ()>> Calls<F> {
    pub(super) fn new(parallel: bool) -> Self {
        if parallel {
            Self::Workers(FuturesUnordered::new())
        } else {
            Self::Inline(FuturesUnordered::new())
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        match self {
            Self::Inline(calls) => calls.is_empty(),
            Self::Workers(workers) => workers.is_empty(),
        }
    }

    pub(super) fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        match self {
            Self::Inline(calls) => super::poll_admitted(calls, cx),
            Self::Workers(workers) => super::poll_admitted(workers, cx),
        }
    }
}

// Field order makes an abort drop the application and permit before the
// last worker releases the connection, even if it never gets a second poll.
struct Running<F> {
    job: Pin<Box<F>>,
    _lease: crate::keepalive::Lease,
}

impl<F: Future> Future for Running<F> {
    type Output = F::Output;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.job.as_mut().poll(cx)
    }
}

pub(super) struct Worker {
    task: JoinHandle<()>,
    _cancel: CancelOnDrop,
}

impl Worker {
    /// Pin once before polling. Ready jobs never enter a second queue.
    pub(super) fn start<R: Runtime>(
        job: impl Future<Output = ()> + Send + 'static,
        cancel: CancelOnDrop,
        scope: &mut Scope,
    ) -> impl Future<Output = Option<Self>> {
        let mut job = Box::pin(job);
        async move {
            if poll_fn(|cx| Poll::Ready(job.as_mut().poll(cx).is_ready())).await {
                None
            } else {
                let running = Running {
                    job,
                    _lease: scope.workers.get_or_insert_with(Busy::new).start(),
                };
                Some(Self {
                    task: R::spawn(running),
                    _cancel: cancel,
                })
            }
        }
    }
}

impl Future for Worker {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if let Err(error) = std::task::ready!(Pin::new(&mut self.task).poll(cx)) {
            if error.is_panic() {
                std::panic::resume_unwind(error.into_panic());
            }
        }
        Poll::Ready(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort();
    }
}
