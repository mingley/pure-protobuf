//! Observe a call through completion or cancel it from another task.

use crate::status::Status;
use futures_core::future::FusedFuture;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

/// A future for an RPC result.
///
/// Await the call to receive a result or a [`Status`]. Dropping a pending
/// call cancels it and resets any open HTTP/2 stream. To observe the
/// cancellation result, call [`Self::cancel`] and keep awaiting.
///
/// A server-streaming or bidirectional call can finish while its response
/// stream is still live. Drop the [`crate::Streaming`] before the end or
/// use a [`CallHandle`] to cancel the remaining work. The call deadline
/// still applies while waiting for headers and reading the stream.
///
/// [`FusedFuture::is_terminated`] becomes true when the future returns
/// `Ready`, regardless of [`Self::is_cancelled`].
#[must_use = "an RPC does nothing until awaited"]
pub struct Call<T> {
    fut: Pin<Box<dyn Future<Output = Result<T, Status>> + Send>>,
    cancel: crate::rpc_cancel::RpcCancel,
    /// Set when [`Future::poll`] returns `Ready`, so [`Drop`] does not RST a
    /// finished RPC.
    done: bool,
}

impl<T> Call<T> {
    pub(crate) fn new(
        cancel: crate::rpc_cancel::RpcCancel,
        fut: Pin<Box<dyn Future<Output = Result<T, Status>> + Send>>,
    ) -> Self {
        Self {
            fut,
            cancel,
            done: false,
        }
    }

    /// Hold the RPC back for `delay` (A33 fault injection). Cancelling the
    /// call ends the wait, and `active` drops when the RPC resolves.
    #[cfg(feature = "xds")]
    pub(crate) fn delayed(mut self, delay: std::time::Duration, active: impl Send + 'static) -> Self
    where
        T: 'static,
    {
        let rpc = std::mem::replace(&mut self.fut, Box::pin(std::future::pending()));
        let cancel = self.cancel.clone();
        self.fut = Box::pin(async move {
            let _active = active;
            tokio::select! {
                biased;
                _ = cancel.wait() => {}
                () = tokio::time::sleep(delay) => {}
            }
            rpc.await
        });
        self
    }

    /// Edit the status of a call that fails.
    #[cfg(feature = "xds")]
    pub(crate) fn on_error(mut self, edit: impl FnOnce(&mut Status) + Send + 'static) -> Self
    where
        T: 'static,
    {
        let rpc = std::mem::replace(&mut self.fut, Box::pin(std::future::pending()));
        self.fut = Box::pin(async move {
            rpc.await.map_err(|mut status| {
                edit(&mut status);
                status
            })
        });
        self
    }

    /// Cancel the RPC. A pending call can then return [`crate::Code::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.signal();
    }

    /// Whether cancellation has been signalled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Get a handle for cancelling this RPC from another task.
    ///
    /// Take it before awaiting the call so you can cancel a live response
    /// stream after the call returns.
    ///
    /// ```no_run
    /// # async fn run(call: pbrs_grpc::Call<u32>) {
    /// let handle = call.handle();
    /// tokio::spawn(async move {
    ///     tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    ///     handle.cancel();
    /// });
    /// let result = call.await;
    /// # let _ = result;
    /// # }
    /// ```
    #[must_use]
    pub fn handle(&self) -> CallHandle {
        CallHandle {
            cancel: std::panic::AssertUnwindSafe(self.cancel.clone()),
        }
    }
}

impl<T> Future for Call<T> {
    type Output = Result<T, Status>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let poll = self.fut.as_mut().poll(cx);
        if poll.is_ready() {
            self.done = true;
        }
        poll
    }
}

impl<T> FusedFuture for Call<T> {
    fn is_terminated(&self) -> bool {
        self.done
    }
}

impl<T> Drop for Call<T> {
    fn drop(&mut self) {
        if !self.done {
            // Wakes a client-streaming pump that still holds the send half;
            // unary RSTs when the boxed future (and its `SendStream`) drops.
            self.cancel.signal_on_drop();
        }
    }
}

impl<T> fmt::Debug for Call<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Call")
            .field("cancelled", &self.cancel.is_cancelled())
            .field("terminated", &self.done)
            .finish_non_exhaustive()
    }
}

/// A cloneable cancellation signal from [`Call::handle`].
///
/// A handle can cancel the RPC before headers arrive, while waiting for
/// a reply after the request stream closes, or while a response stream
/// is still live. Dropping the handle leaves the call running.
///
/// To cancel before sending a first message, keep the [`crate::StreamSender`]
/// alive until the call settles. Closing the sender signals a normal end
/// of input and can race with cancellation.
pub struct CallHandle {
    // Only the public signal/query handle crosses an unwind boundary, not
    // waiter registration. Cancellation sets its atomic flag before waking,
    // and the primary waker releases its state before invoking user code.
    // A panicking executor callback therefore leaves this handle cancelled
    // and usable. Keep the assertion local: registering a waker can panic
    // while AtomicWaker holds its internal registration state.
    cancel: std::panic::AssertUnwindSafe<crate::rpc_cancel::RpcCancel>,
}

impl Clone for CallHandle {
    fn clone(&self) -> Self {
        Self {
            cancel: std::panic::AssertUnwindSafe(self.cancel.0.clone()),
        }
    }
}

impl fmt::Debug for CallHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallHandle")
            .field("cancel", &self.cancel.0)
            .finish()
    }
}

impl CallHandle {
    /// Cancel the RPC, as with [`Call::cancel`].
    pub fn cancel(&self) {
        self.cancel.signal();
    }

    /// Whether cancellation has been signalled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}
