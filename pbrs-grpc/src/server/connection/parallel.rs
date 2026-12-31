//! Run ready calls on the connection and join only suspended workers.
use super::super::drain::CancelOnDrop;
use crate::keepalive::Busy;
use crate::local_budget::LocalBudget;
use crate::rt::Runtime;
use futures_util::stream::FuturesUnordered;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;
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

/// Add a suspended worker. The first one was alone until now.
pub(super) fn admit(workers: &mut FuturesUnordered<Worker>, worker: Worker) {
    if workers.len() == 1 {
        workers.iter_mut().for_each(Worker::set_shared);
    }
    workers.push(worker);
}

type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

// Field order makes an abort drop the application and permit before the
// last worker releases the connection, even if it never gets a second poll.
pub(super) struct Running {
    job: Job,
    _lease: crate::keepalive::Lease,
}

impl Future for Running {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.job.as_mut().poll(cx)
    }
}

/// A suspended call that still runs on the connection task.
struct Local {
    job: Job,
    budget: LocalBudget,
    /// No other suspended call shares the connection.
    alone: bool,
    workers: Arc<Busy>,
    spawn: fn(Running) -> JoinHandle<()>,
}

enum Place {
    Local(Option<Local>),
    Task(JoinHandle<()>),
}

pub(super) struct Worker {
    place: Place,
    _cancel: CancelOnDrop,
}

impl Worker {
    /// Pin once before polling. Ready jobs never enter a second queue.
    ///
    /// An upload waits for DATA that this connection decodes. Waking another
    /// thread for each batch costs more than most handlers do with it, so an
    /// upload stays here until it has used its [`LocalBudget`]. A lone
    /// ping-pong call alternates between the two and stays the same way.
    pub(super) fn start<R: Runtime>(
        job: impl Future<Output = ()> + Send + 'static,
        cancel: CancelOnDrop,
        scope: &mut Scope,
    ) -> impl Future<Output = Option<Self>> {
        let mut job: Job = Box::pin(job);
        async move {
            let begun = Instant::now();
            if poll_fn(|cx| Poll::Ready(job.as_mut().poll(cx).is_ready())).await {
                return None;
            }
            let workers = Arc::clone(scope.workers.get_or_insert_with(Busy::new));
            let mut budget = LocalBudget::new();
            let within = budget.spend(begun.elapsed(), false);
            let local = Local {
                job,
                budget,
                alone: cancel.flag().is_alone(),
                workers,
                spawn: R::spawn::<Running>,
            };
            let stay = cancel.flag().follows_input() && within;
            Some(Self {
                place: if stay {
                    Place::Local(Some(local))
                } else {
                    Place::Task(local.hand_off())
                },
                _cancel: cancel,
            })
        }
    }
}

impl Worker {
    /// Another call has joined. A budget that no longer refills runs out.
    fn set_shared(&mut self) {
        if let Place::Local(Some(local)) = &mut self.place {
            local.alone = false;
        }
    }
}

impl Local {
    fn hand_off(self) -> JoinHandle<()> {
        (self.spawn)(Running {
            job: self.job,
            _lease: self.workers.start(),
        })
    }
}

impl Future for Worker {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if let Place::Local(slot) = &mut self.place {
            let Some(local) = slot else {
                return Poll::Ready(());
            };
            let begun = Instant::now();
            if local.job.as_mut().poll(cx).is_ready() {
                *slot = None;
                return Poll::Ready(());
            }
            if local.budget.spend(begun.elapsed(), local.alone) {
                return Poll::Pending;
            }
            // The new task polls once more and registers its own waker.
            if let Some(local) = slot.take() {
                self.place = Place::Task(local.hand_off());
            }
        }
        let Place::Task(task) = &mut self.place else {
            return Poll::Ready(());
        };
        if let Err(error) = std::task::ready!(Pin::new(task).poll(cx)) {
            if error.is_panic() {
                std::panic::resume_unwind(error.into_panic());
            }
        }
        Poll::Ready(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Place::Task(task) = &self.place {
            task.abort();
        }
    }
}
