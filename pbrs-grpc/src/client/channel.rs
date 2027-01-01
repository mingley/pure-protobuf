//! Channel type: dialing, overlays, and connection metadata.

use super::pool::{self, ChannelInner, Endpoint as PoolEndpoint};
use super::retry::{RetryStats, RetryStatsRecorder};
use crate::config::ChannelConfig;
use crate::interceptor::{ClientHook, ClientInterceptor, ResponseHook};
use crate::limits::ByteBudgetTracker;
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use crate::request::{Call, Request};
use crate::resolver::ResolverConfig;
use crate::service_config::{ServiceConfig, SharedServiceConfig};
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use crate::status::Code;
use crate::status::Status;
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use crate::stream::Streaming;
use crate::telemetry::{LifecycleObserver, ObserverChain, diagnostic_identity};
use crate::tls::ClientTls;
use http::HeaderValue;
use http::Uri;
use http::uri::Authority;
use std::fmt;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
#[cfg(unix)]
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::sync::watch;

/// A direct dial target for [`Channel::connect`].
///
/// Pass a [`SocketAddr`], a `host:port` string or a URI:
///
/// | Target | Dials |
/// | --- | --- |
/// | `host:port` | TCP, with TLS only from the `connect_tls` constructors |
/// | `http://host[:port]` | cleartext HTTP/2, port 80 by default |
/// | `https://host[:port]` | TLS, port 443 by default |
/// | `unix:///path` | a Unix socket |
///
/// An `https` target passed to [`Channel::connect`] trusts the public web
/// roots and verifies the host, like [`ClientTls::webpki`]. To choose the
/// roots, pass your own [`ClientTls`] to [`Channel::connect_tls`]. Paths and
/// queries in an HTTP URI are ignored. Other schemes return
/// [`Code::InvalidArgument`], even on a lazy channel. Use
/// [`Channel::connect_uri`] for resolver targets such as `dns:///`.
///
/// ```
/// use pbrs_grpc::{Channel, Code, Target};
///
/// let target: Target = "greeter.internal:50051".into();
/// assert_eq!(target.authority(), "greeter.internal:50051");
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// let channel = Channel::connect_lazy("https://example.org").expect("lazy");
/// assert_eq!(channel.authority(), "example.org:443");
/// assert_eq!(channel.scheme(), "https");
/// let error = Channel::connect_lazy("dns:///example.org").expect_err("resolver URI");
/// assert_eq!(error.code(), Code::InvalidArgument);
/// # });
/// ```
#[derive(Clone, Debug)]
pub struct Target {
    authority: String,
}

impl Target {
    /// The target as given: `host:port`, or the whole URI.
    #[must_use]
    pub fn authority(&self) -> &str {
        &self.authority
    }

    /// The request authority of this target.
    pub(crate) fn parse(&self) -> Result<Authority, Status> {
        let authority = self.authority.as_str();
        #[cfg(unix)]
        if unix_path(authority).is_some() {
            return Ok(pool::unix_authority());
        }
        if let Some((_, uri)) = http_uri(authority)? {
            return uri_host_port(&uri)?
                .parse()
                .map_err(|e| Status::invalid_argument(format!("invalid URI {authority:?}: {e}")));
        }
        if grpc_go_resolver_uri(authority) {
            return Err(Status::invalid_argument(format!(
                "Target {authority:?} is host:port, not a grpc-go dns:///, passthrough:///, or xds:/// URI; Channel::connect_uri takes resolver targets, Channel::connect dials host:port"
            )));
        }
        if grpc_go_unix_abstract_uri(authority) {
            return Err(Status::invalid_argument(format!(
                "Target {authority:?} is host:port, not a grpc-go unix-abstract:// URI; Channel::connect_unix takes a filesystem path, not a Linux abstract name; Channel::connect dials host:port"
            )));
        }
        if grpc_scheme_uri(authority) {
            return Err(Status::invalid_argument(format!(
                "Target {authority:?} is host:port, not a grpc:// or grpcs:// URI; Channel::connect dials host:port, Channel::connect_tls dials TLS, Channel::origin overlays :authority"
            )));
        }
        self.authority.parse().map_err(|e| {
            Status::unavailable(format!("invalid authority {:?}: {e}", self.authority))
        })
    }

    /// Where and how to connect. `tls` is what the caller configured.
    pub(crate) fn dial(&self, tls: Option<ClientTls>) -> Result<Dial, Status> {
        let authority = self.parse()?;
        #[cfg(unix)]
        if let Some(path) = unix_path(&self.authority) {
            if tls.is_some() {
                return Err(Status::invalid_argument(
                    "TLS over a Unix socket is not supported",
                ));
            }
            return Ok(Dial {
                endpoint: PoolEndpoint::Unix(path.into()),
                authority,
                tls,
            });
        }
        let Some((secure, uri)) = http_uri(&self.authority)? else {
            return Ok(Dial {
                endpoint: PoolEndpoint::Tcp(self.authority.clone()),
                authority,
                tls: tls.map(|tls| tls.for_target(&self.authority)),
            });
        };
        let tls = match (secure, tls) {
            (true, None) => Some(webpki_for(&uri)?),
            (false, Some(_)) => {
                return Err(Status::invalid_argument(format!(
                    "{:?} is a cleartext target; use https:// or host:port with TLS",
                    self.authority
                )));
            }
            (_, tls) => tls,
        };
        Ok(Dial {
            endpoint: PoolEndpoint::Tcp(authority.as_str().to_owned()),
            authority,
            tls: tls.map(|tls| tls.for_target(&self.authority)),
        })
    }
}

/// A validated direct target.
pub(crate) struct Dial {
    pub(crate) endpoint: PoolEndpoint,
    pub(crate) authority: Authority,
    pub(crate) tls: Option<ClientTls>,
}

/// The URI and whether it is `https`, or `None` without an HTTP scheme.
fn http_uri(target: &str) -> Result<Option<(bool, Uri)>, Status> {
    let secure = match uri_scheme(target) {
        Some(scheme) if scheme.eq_ignore_ascii_case("https") => true,
        Some(scheme) if scheme.eq_ignore_ascii_case("http") => false,
        _ => return Ok(None),
    };
    let uri = target
        .parse()
        .map_err(|e| Status::invalid_argument(format!("invalid URI {target:?}: {e}")))?;
    Ok(Some((secure, uri)))
}

/// `host:port` of an HTTP URI, with the default port of its scheme.
fn uri_host_port(uri: &Uri) -> Result<String, Status> {
    let host = uri
        .host()
        .ok_or_else(|| Status::invalid_argument("endpoint URI needs a host authority"))?;
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme() == Some(&http::uri::Scheme::HTTPS) {
            443
        } else {
            80
        });
    if host.contains(':') && !host.starts_with('[') {
        Ok(format!("[{host}]:{port}"))
    } else {
        Ok(format!("{host}:{port}"))
    }
}

/// The TLS settings for an endpoint, given those it was configured with.
pub(super) fn endpoint_tls(
    uri: &Uri,
    configured: Option<ClientTls>,
) -> Result<Option<ClientTls>, Status> {
    match configured {
        None if uri.scheme() == Some(&http::uri::Scheme::HTTPS) => webpki_for(uri).map(Some),
        tls => Ok(tls),
    }
}

fn webpki_for(uri: &Uri) -> Result<ClientTls, Status> {
    let host = uri
        .host()
        .ok_or_else(|| Status::invalid_argument("https endpoint URI needs a host"))?;
    // Certificates name an IPv6 address without the URI brackets.
    let name = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    ClientTls::webpki(name.to_owned())
}

/// The path of `unix:///path`, `unix://path` or `unix:/path`.
#[cfg(unix)]
fn unix_path(target: &str) -> Option<&str> {
    let (scheme, rest) = target.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("unix") {
        return None;
    }
    // `unix:50051` is a host called unix.
    let path = rest
        .strip_prefix("//")
        .or_else(|| rest.starts_with('/').then_some(rest))?;
    (!path.is_empty()).then_some(path)
}

fn uri_scheme(s: &str) -> Option<&str> {
    s.split_once("://").map(|(scheme, _)| scheme)
}

// grpc-go NewClient takes dns:/// / passthrough:/// / xds:/// resolver URIs.
fn grpc_go_resolver_uri(s: &str) -> bool {
    uri_scheme(s).is_some_and(|scheme| {
        scheme.eq_ignore_ascii_case("dns")
            || scheme.eq_ignore_ascii_case("passthrough")
            || scheme.eq_ignore_ascii_case("xds")
    })
}

// grpc-go also takes unix-abstract:// for Linux abstract sockets. That is
// not Target, not tonic unix://, and not Channel::connect_unix.
fn grpc_go_unix_abstract_uri(s: &str) -> bool {
    uri_scheme(s).is_some_and(|scheme| scheme.eq_ignore_ascii_case("unix-abstract"))
}

// Some stacks take grpc:// (h2c) / grpcs:// (TLS). That is not Target, not
// tonic https:// TLS inference, and not Channel::connect_tls.
fn grpc_scheme_uri(s: &str) -> bool {
    uri_scheme(s).is_some_and(|scheme| {
        scheme.eq_ignore_ascii_case("grpc") || scheme.eq_ignore_ascii_case("grpcs")
    })
}

impl From<SocketAddr> for Target {
    fn from(addr: SocketAddr) -> Self {
        Self {
            authority: addr.to_string(),
        }
    }
}

impl From<&str> for Target {
    fn from(authority: &str) -> Self {
        Self {
            authority: authority.to_owned(),
        }
    }
}

impl From<String> for Target {
    fn from(authority: String) -> Self {
        Self { authority }
    }
}

impl From<&String> for Target {
    fn from(authority: &String) -> Self {
        Self {
            authority: authority.clone(),
        }
    }
}

/// A URI with connection settings, for building one or more channels.
///
/// [`Channel::connect`] also takes a URI. Use an endpoint to set options in a
/// chain, supply a connector, or list the members of a balanced channel.
///
/// ```no_run
/// # async fn demo() -> Result<(), pbrs_grpc::Status> {
/// use pbrs_grpc::{ClientTls, Endpoint};
/// use std::time::Duration;
///
/// let ca = std::fs::read("ca.pem")?;
/// let channel = Endpoint::from_static("https://greeter.internal:50051")?
///     .tls_config(ClientTls::ca("greeter.internal", ca)?)?
///     .connect_timeout(Duration::from_secs(2))
///     .timeout(Duration::from_secs(5))
///     .user_agent("shop/1.4")?
///     .connect()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Endpoint {
    uri: Uri,
    /// Socket path of a `unix:` endpoint, whose `uri` is a stand-in.
    #[cfg(unix)]
    unix: Option<std::path::PathBuf>,
    tls: Option<ClientTls>,
    user_agent: Option<HeaderValue>,
    config: ChannelConfig,
    executor: crate::executor::TaskExecutor,
    origin: Option<Arc<Uri>>,
}

impl Endpoint {
    /// Parse an `http://`, `https://` or `unix://` endpoint URI.
    ///
    /// `http` connects in cleartext. `https` connects with TLS, trusting the
    /// public web roots unless [`Self::tls_config`] supplies others, and
    /// verifies the URI host. Missing ports default to 80/443. A Unix endpoint
    /// reports `http://localhost` from [`Self::uri`].
    pub fn from_shared(uri: impl Into<String>) -> Result<Self, Status> {
        let raw = uri.into();
        #[cfg(unix)]
        if let Some(path) = unix_path(&raw) {
            let mut endpoint = Self::from_uri(Uri::from_static("http://localhost"))?;
            endpoint.unix = Some(path.into());
            return Ok(endpoint);
        }
        let uri: Uri = raw
            .parse()
            .map_err(|e| Status::invalid_argument(format!("invalid endpoint URI {raw:?}: {e}")))?;
        Self::from_uri(uri)
    }

    /// [`Self::from_shared`] for a string literal.
    pub fn from_static(uri: &'static str) -> Result<Self, Status> {
        Self::from_shared(uri)
    }

    fn from_uri(uri: Uri) -> Result<Self, Status> {
        match uri.scheme_str() {
            Some("http" | "https") => {}
            Some(scheme) => {
                return Err(Status::invalid_argument(format!(
                    "endpoint URI scheme {scheme:?} is not http or https"
                )));
            }
            None => return Err(Status::invalid_argument("endpoint URI needs a scheme")),
        }
        if uri.host().is_none() {
            return Err(Status::invalid_argument(
                "endpoint URI needs a host authority",
            ));
        }
        Ok(Self {
            uri,
            #[cfg(unix)]
            unix: None,
            tls: None,
            user_agent: None,
            config: ChannelConfig::default(),
            executor: crate::executor::TaskExecutor::default(),
            origin: None,
        })
    }

    /// Set the channel configuration used by subsequent connects.
    #[must_use]
    pub fn with_config(mut self, config: ChannelConfig) -> Self {
        self.config = config;
        self
    }

    /// Use `tls` for this `https` endpoint in place of the public web roots.
    ///
    /// The server name comes from `tls`, not from the URI. An `http` or Unix
    /// endpoint returns [`Code::InvalidArgument`], so TLS settings are never
    /// dropped silently. A balanced channel uses the settings of each
    /// endpoint. With a connector, TLS runs over the stream it returns, so
    /// leave this out if the connector secures the stream itself.
    pub fn tls_config(mut self, tls: ClientTls) -> Result<Self, Status> {
        if !self.is_https() {
            return Err(Status::invalid_argument(
                "TLS settings need an https:// endpoint",
            ));
        }
        self.tls = Some(tls);
        Ok(self)
    }

    /// Put `prefix` before the library version in the `user-agent` header.
    /// See [`Channel::user_agent`]. A balanced channel has one value for all
    /// endpoints, so set it on the channel there.
    pub fn user_agent(mut self, prefix: impl AsRef<str>) -> Result<Self, Status> {
        self.user_agent = Some(crate::wire::user_agent_value(prefix.as_ref())?);
        Ok(self)
    }

    /// Select the source IP for [`Self::connect`] and [`Self::connect_lazy`].
    ///
    /// TCP chooses the source port. `None` clears a previously configured bind,
    /// including one supplied by [`Self::with_config`]. For balanced channels,
    /// set [`ChannelConfig::local_ip_address`] on the shared configuration.
    #[must_use]
    pub fn local_address(mut self, addr: Option<IpAddr>) -> Self {
        self.config = self.config.local_ip_address(addr);
        self
    }

    /// Override the request URI's scheme and authority.
    ///
    /// This does not change dialing, TLS or certificate server-name choices.
    /// The origin's path and query are ignored;
    /// generated and native calls retain their method path. Any URI scheme is
    /// supported. An origin without both a scheme and authority fails the RPC
    /// with [`Code::InvalidArgument`] before request headers are sent.
    ///
    /// [`Channel::scheme`] and client interceptor security context continue to
    /// describe the transport. [`Channel::origin`] can replace the authority
    /// again on a connected clone without changing this scheme override.
    /// [`Channel::request_scheme`] reports the logical wire scheme before
    /// endpoint selection. Balanced helpers validate origins when admitting
    /// each endpoint list.
    #[must_use]
    pub fn origin(mut self, origin: Uri) -> Self {
        self.origin = Some(Arc::new(origin));
        self
    }

    /// Schedule this endpoint's HTTP/2 connection drivers on `executor`.
    ///
    /// Applies to eager and lazy connections, reconnections and custom
    /// connectors. Other helper tasks and Tokio IO/timers retain their existing
    /// runtime requirements. See [`crate::Executor`]. Balance helpers retain
    /// each endpoint's executor, including distinct URI entries that dial
    /// the same socket address.
    #[must_use]
    pub fn executor(mut self, executor: impl crate::Executor) -> Self {
        self.executor = crate::executor::TaskExecutor::new(executor);
        self
    }

    /// The configuration that connections of this endpoint use.
    #[must_use]
    pub fn config(&self) -> ChannelConfig {
        self.config
    }

    /// The parsed endpoint URI.
    #[must_use]
    pub fn uri(&self) -> &Uri {
        &self.uri
    }

    /// Connect using the endpoint's scheme.
    pub async fn connect(&self) -> Result<Channel, Status> {
        let channel = pool::connect_direct(self.dial()?, self.config, self.executor.clone());
        Ok(self.finish(channel.await?))
    }

    /// Build a lazy channel using the endpoint's scheme.
    pub fn connect_lazy(&self) -> Result<Channel, Status> {
        let channel = pool::connect_direct_lazy(self.dial()?, self.config, self.executor.clone());
        Ok(self.finish(channel))
    }

    /// Connect through `connector`, and call it again for every reconnect.
    ///
    /// The connector gets the endpoint URI and returns connected IO, so it can
    /// use a proxy, a tunnel, vsock or its own TLS stack. To run TLS over its
    /// stream here, set [`Self::tls_config`]. Each of the
    /// configured [connections](ChannelConfig::connections) calls it once
    /// before this returns. [`ChannelConfig::connect_timeout`] covers the
    /// connector and the HTTP/2 handshake. A [`Status`] error is returned as
    /// it is; any other error becomes [`Code::Unavailable`].
    ///
    /// ```no_run
    /// # async fn demo() -> Result<(), pbrs_grpc::Status> {
    /// use pbrs_grpc::Endpoint;
    ///
    /// let channel = Endpoint::from_static("http://greeter.internal")?
    ///     .connect_with_redial(|_uri| tokio::net::TcpStream::connect("127.0.0.1:50051"))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn connect_with_redial<IO, E, F, Fut>(&self, connector: F) -> Result<Channel, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
        F: Fn(Uri) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<IO, E>> + Send + 'static,
    {
        let dial = self.custom_dial(connector)?;
        let channel = pool::connect_direct(dial, self.config, self.executor.clone()).await?;
        Ok(self.finish_custom(channel))
    }

    /// [`Self::connect_with_redial`], but call the connector on the first RPC.
    ///
    /// ```
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), pbrs_grpc::Status> {
    /// use pbrs_grpc::Endpoint;
    ///
    /// let channel = Endpoint::from_static("http://greeter.internal")?
    ///     .connect_with_connector_lazy(|_uri| tokio::net::TcpStream::connect("127.0.0.1:50051"))?;
    /// assert_eq!(channel.authority(), "greeter.internal:80");
    /// # Ok(())
    /// # }
    /// ```
    pub fn connect_with_connector_lazy<IO, E, F, Fut>(
        &self,
        connector: F,
    ) -> Result<Channel, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
        F: Fn(Uri) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<IO, E>> + Send + 'static,
    {
        let dial = self.custom_dial(connector)?;
        let channel = pool::connect_direct_lazy(dial, self.config, self.executor.clone());
        Ok(self.finish_custom(channel))
    }

    fn custom_dial<IO, E, F, Fut>(&self, connector: F) -> Result<Dial, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
        F: Fn(Uri) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<IO, E>> + Send + 'static,
    {
        let uri = self.uri.clone();
        Ok(Dial {
            endpoint: PoolEndpoint::custom(self.uri.to_string(), self.connector_tls(), move || {
                connector(uri.clone())
            }),
            authority: self.target()?.parse()?,
            tls: None,
        })
    }

    fn connector_tls(&self) -> Option<ClientTls> {
        let tls = self.tls.clone()?;
        Some(tls.for_target(&self.uri.to_string()))
    }

    fn finish_custom(&self, channel: Channel) -> Channel {
        let channel = self.finish(channel);
        if self.is_https() {
            channel.with_local(|local| local.https = true)
        } else {
            channel
        }
    }

    /// Connect once through a custom connector that returns an already-open IO.
    ///
    /// The channel cannot reconnect. Use [`Self::connect_with_redial`] when the
    /// connector can be called again.
    ///
    /// The connector receives the endpoint URI and owns dialing. The returned
    /// stream is handed to [`Channel::from_io_with`]. With
    /// [`Self::tls_config`], TLS runs over it first. Otherwise an `https` URI
    /// only sets the scheme, and the connector handles TLS.
    pub async fn connect_with_connector<IO, F, Fut>(&self, connector: F) -> Result<Channel, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
        F: FnOnce(Uri) -> Fut,
        Fut: Future<Output = Result<IO, Status>>,
    {
        let begun = tokio::time::Instant::now();
        let io = connector(self.uri.clone()).await?;
        let (target, executor) = (self.target()?, self.executor.clone());
        let channel = match self.connector_tls() {
            None => Channel::from_io_with_task_executor(io, target, self.config, executor).await?,
            Some(tls) => {
                let limit = self.config.handshake_timeout();
                let io = tokio::time::timeout(limit, tls.connect_io_reported(io, begun, limit))
                    .await
                    .map_err(|_| Status::unavailable("tls: handshake timed out"))??;
                Channel::from_io_with_task_executor(io, target, self.config, executor).await?
            }
        };
        let channel = if self.is_https() {
            channel.https_scheme()
        } else {
            channel
        };
        Ok(self.finish(channel))
    }

    /// Static round-robin balance over endpoint URIs.
    ///
    /// Endpoints can use TCP, with or without TLS, or Unix sockets. An `https`
    /// endpoint verifies its URI host with the public web roots, or uses its
    /// [`Self::tls_config`]:
    ///
    /// ```no_run
    /// # async fn demo() -> Result<(), pbrs_grpc::Status> {
    /// use pbrs_grpc::{ChannelConfig, ClientTls, Endpoint};
    ///
    /// // Every backend has a certificate for `orders.internal`.
    /// let tls = ClientTls::ca("orders.internal", std::fs::read("ca.pem")?)?;
    /// let channel = Endpoint::balance_list(
    ///     [
    ///         Endpoint::from_static("https://10.0.0.1:50051")?.tls_config(tls.clone())?,
    ///         Endpoint::from_static("https://10.0.0.2:50051")?.tls_config(tls)?,
    ///     ],
    ///     ChannelConfig::new(),
    /// )
    /// .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Each new connection dials the URI host. Each RPC attempt uses
    /// the logical scheme and authority of its selected endpoint's origin.
    /// Without an origin, it uses the transport scheme and selected URI
    /// authority. The method path is independent of endpoint and origin paths
    /// and queries. [`Channel::origin`] pins request authority on that clone
    /// while preserving each selected endpoint's logical scheme.
    /// Health watches use the selected target without caller-clone overrides.
    ///
    /// Connection settings are shared through `config`. An endpoint with other
    /// settings, or with a [`Self::user_agent`], returns
    /// [`Code::InvalidArgument`] instead of losing them.
    ///
    /// If every endpoint uses TLS, so does the channel: [`Channel::scheme`] is
    /// `https`. Otherwise credentials that need TLS fail on the endpoints
    /// without it.
    pub async fn balance_list(
        endpoints: impl IntoIterator<Item = Endpoint>,
        config: ChannelConfig,
    ) -> Result<Channel, Status> {
        let endpoints: Vec<_> = endpoints.into_iter().collect();
        pool::connect_balanced(endpoints, None, config).await
    }

    /// Dynamic round-robin balance over a watch channel of endpoint lists.
    ///
    /// Request routing, clone overrides, and supported endpoint settings match
    /// [`Self::balance_list`].
    ///
    /// Each observed full list replaces membership. Full URI keys distinguish
    /// entries, even when they dial the same socket. A changed executor or TLS
    /// setting for an existing URI replaces that connection lazily, so reuse
    /// clones of one [`ClientTls`]. Existing RPCs drain
    /// within the configured connection-age grace. Unchanged cloned endpoints
    /// retain their connections, including when only their origin changes.
    /// Invalid later lists retain the last valid list and emit a channelz
    /// warning; an empty later list removes all peers. If every endpoint of
    /// the first list uses TLS, a later list with one that does not is invalid.
    ///
    /// This is a full-snapshot API. [`Self::balance_keyed`] adds and removes
    /// single endpoints instead. It stops
    /// picking a replaced entry when the new snapshot is processed; tonic can
    /// use a prior ready entry once while its replacement becomes ready.
    pub async fn balance_channel(
        endpoints: watch::Receiver<Vec<Endpoint>>,
        config: ChannelConfig,
    ) -> Result<Channel, Status> {
        let mut endpoints = endpoints;
        let initial = endpoints.borrow_and_update().clone();
        pool::connect_balanced(initial, Some(endpoints), config).await
    }

    /// A round-robin channel whose endpoints are added and removed by key.
    ///
    /// The channel starts empty. RPCs fail with [`Code::Unavailable`] until an
    /// endpoint is added, or wait for one with [`Channel::wait_for_ready`].
    /// See [`Self::balance_channel`] for which endpoint settings apply.
    ///
    /// ```
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), pbrs_grpc::Status> {
    /// use pbrs_grpc::{ChannelConfig, Endpoint};
    ///
    /// let (channel, mut endpoints) = Endpoint::balance_keyed(ChannelConfig::new()).await?;
    /// endpoints.insert("a", Endpoint::from_static("http://10.0.0.1:50051")?)?;
    /// endpoints.insert("b", Endpoint::from_static("http://10.0.0.2:50051")?)?;
    /// endpoints.remove(&"a");
    /// assert_eq!(endpoints.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn balance_keyed<K: Eq + std::hash::Hash>(
        config: ChannelConfig,
    ) -> Result<(Channel, EndpointSet<K>), Status> {
        let (publish, updates) = watch::channel(Vec::new());
        let channel = Self::balance_channel(updates, config).await?;
        let endpoints = indexmap::IndexMap::new();
        let set = EndpointSet {
            endpoints,
            publish,
            config,
        };
        Ok((channel, set))
    }

    fn is_https(&self) -> bool {
        self.uri.scheme_str() == Some("https")
    }

    fn dial(&self) -> Result<Dial, Status> {
        #[cfg(unix)]
        if let Some(path) = &self.unix {
            return Ok(Dial {
                endpoint: PoolEndpoint::Unix(path.clone()),
                authority: pool::unix_authority(),
                tls: None,
            });
        }
        self.target()?
            .dial(endpoint_tls(&self.uri, self.tls.clone())?)
    }

    /// Apply the request settings of this endpoint to a new channel.
    fn finish(&self, channel: Channel) -> Channel {
        let channel = match &self.user_agent {
            Some(agent) => channel.with_local(|local| local.user_agent = agent.clone()),
            None => channel,
        };
        match &self.origin {
            Some(origin) => channel.with_local(|local| {
                if let Some(authority) = origin.authority() {
                    local.authority = authority.clone();
                }
                local.origin = Some(Arc::clone(origin));
            }),
            None => channel,
        }
    }

    fn target(&self) -> Result<Target, Status> {
        Ok(Target::from(uri_host_port(&self.uri)?))
    }
}

/// The members of a [balanced channel](Endpoint::balance_keyed).
///
/// Each change is applied in the background. Calls on a removed endpoint may
/// finish within [`ChannelConfig::max_connection_age_grace`]. Dropping the set
/// keeps the last members. Two keys with the same endpoint URI share one
/// connection.
#[derive(Debug)]
pub struct EndpointSet<K> {
    endpoints: indexmap::IndexMap<K, Endpoint>,
    publish: watch::Sender<Vec<Endpoint>>,
    config: ChannelConfig,
}

impl<K: Eq + std::hash::Hash> EndpointSet<K> {
    /// Add `endpoint`, or replace the one that `key` had.
    ///
    /// # Errors
    ///
    /// [`Code::InvalidArgument`] for an endpoint that a balanced channel
    /// cannot use. The set is then unchanged.
    pub fn insert(&mut self, key: K, endpoint: Endpoint) -> Result<(), Status> {
        balance_inputs(std::slice::from_ref(&endpoint), &self.config, false)?;
        self.endpoints.insert(key, endpoint);
        self.publish();
        Ok(())
    }

    /// Remove the endpoint of `key`. Returns whether there was one.
    pub fn remove<Q>(&mut self, key: &Q) -> bool
    where
        Q: ?Sized + std::hash::Hash + indexmap::Equivalent<K>,
    {
        let removed = self.endpoints.shift_remove(key).is_some();
        if removed {
            self.publish();
        }
        removed
    }

    /// The number of keys.
    #[must_use]
    pub fn len(&self) -> usize {
        self.endpoints.len()
    }

    /// Whether there are no endpoints.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.endpoints.is_empty()
    }

    fn publish(&self) {
        self.publish
            .send_replace(self.endpoints.values().cloned().collect());
    }
}

// The canonical defaults, validation and documentation live on ChannelConfig.
macro_rules! endpoint_setters {
    ($( $(#[$doc:meta])* $name:ident($arg:ident: $ty:ty); )*) => {
        impl Endpoint {
            $(
                $(#[$doc])*
                #[doc = concat!(" See [`ChannelConfig::", stringify!($name), "`].")]
                #[must_use]
                pub fn $name(mut self, $arg: $ty) -> Self {
                    self.config = self.config.$name($arg);
                    self
                }
            )*
        }
    };
}

endpoint_setters! {
    /// Set the default deadline of each RPC.
    timeout(timeout: Duration);
    /// Limit how long one connection attempt may take.
    connect_timeout(timeout: Duration);
    /// Open a pool of this many connections.
    connections(n: usize);
    /// Limit RPCs in flight on the channel.
    max_concurrent_rpcs(n: usize);
    /// Limit each incoming message after decompression.
    max_decoding_message_size(limit: usize);
    /// Limit each outgoing message before compression.
    max_encoding_message_size(limit: usize);
    /// Set the initial receive window per HTTP/2 stream.
    initial_stream_window_size(bytes: u32);
    /// Set the initial receive window for an entire connection.
    initial_connection_window_size(bytes: u32);
    /// Size the receive windows from the measured bandwidth-delay product.
    adaptive_window(enable: bool);
    /// Set the largest HTTP/2 frame payload that this side accepts.
    max_frame_size(bytes: u32);
    /// Limit the HPACK table for compressed headers.
    header_table_size(bytes: u32);
    /// Limit how many locally reset streams are remembered.
    max_concurrent_reset_streams(n: usize);
    /// Set how long locally reset streams are remembered.
    reset_stream_duration(dur: Duration);
    /// Limit streams reset for errors of the peer before disconnecting.
    max_local_error_reset_streams(n: usize);
    /// Limit buffered outgoing data.
    max_send_buffer_size(bytes: usize);
    /// Compress outgoing messages.
    send_compressed(enable: bool);
    /// Limit uncompressed HTTP/2 header lists.
    max_header_list_size(bytes: u32);
    /// Set the interval between HTTP/2 keepalive PINGs.
    keep_alive_interval(interval: Duration);
    /// Set the wait for a keepalive acknowledgement.
    keep_alive_timeout(timeout: Duration);
    /// Send keepalive PINGs even without an RPC in flight.
    keep_alive_while_idle(enabled: bool);
    /// Set `TCP_NODELAY` on the connection.
    tcp_nodelay(enabled: bool);
    /// Configure idle time before the first TCP keepalive probe.
    tcp_keepalive(time: Duration);
    /// Set the interval between TCP keepalive probes.
    tcp_keepalive_interval(interval: Duration);
    /// Set the number of unanswered TCP probes before disconnecting.
    tcp_keepalive_retries(retries: u32);
}

/// Normalize the dial port separately from the request authority carried on the wire.
/// An explicit invalid port must never fall back to the default.
fn balanced_tcp_target(uri: &Uri) -> Result<String, Status> {
    let authority = uri
        .authority()
        .ok_or_else(|| Status::invalid_argument("balanced endpoint URI needs an authority"))?;
    let host = authority.host();
    let port = match authority.as_str().strip_prefix(host) {
        Some("") if uri.scheme() == Some(&http::uri::Scheme::HTTPS) => 443,
        Some("") => 80,
        Some(suffix) => suffix
            .strip_prefix(':')
            .filter(|port| port.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|port| port.parse::<u16>().ok())
            .ok_or_else(|| {
                Status::invalid_argument("invalid balanced endpoint authority or port")
            })?,
        None => {
            return Err(Status::invalid_argument(
                "invalid balanced endpoint authority",
            ));
        }
    };
    let host_port = format!("{host}:{port}");
    match host_port.parse::<SocketAddr>() {
        Ok(address) => Ok(address.to_string()),
        Err(_) if rustls::pki_types::DnsName::try_from(host).is_ok() => Ok(host_port),
        Err(_) => Err(Status::invalid_argument("invalid balanced endpoint host")),
    }
}

/// Validate the members of a balanced channel. `shared` is its configuration.
/// `secure` channels promised TLS for every member.
pub(super) fn balance_inputs(
    endpoints: &[Endpoint],
    shared: &ChannelConfig,
    secure: bool,
) -> Result<Vec<pool::BalanceInput>, Status> {
    let mut out = Vec::with_capacity(endpoints.len());
    for endpoint in endpoints {
        if let Some(origin) = &endpoint.origin {
            origin_scheme(origin)?;
        }
        if endpoint.config != ChannelConfig::default() && endpoint.config != *shared {
            return Err(Status::invalid_argument(
                "a balanced endpoint has connection settings of its own; pass them to the balanced channel as its ChannelConfig",
            ));
        }
        if endpoint.user_agent.is_some() {
            return Err(Status::invalid_argument(
                "a balanced endpoint has its own user agent; set it with Channel::user_agent",
            ));
        }
        if secure && !endpoint.is_https() {
            return Err(Status::invalid_argument(
                "a balanced channel that started with TLS endpoints only cannot add one without TLS",
            ));
        }
        #[cfg(unix)]
        let target = match &endpoint.unix {
            Some(path) => pool::BalanceTarget::Unix(path.clone()),
            None => pool::BalanceTarget::Tcp(balanced_tcp_target(&endpoint.uri)?),
        };
        #[cfg(not(unix))]
        let target = pool::BalanceTarget::Tcp(balanced_tcp_target(&endpoint.uri)?);
        out.push(pool::BalanceInput {
            uri: endpoint.uri.clone(),
            origin: endpoint.origin.clone(),
            target,
            tls: endpoint.tls.clone(),
            executor: endpoint.executor.clone(),
        });
    }
    Ok(out)
}

/// Per-clone overlays. Clones share this handle until a setter replaces it,
/// so a channel value copied into an RPC future is two pointers.
#[derive(Clone)]
pub(crate) struct ChannelLocal {
    pub(crate) config: Arc<ChannelConfig>,
    pub(crate) interceptors: Arc<[ClientHook]>,
    pub(crate) response_interceptors: Arc<[ResponseHook]>,
    pub(crate) credentials: Arc<[crate::call_credentials::CredentialsHook]>,
    /// Shared across clones of this lineage. `None` when the cap is unset.
    pub(crate) rpc_slots: Option<Arc<Semaphore>>,
    pub(crate) byte_budget: ByteBudgetTracker,
    pub(crate) user_agent: HeaderValue,
    /// Transport/security scheme. Logical endpoint origins do not change it.
    /// TLS channels start `true`; [`Channel::from_io`] starts `false` until
    /// [`Channel::https_scheme`].
    pub(crate) https: bool,
    /// Logical request origin, separate from transport security and dialing.
    pub(crate) origin: Option<Arc<Uri>>,
    /// Configured authority. Balanced attempts use their selected URI unless
    /// [`Channel::origin`] explicitly overrides this clone.
    pub(crate) authority: Authority,
    /// An explicit clone override wins over a selected balanced URI.
    pub(crate) authority_override: bool,
    pub(crate) observer: Option<Arc<dyn LifecycleObserver>>,
    /// Attached JSON service config (A6/A21/A24), if any. Clones share it.
    pub(crate) service_config: SharedServiceConfig,
    /// Channel-scoped retry statistics. Clones share it.
    pub(crate) retry_stats: Arc<RetryStatsRecorder>,
    /// Binary logger. Clones share it.
    pub(crate) binlog: Option<Arc<crate::binlog::BinaryLogger>>,
    /// Set once a request has an xDS route.
    #[cfg(feature = "xds")]
    pub(crate) xds: Option<crate::xds::Routed>,
}

impl ChannelLocal {
    /// Resolve routing from the connection actually picked for this attempt.
    /// The borrowed metadata cannot change when a balance snapshot is replaced.
    #[inline]
    pub(crate) fn for_attempt<'a>(
        &'a self,
        selected: &'a pool::ConnectionRoute,
    ) -> AttemptRouting<'a> {
        AttemptRouting {
            local: self,
            selected,
        }
    }

    /// Credentials that need TLS were added before this attempt had its
    /// connection. Fail rather than send them.
    fn refuse_cleartext_credentials(&self) -> Result<(), Status> {
        let mut credentials = self.credentials.iter();
        if credentials.any(|hook| hook.requires_transport_security()) {
            return Err(crate::call_credentials::needs_tls());
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn request_scheme(&self) -> Result<&http::uri::Scheme, Status> {
        match &self.origin {
            Some(origin) => origin_scheme(origin),
            None => Ok(if self.https {
                &http::uri::Scheme::HTTPS
            } else {
                &http::uri::Scheme::HTTP
            }),
        }
    }
}

fn origin_scheme(origin: &Uri) -> Result<&http::uri::Scheme, Status> {
    if origin.authority().is_none() {
        return Err(Status::invalid_argument("origin URI needs an authority"));
    }
    origin
        .scheme()
        .ok_or_else(|| Status::invalid_argument("origin URI needs a scheme"))
}

/// Request routing is independent of the transport's security context.
pub(crate) trait RequestRouting: Sync {
    fn authority(&self) -> &Authority;
    fn request_scheme(&self) -> Result<&http::uri::Scheme, Status>;
}

impl RequestRouting for ChannelLocal {
    fn authority(&self) -> &Authority {
        &self.authority
    }

    fn request_scheme(&self) -> Result<&http::uri::Scheme, Status> {
        ChannelLocal::request_scheme(self)
    }
}

/// A request borrows its acquired endpoint metadata until HEADERS are opened.
/// No endpoint metadata is allocated or retained for ordinary direct/RR pools.
pub(crate) struct AttemptRouting<'a> {
    local: &'a ChannelLocal,
    selected: &'a pool::ConnectionRoute,
}

impl RequestRouting for AttemptRouting<'_> {
    fn authority(&self) -> &Authority {
        match self.selected.authority() {
            Some(authority) if !self.local.authority_override => authority,
            _ => &self.local.authority,
        }
    }

    fn request_scheme(&self) -> Result<&http::uri::Scheme, Status> {
        if self.selected.cleartext() {
            self.local.refuse_cleartext_credentials()?;
        }
        match self.selected.scheme() {
            Some(scheme) => Ok(scheme),
            None => self.local.request_scheme(),
        }
    }
}

/// Maintenance watches use the shared transport target: resolver health and
/// load watches retain their resolver authority; balanced health watches use
/// their selected endpoint authority. Caller-clone overlays do not affect them.
pub(crate) struct DirectRouting<'a> {
    pub(crate) authority: &'a Authority,
    pub(crate) https: bool,
}

impl RequestRouting for DirectRouting<'_> {
    fn authority(&self) -> &Authority {
        self.authority
    }

    fn request_scheme(&self) -> Result<&http::uri::Scheme, Status> {
        Ok(if self.https {
            &http::uri::Scheme::HTTPS
        } else {
            &http::uri::Scheme::HTTP
        })
    }
}

/// A shared HTTP/2 connection or pool for gRPC calls.
///
/// Clone the channel for each task. Clones share connections. Configuration
/// methods such as [`Self::timeout`] set defaults on the returned handle and
/// its future clones. A received [`Streaming`] keeps its driver alive after
/// the last channel handle is dropped.
///
/// # Connection lifecycle
///
/// [`Self::connect`] dials immediately. [`Self::connect_lazy`] defers the dial
/// until the first call. Use [`Self::wait_for_ready`] to retry a handshake
/// within the call deadline. With [`Self::from_io`], the application supplies
/// the connection and is responsible for replacing it.
///
/// After a disconnect, the next RPC redials the affected slot. A stream in
/// progress counts as active for [`ChannelConfig::max_connection_idle`].
/// [`ChannelConfig::max_connection_age`] starts draining even a busy connection,
/// allowing [`ChannelConfig::max_connection_age_grace`] for calls to finish.
/// Keepalive pings extend neither limit.
///
/// # Retries
///
/// An attempt can retry transparently once when the transport proves the peer
/// did not process the request. For streaming uploads this requires failure
/// before request headers went out. Use [`Self::service_config`] to opt into
/// method retries or hedging, with at most five configured attempts. A retry
/// policy can replay a bounded upload after a retryable trailers-only failure.
/// Receiving ordinary response headers commits the call.
///
/// # Calling a service
///
/// Generated clients take a channel in their constructor. For a handwritten
/// [`crate::Service`], use [`Self::unary`], [`Self::server_streaming`],
/// [`Self::client_streaming`] or [`Self::bidi`]. Each takes a full method path
/// such as `/helloworld.Greeter/SayHello`.
///
/// All four call shapes work over cleartext HTTP/2, TLS, mutual TLS, Unix
/// sockets and [`Self::from_io`]. Set [message limits](Self::message_limits)
/// and [concurrency limits](ChannelConfig::max_concurrent_rpcs) before
/// sharing the handle.
#[derive(Clone)]
pub struct Channel {
    pub(crate) inner: Arc<ChannelInner>,
    pub(crate) local: Arc<ChannelLocal>,
}

impl Channel {
    /// A setter's private copy of the overlays. Other clones keep the previous
    /// handle.
    pub(super) fn with_local(mut self, update: impl FnOnce(&mut ChannelLocal)) -> Self {
        update(Arc::make_mut(&mut self.local));
        self
    }
}

impl fmt::Debug for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Channel");
        debug
            .field(
                "authority",
                &diagnostic_identity(self.local.authority.as_str(), None),
            )
            .field("endpoint", &"[REDACTED]");
        if let PoolEndpoint::Resolved { current, .. } = &self.inner.endpoint {
            debug.field("resolved_addresses", &current.borrow().addresses().len());
        } else {
            debug.field("connections", &self.inner.slots.len());
        }
        debug
            .field("tls", &self.inner.tls.is_some())
            .field("https", &self.local.https)
            .field("interceptors", &self.local.interceptors.len())
            .field(
                "response_interceptors",
                &self.local.response_interceptors.len(),
            )
            .field("config", &*self.local.config)
            .field("byte_budget_allocated", &self.local.byte_budget.allocated())
            .field("user_agent", &"[REDACTED]")
            .field("observer", &self.local.observer.is_some())
            .field("binary_logger", &self.local.binlog.is_some())
            .finish()
    }
}

impl super::Channel {
    /// Open an HTTP/2 connection to `target` with default settings.
    ///
    /// A `host:port` target is cleartext. An `https://` URI uses TLS with the
    /// public web roots. See [`Target`]. TCP dials honor `HTTPS_PROXY` and `NO_PROXY`. Use [`Self::connect_tls`]
    /// for TLS, [`Self::connect_lazy`] to delay dialing, or [`Self::from_io`]
    /// to supply an established stream.
    pub async fn connect(target: impl Into<Target>) -> Result<Self, Status> {
        Self::connect_with(target, ChannelConfig::default()).await
    }

    /// [`Self::connect`] using `config`.
    ///
    /// [`ChannelConfig::connect_timeout`] bounds the dial. A failed connection
    /// is replaced on demand. [`Self::wait_for_ready`] can retry a handshake
    /// while the RPC deadline permits.
    pub async fn connect_with(
        target: impl Into<Target>,
        config: ChannelConfig,
    ) -> Result<Self, Status> {
        pool::connect_inner(target.into(), config, None).await
    }

    /// Open a cleartext pool with [`ChannelConfig::connections`].
    ///
    /// Each connection has its own HTTP/2 driver task. For TLS or Unix
    /// sockets, pass the pool configuration to [`Self::connect_tls_with`]
    /// or [`Self::connect_unix_with`]. [`Self::from_io`] uses a single connection.
    pub async fn connect_pool(
        target: impl Into<Target>,
        connections: usize,
    ) -> Result<Self, Status> {
        Self::connect_with(target, ChannelConfig::default().connections(connections)).await
    }

    /// Dial `target` and negotiate HTTP/2 using the supplied [`crate::ClientTls`].
    ///
    /// The TLS configuration selects the verification name. [`Self::origin`]
    /// only changes the request authority. Use [`Self::connect_tls_with`] to
    /// customize connection settings.
    pub async fn connect_tls(target: impl Into<Target>, tls: ClientTls) -> Result<Self, Status> {
        Self::connect_tls_with(target, ChannelConfig::default(), tls).await
    }

    /// Dial `target` over TLS using `config`. Every configured
    /// [connection](ChannelConfig::connections) must succeed.
    pub async fn connect_tls_with(
        target: impl Into<Target>,
        config: ChannelConfig,
        tls: ClientTls,
    ) -> Result<Self, Status> {
        pool::connect_inner(target.into(), config, Some(tls)).await
    }

    /// Validate a direct target now and dial on the first RPC.
    ///
    /// The first dial can fail with [`Code::Unavailable`]. Use
    /// [`Self::wait_for_ready`] to wait for the server or
    /// [`Endpoint::connect_with_connector`] to supply a connector.
    pub fn connect_lazy(target: impl Into<Target>) -> Result<Self, Status> {
        Self::connect_lazy_with(target, ChannelConfig::default())
    }

    /// [`Self::connect_lazy`] with `config`. Each pool slot connects on its first RPC.
    pub fn connect_lazy_with(
        target: impl Into<Target>,
        config: ChannelConfig,
    ) -> Result<Self, Status> {
        pool::connect_lazy_inner(target.into(), config, None)
    }

    /// [`Self::connect_lazy`] over TLS.
    pub fn connect_tls_lazy(target: impl Into<Target>, tls: ClientTls) -> Result<Self, Status> {
        Self::connect_tls_lazy_with(target, ChannelConfig::default(), tls)
    }

    /// [`Self::connect_lazy_with`] over TLS.
    pub fn connect_tls_lazy_with(
        target: impl Into<Target>,
        config: ChannelConfig,
        tls: ClientTls,
    ) -> Result<Self, Status> {
        pool::connect_lazy_inner(target.into(), config, Some(tls))
    }

    /// Dial a Unix domain socket over cleartext HTTP/2 with `:authority`
    /// set to `localhost`. Pass a filesystem path, not a `unix://` URI.
    /// TLS over a Unix socket is unsupported.
    #[cfg(unix)]
    pub async fn connect_unix(path: impl AsRef<Path>) -> Result<Self, Status> {
        Self::connect_unix_with(path, ChannelConfig::default()).await
    }

    /// [`Self::connect_unix`] with `config`. Every configured
    /// [connection](ChannelConfig::connections) must succeed.
    #[cfg(unix)]
    pub async fn connect_unix_with(
        path: impl AsRef<Path>,
        config: ChannelConfig,
    ) -> Result<Self, Status> {
        pool::connect_unix_inner(path.as_ref(), config).await
    }

    /// Connect to a [Unix domain socket](Self::connect_unix) on the first RPC.
    #[cfg(unix)]
    pub fn connect_unix_lazy(path: impl AsRef<Path>) -> Result<Self, Status> {
        Self::connect_unix_lazy_with(path, ChannelConfig::default())
    }

    /// [`Self::connect_unix_lazy`] with `config`.
    #[cfg(unix)]
    pub fn connect_unix_lazy_with(
        path: impl AsRef<Path>,
        config: ChannelConfig,
    ) -> Result<Self, Status> {
        let endpoint = PoolEndpoint::Unix(path.as_ref().to_owned());
        let channelz = pool::register_channel_for(&endpoint);
        let dial = pool::DialConfig::named(config, &endpoint.describe(), false);
        Ok(pool::finish_channel(
            endpoint,
            pool::unix_authority(),
            dial,
            None,
            pool::empty_slots(config.connection_count()),
            None,
            SharedServiceConfig::default(),
            channelz,
        ))
    }

    /// Resolve a `dns:///`, `passthrough:`, `ipv4:`, `ipv6:`, `unix:` or
    /// `unix-abstract:` target. For a plain `host:port`, use [`Self::connect`].
    ///
    /// The initial lookup runs immediately. Sockets open on demand using
    /// the current address snapshot. Configure explicit DNS bounds with
    /// [`ResolverConfig::with_dns`](crate::resolver::ResolverConfig::with_dns)
    /// or use [`ResolverConfig::static_only`](crate::resolver::ResolverConfig::static_only)
    /// for static schemes.
    ///
    /// An invalid initial DNS service config returns
    /// [`InvalidArgument`](crate::Code::InvalidArgument) unless you enable
    /// [recovery](crate::resolver::ResolverConfig::with_dns_service_config_recovery).
    pub async fn connect_uri(uri: &str, resolver: ResolverConfig) -> Result<Self, Status> {
        Self::connect_uri_with(uri, ChannelConfig::default(), resolver).await
    }

    /// [`Self::connect_uri`] with `config`.
    pub async fn connect_uri_with(
        uri: &str,
        config: ChannelConfig,
        resolver: ResolverConfig,
    ) -> Result<Self, Status> {
        pool::connect_uri_inner(uri, config, None, resolver).await
    }

    /// [`Self::connect_uri`] over TLS. The configured [`ClientTls`] server name
    /// applies to every resolved address. A resolved IP never replaces the
    /// SNI name. Unix targets are rejected.
    pub async fn connect_tls_uri(
        uri: &str,
        tls: ClientTls,
        resolver: ResolverConfig,
    ) -> Result<Self, Status> {
        Self::connect_tls_uri_with(uri, ChannelConfig::default(), tls, resolver).await
    }

    /// [`Self::connect_tls_uri`] with `config`.
    pub async fn connect_tls_uri_with(
        uri: &str,
        config: ChannelConfig,
        tls: ClientTls,
        resolver: ResolverConfig,
    ) -> Result<Self, Status> {
        pool::connect_uri_inner(uri, config, Some(tls), resolver).await
    }

    /// Speak HTTP/2 over an established bidirectional stream.
    ///
    /// The caller owns connection setup, including TLS and peer verification.
    /// Use [`Self::https_scheme`] to label requests on an already secured stream.
    /// There is no address to redial. After a disconnect, new calls fail with
    /// [`Code::Unavailable`].
    pub async fn from_io<IO>(io: IO, authority: impl Into<Target>) -> Result<Self, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        Self::from_io_with(io, authority, ChannelConfig::default()).await
    }

    /// Send `:scheme https` from a [`Self::from_io`] channel.
    ///
    /// [`Self::connect_tls`] already does. [`Self::from_io`] has no TLS
    /// config, so it reports `http` even when you already encrypted the
    /// stream. Call this when you drove TLS yourself. Pair the server with
    /// [`crate::Incoming::peer`] / [`crate::ConnectionInfo::with_scheme`]
    /// when the accept loop should not trust the peer's preface.
    ///
    /// No-op on TCP and Unix channels: those take `:scheme` from whether
    /// the channel was built with [`crate::ClientTls`]. Read the result with
    /// [`Self::scheme`]. Applies to every call shape on this clone.
    #[must_use]
    pub fn https_scheme(self) -> Self {
        if matches!(
            self.inner.endpoint,
            PoolEndpoint::Once | PoolEndpoint::Custom { .. }
        ) {
            self.with_local(|local| local.https = true)
        } else {
            self
        }
    }

    /// Set the HTTP/2 `:authority` on this handle and its future clones.
    ///
    /// The dial address, TLS verification name and URI scheme stay unchanged.
    /// On a balanced channel the override applies to every selected endpoint.
    /// Shared health watches keep their own transport target. To change both
    /// scheme and authority for one endpoint, use [`Endpoint::origin`].
    pub fn origin(self, authority: impl Into<Target>) -> Result<Self, Status> {
        let target = authority.into();
        let authority = target.authority().parse().map_err(|e| {
            Status::invalid_argument(format!("invalid origin {:?}: {e}", target.authority()))
        })?;
        Ok(self.with_local(|local| {
            local.authority = authority;
            local.authority_override = true;
        }))
    }

    /// [`Self::from_io`] with `config`.
    /// [`ChannelConfig::connections`] is forced to 1: one duplex is one
    /// HTTP/2 connection.
    pub async fn from_io_with<IO>(
        io: IO,
        authority: impl Into<Target>,
        config: ChannelConfig,
    ) -> Result<Self, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        Self::from_io_with_task_executor(
            io,
            authority,
            config,
            crate::executor::TaskExecutor::default(),
        )
        .await
    }

    /// [`Self::from_io_with`] with an explicit connection-driver executor.
    ///
    /// The caller supplies connected IO; the executor drives HTTP/2 after the
    /// handshake. As with [`Self::from_io`], this channel cannot redial.
    pub async fn from_io_with_executor<IO>(
        io: IO,
        authority: impl Into<Target>,
        config: ChannelConfig,
        executor: impl crate::Executor,
    ) -> Result<Self, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        Self::from_io_with_task_executor(
            io,
            authority,
            config,
            crate::executor::TaskExecutor::new(executor),
        )
        .await
    }

    async fn from_io_with_task_executor<IO>(
        io: IO,
        authority: impl Into<Target>,
        config: ChannelConfig,
        executor: crate::executor::TaskExecutor,
    ) -> Result<Self, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let target = authority.into();
        let parsed = target.parse()?;
        let config = config.connections(1);
        let timeout = config.handshake_timeout();
        let dial = pool::DialConfig::named(config, &PoolEndpoint::Once.describe(), false);
        let send = match tokio::time::timeout(
            timeout,
            pool::finish_h2_with_executor(&dial, io, &executor),
        )
        .await
        {
            Ok(result) => result?,
            Err(_) => {
                return Err(Status::unavailable(format!(
                    "connect {parsed}: timed out after {timeout:?}"
                )));
            }
        };
        let endpoint = PoolEndpoint::Once;
        let channelz = pool::register_channel_for(&endpoint);
        let channel_id = channelz.id();
        Ok(pool::finish_channel_with_executor(
            endpoint,
            parsed,
            dial,
            None,
            pool::live_slots(vec![send], channel_id, false),
            None,
            SharedServiceConfig::default(),
            channelz,
            executor,
        ))
    }

    /// The configuration in effect. Applies to every call shape.
    #[must_use]
    pub fn config(&self) -> ChannelConfig {
        *self.local.config
    }

    /// Attach a JSON service-config document (gRPC A6/A21/A24).
    ///
    /// Set per-method defaults (`timeout`, `waitForReady`, message caps,
    /// `retryPolicy`/`hedgingPolicy`), `retryThrottling` and health settings
    /// on this handle. Its clones share the document and retry budget.
    ///
    /// The connection pool keeps its load-balancing policy. On resolved
    /// channels the resolver supplies `loadBalancingConfig`. To choose a
    /// default policy before connecting, use
    /// [`ResolverConfig::with_default_service_config`].
    ///
    /// Before the outbound hooks run, the shorter of the request timeout and
    /// the method timeout applies. [`Self::timeout`] applies without either.
    /// An explicit request choice also wins for wait-for-ready. Otherwise,
    /// enabling it on the method or [channel](Self::wait_for_ready) suffices.
    /// Message size limits use the tightest applicable cap.
    ///
    /// Returns [`Code::InvalidArgument`] for the first invalid entry.
    /// [`Self::config`] configures typed channel and handshake settings.
    ///
    /// ```
    /// use pbrs_grpc::Channel;
    ///
    /// # fn demo(channel: Channel) -> Result<Channel, pbrs_grpc::Status> {
    /// let channel = channel.service_config(
    ///     r#"{"methodConfig": [{"name": [{}], "timeout": "30s"}]}"#,
    /// )?;
    /// # Ok(channel)
    /// # }
    /// ```
    pub fn service_config(self, json: &str) -> Result<Self, Status> {
        let parsed = ServiceConfig::parse(json)?;
        Ok(self.with_local(|local| local.service_config = SharedServiceConfig::new(parsed)))
    }

    /// The attached service-config document, if any.
    #[must_use]
    pub fn service_config_doc(&self) -> Option<ServiceConfig> {
        self.local
            .service_config
            .get()
            .map(|state| state.config.clone())
    }

    /// Snapshot retries recorded by this channel, including its clones.
    #[must_use]
    pub fn retry_stats(&self) -> RetryStats {
        self.local.retry_stats.snapshot()
    }

    /// Check the direct, resolved or balanced pool without dialing or waiting.
    /// A busy pool lock counts as connected. As with any snapshot, the peer
    /// can close the connection before the next call.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.inner.connected()
    }

    /// Cap both the received gRPC payload and the uncompressed message at
    /// `limit` bytes. The default is 4 MiB. See [`Self::message_limits`].
    #[must_use]
    pub fn max_decoding_message_size(self, limit: usize) -> Self {
        let config = Arc::new(self.local.config.max_decoding_message_size(limit));
        self.with_local(|local| local.config = config)
    }

    /// Cap the uncompressed outbound message at `limit` bytes.
    /// Unlimited by default. See [`Self::message_limits`].
    #[must_use]
    pub fn max_encoding_message_size(self, limit: usize) -> Self {
        let config = Arc::new(self.local.config.max_encoding_message_size(limit));
        self.with_local(|local| local.config = config)
    }

    /// Set both message limits on this handle. Exceeding a limit returns
    /// [`Code::ResourceExhausted`]. Use [`Self::max_encoding_message_size`] or
    /// [`Self::max_decoding_message_size`] to change only one direction.
    #[must_use]
    pub fn message_limits(self, limits: crate::MessageLimits) -> Self {
        let config = Arc::new(self.local.config.message_limits(limits));
        self.with_local(|local| local.config = config)
    }

    /// Current outbound and inbound message limits.
    #[must_use]
    pub fn limits(&self) -> crate::MessageLimits {
        self.local.config.limits()
    }

    /// Compress outgoing requests using the configured codec, gzip by default.
    ///
    /// An explicit [`crate::Request::set_compress`] choice wins, including `false`.
    /// For client-streaming and bidirectional calls, [`crate::Outgoing::set_compress`]
    /// also sets the default on the returned [`crate::StreamSender`].
    #[must_use]
    pub fn send_compressed(self) -> Self {
        let config = Arc::new(self.local.config.send_compressed(true));
        self.with_local(|local| local.config = config)
    }

    /// Set the [gzip and deflate effort](ChannelConfig::gzip_compression_level).
    /// The default is 1.
    #[must_use]
    pub fn gzip_compression_level(self, level: u32) -> Self {
        let config = Arc::new(self.local.config.gzip_compression_level(level));
        self.with_local(|local| local.config = config)
    }

    /// Allow or reject compressed responses. Enabled by default.
    #[must_use]
    pub fn accept_compressed(self, accept: bool) -> Self {
        let config = Arc::new(self.local.config.accept_compressed(accept));
        self.with_local(|local| local.config = config)
    }

    /// Set the default [RPC timeout](ChannelConfig::timeout) for this handle.
    ///
    /// It applies when neither the request nor its
    /// [method](Self::service_config) has a timeout.
    /// Interceptors run last and can [clear the timeout](crate::Outgoing::clear_timeout).
    #[must_use]
    pub fn timeout(self, timeout: Duration) -> Self {
        let config = Arc::new(self.local.config.timeout(timeout));
        self.with_local(|local| local.config = config)
    }

    /// Wait for a connection by default. See [`ChannelConfig::wait_for_ready`].
    ///
    /// An explicit [`crate::Request::set_wait_for_ready`] takes precedence.
    /// Interceptors run last and can change or clear this setting.
    #[must_use]
    pub fn wait_for_ready(self) -> Self {
        let config = Arc::new(self.local.config.wait_for_ready(true));
        self.with_local(|local| local.config = config)
    }

    /// Default RPC timeout for requests without their own deadline.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.local.config.rpc_timeout()
    }

    /// Whether calls on this handle wait for the connection to become ready.
    #[must_use]
    pub fn waits_for_ready(&self) -> bool {
        self.local.config.waits_for_ready()
    }

    /// Whether outbound compression is enabled by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.local.config.compresses_outbound()
    }

    /// Compression effort for outbound gzip and deflate.
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.local.config.gzip_level()
    }

    /// Whether this handle accepts compressed responses.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.local.config.accepts_compressed()
    }

    /// Set the [outbound queue capacity](ChannelConfig::stream_buffer) for
    /// future client-streaming and bidirectional calls on this handle.
    /// Existing streams and connection settings stay unchanged.
    #[must_use]
    pub fn stream_buffer(self, messages: usize) -> Self {
        let config = Arc::new(self.local.config.stream_buffer(messages));
        self.with_local(|local| local.config = config)
    }

    /// Number of messages the outbound stream queue can hold.
    #[must_use]
    pub fn stream_buffer_size(&self) -> usize {
        self.local.config.stream_buffer_size()
    }

    /// Set the HTTP/2 send buffer threshold in bytes for future streams.
    ///
    /// Existing connections retain their queue limit. See
    /// [`ChannelConfig::max_send_buffer_size`] for the effective cap.
    /// [`Self::stream_buffer_size`] reports the separate queue capacity in messages.
    #[must_use]
    pub fn max_send_buffer_size(self, bytes: usize) -> Self {
        let config = Arc::new(self.local.config.max_send_buffer_size(bytes));
        self.with_local(|local| local.config = config)
    }

    /// Replace this channel's tracker with one capped at `limit` charged bytes.
    ///
    /// This does not bound all transport memory. See [`crate::ByteBudgetTracker`]
    /// for the accounting scope.
    #[must_use]
    pub fn byte_budget(self, limit: usize) -> Self {
        self.with_local(|local| local.byte_budget = ByteBudgetTracker::with_limit(limit))
    }

    /// Attach an existing [`crate::ByteBudgetTracker`] to this channel.
    #[must_use]
    pub fn with_byte_budget_tracker(self, tracker: ByteBudgetTracker) -> Self {
        self.with_local(|local| local.byte_budget = tracker)
    }

    /// Byte budget tracker in effect.
    #[must_use]
    pub fn byte_budget_tracker(&self) -> &ByteBudgetTracker {
        &self.local.byte_budget
    }

    /// Bytes currently charged to this channel's byte budget tracker.
    #[must_use]
    pub fn byte_budget_allocated(&self) -> usize {
        self.local.byte_budget.allocated()
    }

    /// The configured byte budget limit, if any.
    #[must_use]
    pub fn byte_budget_limit(&self) -> Option<usize> {
        self.local.byte_budget.limit()
    }

    /// Whether this channel's tracker currently has zero charged bytes.
    ///
    /// HTTP/2 and application buffers can still be live.
    #[must_use]
    pub fn is_byte_budget_quiescent(&self) -> bool {
        self.local.byte_budget.is_quiescent()
    }

    /// HTTP/2 send buffer threshold in bytes.
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.local.config.send_buffer_size()
    }

    /// Limit concurrent RPCs across all connections on this handle.
    ///
    /// Excess calls fail with [`Code::ResourceExhausted`] before opening a stream.
    /// Server-streaming and bidirectional calls hold a slot until the received
    /// [`Streaming`] is dropped. The default has no cap.
    ///
    /// Clones share the budget. Reapplying the same limit keeps outstanding RPCs
    /// charged. A different limit starts a separate budget for this handle and its
    /// future clones.
    #[must_use]
    pub fn max_concurrent_rpcs(self, n: usize) -> Self {
        let config = self.local.config.max_concurrent_rpcs(n);
        if config.concurrent_rpc_limit() == self.concurrent_rpc_limit() {
            return self;
        }
        let rpc_slots = pool::rpc_slots_from(config);
        self.with_local(|local| {
            local.config = Arc::new(config);
            local.rpc_slots = rpc_slots;
        })
    }

    /// Maximum concurrent RPCs across this handle's connections, if set.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.local.config.concurrent_rpc_limit()
    }

    /// Prefix the channel's `user-agent`, preserving the `pbrs-grpc/<version>` suffix.
    ///
    /// An empty or whitespace-only prefix restores the default. Use
    /// [`crate::Request::set_user_agent`] for one RPC.
    ///
    /// ```
    /// # fn demo(channel: pbrs_grpc::Channel) -> Result<(), pbrs_grpc::Status> {
    /// let channel = channel.user_agent("inventory/2.1")?;
    /// assert!(channel.grpc_user_agent().starts_with("inventory/2.1 "));
    /// # let _ = channel;
    /// # Ok(())
    /// # }
    /// ```
    pub fn user_agent(self, prefix: impl AsRef<str>) -> Result<Self, Status> {
        let user_agent = crate::wire::user_agent_value(prefix.as_ref())?;
        Ok(self.with_local(|local| local.user_agent = user_agent))
    }

    /// The channel's default `user-agent`. Individual calls can override it.
    /// If the header cannot be displayed as text, this accessor returns the
    /// built-in value and leaves the outbound header unchanged.
    #[must_use]
    pub fn grpc_user_agent(&self) -> &str {
        self.local
            .user_agent
            .to_str()
            .unwrap_or(crate::wire::DEFAULT_UA)
    }

    /// Run a [`ClientInterceptor`] before each outbound call.
    ///
    /// Interceptors run in registration order when the call is constructed, before
    /// its first poll. They share request extensions and see the defaults already
    /// applied to [`crate::Outgoing`]. An error fails the call without opening a
    /// stream. Local status details remain available to the caller.
    ///
    /// The last explicit setting wins. Clearing the timeout removes the channel
    /// deadline. Clearing the user agent or wait-for-ready setting restores the
    /// channel default. For streaming uploads, the final compression choice also
    /// applies to the request sender.
    ///
    /// ```
    /// use pbrs_grpc::{Channel, Outgoing};
    ///
    /// fn identify(channel: Channel) -> Channel {
    ///     channel.intercept(|call: &mut Outgoing<'_>| {
    ///         call.set_user_agent("inventory/2.1")?;
    ///         Ok(())
    ///     })
    /// }
    /// ```
    #[must_use]
    pub fn intercept(self, interceptor: impl ClientInterceptor) -> Self {
        let mut hooks: Vec<ClientHook> = self.local.interceptors.iter().cloned().collect();
        hooks.push(Arc::new(interceptor));
        let interceptors = Arc::<[ClientHook]>::from(hooks);
        self.with_local(|local| local.interceptors = interceptors)
    }

    /// Add per-call credentials, such as a token that has to be renewed.
    ///
    /// They run once per RPC, after the interceptors and within the call's
    /// deadline, and apply to every call shape. Repeated registrations run in
    /// order. A failure ends the call before anything is sent. Unless the
    /// credentials allow it, so does a connection without TLS.
    ///
    /// ```
    /// use pbrs_grpc::{BearerCredentials, Channel};
    ///
    /// fn authorize(channel: Channel) -> Channel {
    ///     channel.call_credentials(BearerCredentials::jwt_file("/var/run/secrets/token"))
    /// }
    /// ```
    #[must_use]
    pub fn call_credentials(self, credentials: impl crate::CallCredentials) -> Self {
        let mut hooks = self.local.credentials.to_vec();
        hooks.push(Arc::new(credentials));
        self.with_local(|local| local.credentials = Arc::from(hooks))
    }

    /// Inspect a successful response before the call returns it.
    ///
    /// Hooks run in registration order and may edit [`crate::ResponseParts`],
    /// including local extensions. An error from a hook fails the call.
    /// An initial error from the peer skips these hooks.
    ///
    /// For streaming responses this runs when headers arrive. Read final trailers
    /// from [`crate::Streaming::trailers`]. For the outbound request, use
    /// [`Self::intercept`].
    #[must_use]
    pub fn on_response(self, interceptor: impl crate::ResponseInterceptor) -> Self {
        let mut hooks: Vec<ResponseHook> =
            self.local.response_interceptors.iter().cloned().collect();
        hooks.push(Arc::new(interceptor));
        let response_interceptors = Arc::<[ResponseHook]>::from(hooks);
        self.with_local(|local| local.response_interceptors = response_interceptors)
    }

    /// Register a lifecycle telemetry observer.
    ///
    /// The observer receives lifecycle events for outbound RPCs:
    /// call start/end, attempt start/end (including transparent retries), queue wait,
    /// bytes sent/received, transport reconnects, rejections, and cancellations.
    /// Paths and targets are raw identity. For metrics, register a
    /// [`crate::telemetry::BoundedMetricObserver`] with a reviewed
    /// [`crate::telemetry::MetricLabelPolicy`].
    ///
    /// Calling this twice stacks observers: the first registered observer runs first.
    #[must_use]
    pub fn observer<O: LifecycleObserver>(self, observer: O) -> Self {
        let observer: Option<Arc<dyn LifecycleObserver>> = Some(match &self.local.observer {
            None => Arc::new(observer),
            Some(prev) => Arc::new(ObserverChain::new(Arc::clone(prev), Arc::new(observer))),
        });
        self.with_local(|local| local.observer = observer)
    }

    /// Record calls using the gRPC binary log format. Treat captured metadata
    /// and message contents as sensitive.
    #[must_use]
    pub fn binary_logger(self, logger: crate::binlog::BinaryLogger) -> Self {
        self.with_local(|local| local.binlog = Some(Arc::new(logger)))
    }

    /// The configured channel authority.
    ///
    /// Taken from the [`Target`] used to dial, unless [`Endpoint::origin`] or
    /// [`Self::origin`] overrode it on this clone. A [`SocketAddr`] is that
    /// address (`127.0.0.1:port`), not TLS SNI (`ClientTls` verifies a name
    /// such as `localhost` separately). Unix sockets send `localhost`
    /// until [`Self::origin`]. Balanced channels expose their diagnostic target
    /// before endpoint selection; requests use the selected endpoint's authority
    /// unless this clone has an explicit [`Self::origin`] override. Interceptor
    /// and call-start labels retain this preselection channel context.
    #[must_use]
    pub fn authority(&self) -> &str {
        self.local.authority.as_str()
    }

    /// Transport/security scheme used by this clone's client interceptors.
    ///
    /// `https` after [`Self::connect_tls`] or [`Self::https_scheme`], otherwise
    /// `http`. Same string as [`crate::Outgoing::scheme`]. Applies to every
    /// call shape. [`Endpoint::origin`] changes the logical request scheme
    /// independently; inspect that with [`Self::request_scheme`].
    #[must_use]
    pub fn scheme(&self) -> &'static str {
        if self.local.https { "https" } else { "http" }
    }

    /// Logical HTTP/2 `:scheme` sent with requests.
    ///
    /// Defaults to [`Self::scheme`]. An [`Endpoint::origin`] overrides it
    /// without changing transport security, dialing or TLS verification.
    /// Returns [`Code::InvalidArgument`] when that origin lacks a scheme or
    /// authority, matching the error returned when an RPC starts. Balanced
    /// channels report their transport scheme here because each attempt picks
    /// its endpoint independently.
    pub fn request_scheme(&self) -> Result<&str, Status> {
        self.local.request_scheme().map(http::uri::Scheme::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::Target;
    use std::net::SocketAddr;

    #[test]
    fn targets_accept_addresses_and_names() {
        let addr: SocketAddr = "127.0.0.1:50051".parse().expect("addr");
        assert_eq!(Target::from(addr).authority(), "127.0.0.1:50051");
        assert_eq!(Target::from("host:1").authority(), "host:1");
        assert_eq!(Target::from("host:1".to_owned()).authority(), "host:1");
    }

    #[test]
    fn bad_authority_is_unavailable_not_a_panic() {
        let err = Target::from("not a host").parse().expect_err("invalid");
        assert_eq!(err.code(), crate::status::Code::Unavailable);
    }

    #[tokio::test]
    async fn uris_choose_the_transport() {
        for (target, authority, scheme) in [
            ("host:1", "host:1", "http"),
            ("unix:1", "unix:1", "http"),
            ("http://host", "host:80", "http"),
            ("HTTP://host:8080/ignored?x=1", "host:8080", "http"),
            ("https://host", "host:443", "https"),
            ("HTTPS://host:8443", "host:8443", "https"),
            ("https://[::1]:8443", "[::1]:8443", "https"),
            #[cfg(unix)]
            ("unix:///tmp/grpc.sock", "localhost", "http"),
            #[cfg(unix)]
            ("unix:/tmp/grpc.sock", "localhost", "http"),
        ] {
            let channel = super::Channel::connect_lazy(target).expect(target);
            assert_eq!(channel.authority(), authority, "{target}");
            assert_eq!(channel.scheme(), scheme, "{target}");
        }
    }

    #[tokio::test]
    async fn tls_settings_never_go_unused() {
        let tls = || crate::ClientTls::webpki("host").expect("tls");
        for target in ["http://host", "unix:///tmp/grpc.sock"] {
            let error = super::Channel::connect_tls_lazy(target, tls()).expect_err(target);
            assert_eq!(error.code(), crate::Code::InvalidArgument, "{target}");
            let endpoint = super::Endpoint::from_static(target).expect(target);
            let error = endpoint.tls_config(tls()).expect_err(target);
            assert_eq!(error.code(), crate::Code::InvalidArgument, "{target}");
        }
        for target in ["host:1", "https://host"] {
            let channel = super::Channel::connect_tls_lazy(target, tls()).expect(target);
            assert_eq!(channel.scheme(), "https", "{target}");
        }
    }

    #[test]
    fn other_schemes_are_invalid_and_name_the_alternative() {
        for (uri, alternative) in [
            ("dns:///localhost:50051", "Channel::connect_uri"),
            ("passthrough:///127.0.0.1:50051", "Channel::connect_uri"),
            ("XDS:///backend", "Channel::connect_uri"),
            ("unix-abstract:///grpc.sock", "Channel::connect_unix"),
            ("grpc://127.0.0.1:50051", "Channel::connect dials"),
            ("grpcs://example.com:443", "Channel::connect_tls"),
        ] {
            let error = Target::from(uri).parse().expect_err(uri);
            assert_eq!(error.code(), crate::Code::InvalidArgument, "{uri}");
            assert!(error.message().contains(alternative), "{error}");
        }
    }

    #[test]
    fn channel_debug_masks_the_authority_and_target() {
        let channel = super::Channel::connect_lazy("127.0.0.1:9").expect("lazy");
        let dbg = format!("{channel:?}");
        assert!(dbg.contains("authority: \"[REDACTED]\""), "{dbg}");
        assert!(dbg.contains("endpoint: \"[REDACTED]\""), "{dbg}");
        assert!(dbg.contains("user_agent: \"[REDACTED]\""), "{dbg}");
        assert!(!dbg.contains("127.0.0.1:9"), "{dbg}");
        assert!(dbg.contains("connections: 1"), "{dbg}");
        assert!(dbg.contains("tls: false"), "{dbg}");
        assert!(dbg.contains("interceptors: 0"), "{dbg}");
        assert!(dbg.contains("response_interceptors: 0"), "{dbg}");
    }

    #[test]
    fn only_a_different_effective_rpc_cap_starts_a_new_budget() {
        use tokio::sync::Semaphore;

        let channel = super::Channel::connect_lazy("127.0.0.1:9").expect("lazy");
        let free = |ch: &super::Channel| {
            ch.local
                .rpc_slots
                .as_ref()
                .expect("cap")
                .available_permits()
        };
        for (limit, alias) in [(1, 0), (Semaphore::MAX_PERMITS, usize::MAX)] {
            let capped = channel.clone().max_concurrent_rpcs(limit);
            let held = capped.take_rpc_slot().expect("admitted").expect("capped");
            let reapplied = capped.clone().max_concurrent_rpcs(alias);
            assert_eq!(free(&reapplied), limit - 1);
            let changed = reapplied.clone().max_concurrent_rpcs(2);
            assert_eq!(free(&changed), 2);
            drop(held);
            assert_eq!(free(&reapplied), limit);
        }
    }

    #[test]
    fn stream_buffer_overlays_a_live_channel() {
        let channel = super::Channel::connect_lazy("127.0.0.1:9")
            .expect("lazy")
            .stream_buffer(64);
        assert_eq!(channel.stream_buffer_size(), 64);
        assert_eq!(channel.config().stream_buffer_size(), 64);
    }

    #[test]
    fn send_buffer_overlays_a_live_channel() {
        let channel = super::Channel::connect_lazy("127.0.0.1:9")
            .expect("lazy")
            .max_send_buffer_size(123_456);
        assert_eq!(channel.send_buffer_size(), 123_456);
        assert_eq!(channel.config().send_buffer_size(), 123_456);
    }

    #[test]
    fn overlay_getters_read_timeout_wait_for_ready_and_gzip() {
        use std::time::Duration;

        let channel = super::Channel::connect_lazy("127.0.0.1:9").expect("lazy");
        assert_eq!(channel.rpc_timeout(), None);
        assert!(!channel.waits_for_ready());
        assert!(!channel.compresses_outbound());
        assert_eq!(channel.gzip_level(), 1);
        assert_eq!(channel.stream_buffer_size(), crate::DEFAULT_STREAM_BUFFER);
        assert_eq!(
            channel.send_buffer_size(),
            crate::DEFAULT_MAX_SEND_BUFFER_SIZE
        );
        assert_eq!(channel.limits(), crate::MessageLimits::default());
        let channel = channel
            .timeout(Duration::from_secs(5))
            .wait_for_ready()
            .send_compressed()
            .gzip_compression_level(9)
            .stream_buffer(32)
            .max_send_buffer_size(123_456)
            .message_limits(crate::MessageLimits::unlimited());
        assert_eq!(channel.rpc_timeout(), Some(Duration::from_secs(5)));
        assert!(channel.waits_for_ready());
        assert!(channel.compresses_outbound());
        assert_eq!(channel.gzip_level(), 9);
        assert_eq!(channel.stream_buffer_size(), 32);
        assert_eq!(channel.send_buffer_size(), 123_456);
        assert_eq!(channel.rpc_timeout(), channel.config().rpc_timeout());
        assert_eq!(
            channel.waits_for_ready(),
            channel.config().waits_for_ready()
        );
        assert_eq!(
            channel.compresses_outbound(),
            channel.config().compresses_outbound()
        );
        assert_eq!(channel.gzip_level(), channel.config().gzip_level());
        assert_eq!(
            channel.stream_buffer_size(),
            channel.config().stream_buffer_size()
        );
        assert_eq!(
            channel.send_buffer_size(),
            channel.config().send_buffer_size()
        );
        assert_eq!(channel.limits().max_decoding(), None);
        assert_eq!(channel.limits(), channel.config().limits());
        assert_eq!(
            super::Channel::connect_lazy("127.0.0.1:9")
                .expect("lazy")
                .gzip_compression_level(10)
                .gzip_level(),
            9
        );
    }
}
