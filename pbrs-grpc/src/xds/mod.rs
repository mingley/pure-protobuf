//! Routing and load balancing from an xDS control plane.
//!
//! Connect to an `xds:` target with [`Channel::connect_uri`](crate::Channel::connect_uri).
//! The channel reads its [`XdsBootstrap`], asks the control plane how to reach
//! the service, and follows later changes. See `docs/grfc.md` for the parts of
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
mod driver;
mod lrs;
mod pattern;
pub(crate) mod proto;
mod resource;
mod router;
mod security;
#[cfg(test)]
mod tests;

pub(crate) use bootstrap::Target;
pub use bootstrap::XdsBootstrap;
pub(crate) use lrs::CallLoad;
pub(crate) use router::{Decision, InFlight, Routed, Router};
pub(crate) use security::TlsSource;
