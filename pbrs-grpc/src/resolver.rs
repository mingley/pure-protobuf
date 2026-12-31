//! Client resolvers: target URIs, snapshot publication, refresh (CH-02).
//!
//! [`parse_target_uri`] accepts `dns:///`, `passthrough:`, `ipv4:`,
//! `ipv6:`, `unix:`, and `unix-abstract:` targets. Each scheme has a
//! [`ResolverFactory`] in the scheme registry; factories build a resolver
//! that publishes [`Resolution`] snapshots over a
//! `tokio::sync::watch` channel. Readers hold an `Arc` snapshot, so
//! updates never block RPC picks: dialing clones the current `Arc`
//! without awaiting.
//!
//! To look services up elsewhere, write a [`ResolverFactory`] for a scheme of
//! your own. Pass it to one channel with [`ResolverConfig::with_resolver`],
//! or register it for the process with [`register_resolver_factory`].
//!
//! ```no_run
//! use pbrs_grpc::resolver::{
//!     BuiltResolver, ParsedTarget, Resolution, ResolvedAddress, ResolverConfig, ResolverFactory,
//! };
//! use pbrs_grpc::{Channel, Status};
//! use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
//!
//! /// `file:///etc/services/greeter` lists one address per line.
//! struct FileResolver;
//!
//! async fn read(path: &PathBuf) -> Result<Resolution, Status> {
//!     let text = tokio::fs::read_to_string(path)
//!         .await
//!         .map_err(|error| Status::unavailable(error.to_string()))?;
//!     let addresses = text.lines().filter_map(|line| line.parse().ok());
//!     Ok(Resolution::new(addresses.map(ResolvedAddress::Tcp).collect(), 0))
//! }
//!
//! impl ResolverFactory for FileResolver {
//!     fn scheme(&self) -> &str {
//!         "file"
//!     }
//!
//!     fn build(
//!         &self,
//!         target: &ParsedTarget,
//!         _config: &ResolverConfig,
//!     ) -> Pin<Box<dyn Future<Output = Result<BuiltResolver, Status>> + Send + '_>> {
//!         let path = PathBuf::from(format!("/{}", target.endpoint()));
//!         Box::pin(async move {
//!             let initial = read(&path).await?;
//!             Ok(BuiltResolver::spawn(initial, move |updates| async move {
//!                 loop {
//!                     // Read again every minute, or after a failed connection.
//!                     let wait = updates.refresh_requested();
//!                     tokio::time::timeout(Duration::from_secs(60), wait).await.ok();
//!                     if let Ok(next) = read(&path).await {
//!                         updates.publish(next);
//!                     }
//!                     tokio::time::sleep(Duration::from_secs(1)).await;
//!                 }
//!             }))
//!         })
//!     }
//! }
//!
//! # async fn example() -> Result<(), Status> {
//! let config = ResolverConfig::static_only().with_resolver(Arc::new(FileResolver));
//! let channel = Channel::connect_uri("file:///etc/services/greeter", config).await?;
//! # Ok(())
//! # }
//! ```
//!
//! Plain `host:port` is not a URI and keeps its exact behavior on
//! [`Channel::connect`](crate::Channel::connect); URI channels opt in
//! with [`Channel::connect_uri`](crate::Channel::connect_uri). DNS
//! refresh follows [the resolver
//! contract](https://github.com/mingley/pure-protobuf/blob/main/docs/resolver-contract.md):
//! explicit bounds, atomic generations, stale budgets, bounded drain of
//! removed addresses by the caller.
//!
//! IP literals and `localhost` never consult DNS TXT records (A10);
//! Other DNS names fetch `_grpc_config.` TXT service configs (A2),
//! adopted with A21 fallback by resolver-managed channels.

mod choices;
mod dns;
mod fixed;
mod registry;
mod snapshot;
mod target;
mod txt;

pub use dns::{DnsConfig, DnsLookup, DnsScheme, SystemDns, skips_txt_lookup};
pub use fixed::{Ipv4Scheme, Ipv6Scheme, PassthroughScheme, UnixAbstractScheme, UnixScheme};
pub(crate) use registry::ServiceConfigFallback;
pub use registry::{
    BuiltResolver, ResolverConfig, ResolverFactory, ResolverHandle, ResolverTask, ResolverUpdates,
    register_resolver_factory, resolver_for,
};
pub(crate) use snapshot::ConfigUpdate;
#[cfg(feature = "xds")]
pub(crate) use snapshot::SessionRole;
pub use snapshot::{EndpointGroup, Resolution, ResolvedAddress, ResolvedEndpoint};
pub(crate) use target::parse_target;
pub use target::{ParsedTarget, parse_target_uri};
pub use txt::{SystemTxt, TxtLookup, grpc_config_name};
