//! The standard gRPC health service and a shared status reporter.
//!
//! [`service`] returns the server and its [`HealthReporter`]. Use the reporter
//! to update the process status (the empty name) and named services. Check
//! returns one status, List returns a snapshot, and Watch streams updates.
//! Dropping Watch releases its subscription. The generated client and server
//! expose the usual channel, message-limit, compression, and interceptor APIs.
//!
//! Check returns [`crate::Code::NotFound`] for an unknown service; Watch emits
//! [`ServingStatus::ServiceUnknown`]. Use [`HealthReporter::shutdown`] and
//! [`HealthReporter::resume`] to update all known services.
//! [`crate::Request::set_wait_for_ready`] and
//! [`crate::Outgoing::set_wait_for_ready`] override the client default.
//!
//! ```no_run
//! # async fn example() -> Result<(), pbrs_grpc::Status> {
//! let (health, reporter) = pbrs_grpc::health::service();
//! reporter.set_serving("helloworld.Greeter");
//! pbrs_grpc::Router::new()
//!     .add_service(health)
//!     .serve("127.0.0.1:50051".parse().expect("addr"))
//!     .await?;
//! # Ok(())
//! # }
//! ```

#![allow(missing_docs, reason = "messages come from the code generator")]

include!(concat!(env!("OUT_DIR"), "/health.rs"));

use crate::request::{Request, Response};
use crate::status::Status;
use crate::stream::Streaming;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use tokio::sync::watch;

type Snapshot = Arc<HashMap<String, ServingStatus>>;

/// Publishes serving status for the embedded `grpc.health.v1` service.
///
/// Update each service as it becomes ready. Call [`Self::shutdown`] to mark
/// services unavailable during shutdown. Clients configure health watches
/// separately through [`crate::ChannelConfig::health_checking`] and the
/// service configuration's `healthCheckConfig`.
#[derive(Clone)]
pub struct HealthReporter {
    tx: watch::Sender<Snapshot>,
}

impl fmt::Debug for HealthReporter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HealthReporter")
            .field("services", &self.tx.borrow().len())
            .field("watchers", &self.tx.receiver_count())
            .finish()
    }
}

impl HealthReporter {
    fn new() -> Self {
        let mut map = HashMap::new();
        map.insert(String::new(), ServingStatus::Serving);
        let (tx, _) = watch::channel(Arc::new(map));
        Self { tx }
    }

    /// Mark `name` as [`ServingStatus::Serving`]. The empty name is the process.
    pub fn set_serving(&self, name: impl AsRef<str>) {
        self.set(name.as_ref(), ServingStatus::Serving);
    }

    /// Mark `name` as [`ServingStatus::NotServing`].
    pub fn set_not_serving(&self, name: impl AsRef<str>) {
        self.set(name.as_ref(), ServingStatus::NotServing);
    }

    /// [`Self::set_serving`] under the name of the generated service `S`.
    ///
    /// ```
    /// use pbrs_grpc::{Greeter, GreeterServer};
    ///
    /// struct Hello;
    /// impl Greeter for Hello {}
    ///
    /// let (health, reporter) = pbrs_grpc::health::service();
    /// reporter.set_service_serving::<GreeterServer<Hello>>();
    /// assert!(reporter.status("helloworld.Greeter").is_some());
    /// ```
    pub fn set_service_serving<S: crate::Service>(&self) {
        self.set(S::NAME, ServingStatus::Serving);
    }

    /// [`Self::set_not_serving`] under the name of the generated service `S`.
    pub fn set_service_not_serving<S: crate::Service>(&self) {
        self.set(S::NAME, ServingStatus::NotServing);
    }

    /// Replace the status of `name`.
    pub fn set_status(&self, name: impl AsRef<str>, status: ServingStatus) {
        self.set(name.as_ref(), status);
    }

    /// Forget `name`. [`Health::check`] then returns `NOT_FOUND`;
    /// [`Health::watch`] reports [`ServingStatus::ServiceUnknown`];
    /// [`Health::list`] omits the name.
    pub fn clear(&self, name: impl AsRef<str>) {
        let name = name.as_ref();
        self.tx.send_if_modified(|snap| {
            if !snap.contains_key(name) {
                return false;
            }
            Arc::make_mut(snap).remove(name).is_some()
        });
    }

    /// Current status of `name`, if it has been set.
    ///
    /// The empty name is the process and starts as [`ServingStatus::Serving`].
    /// Unknown names are `None`, matching [`Health::check`]'s `NOT_FOUND`.
    /// [`Health::watch`] reports [`ServingStatus::ServiceUnknown`] for those
    /// instead.
    #[must_use]
    pub fn status(&self, name: impl AsRef<str>) -> Option<ServingStatus> {
        let name = name.as_ref();
        self.tx.borrow().get(name).copied()
    }

    /// Known service names, including the process (`""`).
    ///
    /// Sorted lexicographically, so the empty process name is first. Names
    /// you never set are omitted. [`Health::list`] returns the same set.
    /// After [`Self::shutdown`] the names are
    /// still here, all [`ServingStatus::NotServing`]. After [`Self::resume`]
    /// they are all [`ServingStatus::Serving`].
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.snapshot().keys().cloned().collect();
        names.sort();
        names
    }

    /// In-flight [`Health::watch`] streams.
    ///
    /// Each Watch holds a subscription until the client cancels, the stream
    /// ends, or this reporter is dropped. Zero when no one is watching.
    #[must_use]
    pub fn watchers(&self) -> usize {
        self.tx.receiver_count()
    }

    /// Mark every known name, including the process (`""`), as
    /// [`ServingStatus::NotServing`].
    ///
    /// Load balancers that probe `Check` then stop sending traffic before
    /// you [`crate::Server::serve_until_shutdown`]. Names you never set stay
    /// unknown (`NOT_FOUND` on `Check`, `SERVICE_UNKNOWN` on `Watch`).
    /// [`Self::set_serving`] after this is allowed and brings a name back.
    /// [`Self::resume`] marks every known name [`ServingStatus::Serving`]
    /// without enumerating them.
    pub fn shutdown(&self) {
        self.set_all(ServingStatus::NotServing);
    }

    /// Mark every known name, including the process (`""`), as
    /// [`ServingStatus::Serving`].
    ///
    /// Inverse of [`Self::shutdown`]: abort a drain and advertise again
    /// without enumerating names. Unknown names stay unknown.
    /// [`Self::set_not_serving`] after this is allowed.
    pub fn resume(&self) {
        self.set_all(ServingStatus::Serving);
    }

    fn set_all(&self, status: ServingStatus) {
        self.tx.send_if_modified(|snap| {
            if snap.values().all(|&value| value == status) {
                return false;
            }
            for value in Arc::make_mut(snap).values_mut() {
                *value = status;
            }
            true
        });
    }

    fn set(&self, name: &str, status: ServingStatus) {
        self.tx.send_if_modified(|snap| {
            if snap.get(name) == Some(&status) {
                return false;
            }
            // List may still be reading a snapshot outside the watch lock.
            let map = Arc::make_mut(snap);
            if let Some(current) = map.get_mut(name) {
                *current = status;
            } else {
                map.insert(name.to_owned(), status);
            }
            true
        });
    }

    fn snapshot(&self) -> Snapshot {
        Arc::clone(&self.tx.borrow())
    }

    fn subscribe(&self) -> watch::Receiver<Snapshot> {
        self.tx.subscribe()
    }
}

/// Implementation of [`Health`] backed by a [`HealthReporter`].
#[derive(Clone)]
pub struct HealthService {
    reporter: HealthReporter,
}

impl fmt::Debug for HealthService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HealthService")
            .field("reporter", &self.reporter)
            .finish()
    }
}

impl Health for HealthService {
    async fn check(
        &self,
        request: Request<HealthCheckRequest>,
    ) -> Result<Response<HealthCheckResponse>, Status> {
        let name = request.get_ref().service().to_str().unwrap_or("");
        match self.reporter.status(name) {
            Some(status) => Ok(Response::new(response(status))),
            None => Err(Status::not_found(format!("unknown service {name:?}"))),
        }
    }

    async fn list(
        &self,
        request: Request<HealthListRequest>,
    ) -> Result<Response<HealthListResponse>, Status> {
        drop(request);
        let snap = self.reporter.snapshot();
        let mut msg = HealthListResponse::new();
        for (name, status) in snap.iter() {
            msg.statuses_mut().insert(name.as_str(), response(*status));
        }
        Ok(Response::new(msg))
    }

    async fn watch(
        &self,
        request: Request<HealthCheckRequest>,
    ) -> Result<Response<Streaming<HealthCheckResponse>>, Status> {
        let cancelled = request.cancelled();
        let name = request
            .get_ref()
            .service()
            .to_str()
            .unwrap_or("")
            .to_owned();
        let mut rx = self.reporter.subscribe();
        let (tx, stream) = Streaming::channel(4);
        drop(tokio::spawn(async move {
            let mut last = None;
            tokio::pin!(cancelled);
            loop {
                let status = rx
                    .borrow_and_update()
                    .get(&name)
                    .copied()
                    .unwrap_or(ServingStatus::ServiceUnknown);
                if last != Some(status) {
                    last = Some(status);
                    if tx.send(response(status)).await.is_err() {
                        break;
                    }
                }
                tokio::select! {
                    biased;
                    () = cancelled.as_mut() => break,
                    () = tx.closed() => break,
                    result = rx.changed() => {
                        if result.is_err() {
                            break;
                        }
                    }
                }
            }
        }));
        Ok(Response::new(stream))
    }
}

fn response(status: ServingStatus) -> HealthCheckResponse {
    let mut msg = HealthCheckResponse::new();
    msg.set_status(status);
    msg
}

/// The standard health service and a reporter that drives it.
///
/// The empty service name starts as [`ServingStatus::Serving`]. Named services
/// are unknown until you [`HealthReporter::set_serving`] them.
#[must_use]
pub fn service() -> (HealthServer<HealthService>, HealthReporter) {
    let reporter = HealthReporter::new();
    (
        HealthServer::new(HealthService {
            reporter: reporter.clone(),
        }),
        reporter,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reporter_name_conversion_can_update_the_reporter() {
        struct ReporterName<'a>(&'a HealthReporter);

        impl AsRef<str> for ReporterName<'_> {
            fn as_ref(&self) -> &str {
                self.0.set_serving("other.Service");
                ""
            }
        }

        let reporter = HealthReporter::new();
        let (send, receive) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let status = reporter.status(ReporterName(&reporter));
            assert_eq!(
                reporter.status("other.Service"),
                Some(ServingStatus::Serving)
            );
            assert!(send.send(status).is_ok());
        });

        assert!(matches!(
            receive.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Some(ServingStatus::Serving))
        ));
        assert!(worker.join().is_ok());
    }

    #[test]
    fn unchanged_updates_preserve_the_snapshot_and_watch_version() {
        let reporter = HealthReporter::new();
        let receiver = reporter.subscribe();
        let snapshot = reporter.snapshot();

        reporter.set_serving("");
        reporter.clear("no.Such");
        reporter.resume();

        assert!(Arc::ptr_eq(&snapshot, &reporter.snapshot()));
        assert!(matches!(receiver.has_changed(), Ok(false)));

        reporter.shutdown();
        assert!(matches!(receiver.has_changed(), Ok(true)));
        assert_eq!(reporter.status(""), Some(ServingStatus::NotServing));
        assert_eq!(snapshot.get(""), Some(&ServingStatus::Serving));
    }
}
