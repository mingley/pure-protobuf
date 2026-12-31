//! Run a lone request upload on the task that drives its connection.
//!
//! An upload task between the caller and the driver adds a thread wakeup to
//! every message. When a stream has the connection to itself, the driver
//! polls the upload instead. The upload moves to its own task when another
//! stream opens, when it exceeds its [`LocalBudget`], or when the driver stops.

use crate::local_budget::LocalBudget;
use atomic_waker::AtomicWaker;
use futures_util::stream::{FuturesUnordered, Stream};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Instant;

pub(crate) type Upload = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Hands an upload from the call that opened a stream to the driver.
#[derive(Default)]
pub(crate) struct UploadSlot {
    #[allow(
        clippy::disallowed_types,
        reason = "moves one box in or out; no await, wake or drop of an upload under lock"
    )]
    offer: std::sync::Mutex<Offer>,
    /// Lets the driver skip the lock when nothing was offered.
    offered: AtomicBool,
    driver: AtomicWaker,
}

#[derive(Default)]
struct Offer {
    upload: Option<Upload>,
    /// A driver that hosts uploads is running.
    open: bool,
}

impl std::fmt::Debug for UploadSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadSlot").finish_non_exhaustive()
    }
}

impl UploadSlot {
    #[allow(clippy::disallowed_types, reason = "see the field")]
    fn lock(&self) -> std::sync::MutexGuard<'_, Offer> {
        self.offer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Give `upload` to the driver, or return it if the driver cannot take it.
    pub(crate) fn offer(&self, upload: Upload) -> Result<(), Upload> {
        {
            let mut offer = self.lock();
            if !offer.open || offer.upload.is_some() {
                return Err(upload);
            }
            offer.upload = Some(upload);
            self.offered.store(true, Ordering::Release);
        }
        self.driver.wake();
        Ok(())
    }

    fn open(&self) {
        self.lock().open = true;
    }

    fn take(&self, cx: &Context<'_>) -> Option<Upload> {
        self.driver.register(cx.waker());
        if !self.offered.swap(false, Ordering::AcqRel) {
            return None;
        }
        self.lock().upload.take()
    }

    fn close(&self) -> Option<Upload> {
        let mut offer = self.lock();
        offer.open = false;
        offer.upload.take()
    }
}

/// An upload that runs on its own or on the driver. Resolves when it ends.
pub(crate) enum Running {
    Task(tokio::task::JoinHandle<()>),
    /// The sender is dropped unsent if the upload panics.
    Hosted(tokio::sync::oneshot::Receiver<()>),
}

/// Start `upload` on the driver behind `slot`, or on a new task.
pub(crate) fn run(
    upload: impl Future<Output = ()> + Send + 'static,
    slot: Option<&UploadSlot>,
) -> Running {
    #[cfg(feature = "copy-counts")]
    let note = || crate::copy_counts::note_spawn(crate::copy_counts::SpawnSite::ClientBidiUpload);
    let Some(slot) = slot else {
        #[cfg(feature = "copy-counts")]
        note();
        return Running::Task(tokio::spawn(upload));
    };
    let (ended, end) = tokio::sync::oneshot::channel();
    let hosted = Box::pin(async move {
        upload.await;
        ended.send(()).ok();
    });
    if let Err(upload) = slot.offer(hosted) {
        #[cfg(feature = "copy-counts")]
        note();
        drop(tokio::spawn(upload));
    }
    Running::Hosted(end)
}

impl Future for Running {
    /// The error means that the upload panicked or its runtime stopped.
    type Output = Result<(), ()>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match &mut *self {
            Self::Task(task) => Pin::new(task).poll(cx).map_err(drop),
            Self::Hosted(end) => Pin::new(end).poll(cx).map_err(drop),
        }
    }
}

/// The connection operations that [`Host`] needs.
pub(crate) trait HostConnection: Future + Unpin {
    fn upload_slot(&self) -> &UploadSlot;
    /// Request streams that are open now.
    fn open_streams(&self) -> usize;
}

struct Hosted {
    upload: Option<Upload>,
    budget: LocalBudget,
}

impl Hosted {
    fn new(upload: Upload) -> Self {
        Self {
            upload: Some(upload),
            budget: LocalBudget::new(),
        }
    }
}

impl Future for Hosted {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = &mut *self;
        let begun = Instant::now();
        // A panic ends this upload, as it would end its own task. Dropping
        // the upload resets the stream and tells the call.
        let done = catch_unwind(AssertUnwindSafe(|| {
            let done = match &mut this.upload {
                Some(upload) => upload.as_mut().poll(cx).is_ready(),
                None => true,
            };
            if done {
                this.upload = None;
            }
            done
        }));
        match done {
            Ok(false) => {}
            Ok(true) => return Poll::Ready(()),
            Err(_) => {
                let upload = this.upload.take();
                drop(catch_unwind(AssertUnwindSafe(|| drop(upload))));
                return Poll::Ready(());
            }
        }
        if this.budget.spend(begun.elapsed(), true) {
            return Poll::Pending;
        }
        // The new task polls once more and registers its own waker.
        spawn(this.upload.take());
        Poll::Ready(())
    }
}

/// Without a runtime there is nothing left to run the upload on.
fn spawn(upload: Option<Upload>) {
    if let (Some(upload), Ok(runtime)) = (upload, tokio::runtime::Handle::try_current()) {
        drop(runtime.spawn(upload));
    }
}

/// Connection driver that also polls the upload of a lone stream.
pub(crate) struct Host<C: HostConnection> {
    connection: C,
    /// Holds two uploads for the moment between two calls.
    uploads: FuturesUnordered<Hosted>,
}

impl<C: HostConnection> Host<C> {
    /// `enabled` is false when uploads must stay on Tokio's own tasks.
    pub(crate) fn new(connection: C, enabled: bool) -> Self {
        if enabled {
            connection.upload_slot().open();
        }
        Self {
            connection,
            uploads: FuturesUnordered::new(),
        }
    }

    pub(crate) const fn connection(&self) -> &C {
        &self.connection
    }

    fn release(&mut self) {
        for hosted in std::mem::take(&mut self.uploads) {
            spawn(hosted.upload);
        }
    }
}

impl<C: HostConnection> Future for Host<C> {
    type Output = C::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<C::Output> {
        let this = &mut *self;
        if let Some(upload) = this.connection.upload_slot().take(cx) {
            this.uploads.push(Hosted::new(upload));
        }
        if !this.uploads.is_empty() {
            if this.connection.open_streams() > 1 {
                this.release();
            }
            while let Poll::Ready(Some(())) = Pin::new(&mut this.uploads).poll_next(cx) {}
        }
        Pin::new(&mut this.connection).poll(cx)
    }
}

impl<C: HostConnection> Drop for Host<C> {
    fn drop(&mut self) {
        let offered = self.connection.upload_slot().close();
        spawn(offered);
        self.release();
    }
}

#[cfg(test)]
#[path = "hosted_tests.rs"]
mod tests;
