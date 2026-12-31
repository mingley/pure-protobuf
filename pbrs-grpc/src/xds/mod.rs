//! Routing and load balancing from an xDS control plane.
//!
//! Connect to an `xds:` target with [`Channel::connect_uri`](crate::Channel::connect_uri).
//! The channel reads its [`XdsBootstrap`], asks the control plane how to reach
//! the service, and follows later changes. A server started with
//! [`Router::serve_xds`](crate::Router::serve_xds) takes its TLS settings and
//! access rules from the control plane in the same way. See `docs/grfc.md` for the parts of
//! xDS this build supports.
//!
//! ```no_run
//! use pbrs_grpc::resolver::ResolverConfig;
//! use pbrs_grpc::xds::XdsBootstrap;
//! use pbrs_grpc::{Channel, Status};
//!
//! # async fn example() -> Result<(), Status> {
//! let bootstrap = XdsBootstrap::from_json(r#"{
//!     "xds_servers": [{
//!         "server_uri": "control-plane.example:18000",
//!         "channel_creds": [{"type": "insecure"}]
//!     }],
//!     "node": {"id": "client-1"}
//! }"#)?;
//! let resolver = ResolverConfig::static_only().with_xds_bootstrap(bootstrap);
//! let channel = Channel::connect_uri("xds:///greeter.example", resolver).await?;
//! # Ok(())
//! # }
//! ```

mod ads;
mod bootstrap;
mod cache;
mod driver;
mod inbound;
mod lrs;
pub(crate) mod metrics;
mod pattern;
pub(crate) mod proto;
mod rbac;
mod resource;
mod router;
mod security;
mod server;
mod session;
mod status;
#[cfg(test)]
mod tests;

pub(crate) use bootstrap::Target;
pub use bootstrap::XdsBootstrap;
pub(crate) use lrs::CallLoad;
pub(crate) use router::{Decision, InFlight, Routed, Router};
pub(crate) use security::TlsSource;
pub(crate) use server::serve;
pub use server::{ServingMode, XdsServerConfig};
pub(crate) use session::Affinity;
pub use status::XdsStatusService;
