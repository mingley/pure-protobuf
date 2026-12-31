//! The xDS bootstrap document: which control plane to ask, and who we are.

use super::proto::envoy::config::core::v3 as core_pb;
use super::security::{CertificateFiles, TrustFile};
use crate::config::ChannelConfig;
use crate::service_config::parse_duration_str;
use crate::status::Status;
use crate::tls::{ClientTls, REFRESH_INTERVAL};
use crate::{BearerCredentials, Channel, resolver::ResolverConfig};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;

/// Where an `xds:` channel or an xDS server finds its control plane.
///
/// This is the JSON bootstrap document other gRPC implementations read
/// ([A27](https://github.com/grpc/proposal/blob/master/A27-xds-global-load-balancing.md)).
/// A channel reads it from the environment unless
/// [`ResolverConfig::with_xds_bootstrap`](crate::resolver::ResolverConfig::with_xds_bootstrap)
/// supplies one.
///
/// Supported fields are `xds_servers`, `node`, `authorities`,
/// `certificate_providers` (`file_watcher`),
/// `client_default_listener_resource_name_template` and
/// `server_listener_resource_name_template`. Channel credentials may be
/// `insecure` or `tls`, and call credentials `jwt_token_file`. The
/// `server_features` that have an effect are `ignore_resource_deletion`,
/// `fail_on_data_errors` and `trusted_xds_server`. Unknown fields, features
/// and credential types are skipped.
#[derive(Clone)]
pub struct XdsBootstrap {
    inner: Arc<Parsed>,
}

pub(super) struct Parsed {
    pub(super) node: core_pb::Node,
    servers: Arc<[Server]>,
    authorities: BTreeMap<String, Authority>,
    listener_template: String,
    server_template: Option<String>,
    certificates: BTreeMap<String, CertificateFiles>,
}

struct Authority {
    servers: Arc<[Server]>,
    listener_template: String,
}

/// One management server and how to reach it.
#[derive(Clone, Debug)]
pub(super) struct Server {
    pub(super) uri: String,
    creds: Creds,
    /// A97 tokens to present to the server.
    tokens: Vec<BearerCredentials>,
    /// A53: keep a cached resource that the server stops listing.
    pub(super) ignore_deletion: bool,
    /// A88: drop a cached resource when it is deleted or its update is bad.
    pub(super) fail_on_data_errors: bool,
    /// A81: let the server choose the authority of a request.
    pub(super) trusted: bool,
}

#[derive(Clone, Debug)]
enum Creds {
    Insecure,
    Tls(TlsFiles),
}

#[derive(Clone, Debug, Default)]
struct TlsFiles {
    ca_certificate_file: Option<PathBuf>,
    spiffe_trust_bundle_map_file: Option<PathBuf>,
    certificate_file: Option<PathBuf>,
    private_key_file: Option<PathBuf>,
    /// Kept between connections, so that files damaged later do not take away
    /// what already works.
    current: Arc<OnceCell<ClientTls>>,
}

/// A field that is absent or null reads as `None`. Any other wrong type is
/// an error, so a typo cannot quietly weaken the configuration.
fn field<'a, T>(
    object: &'a Value,
    name: &str,
    read: impl Fn(&'a Value) -> Option<T>,
) -> Result<Option<T>, Status> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => read(value)
            .map(Some)
            .ok_or_else(|| invalid(format_args!("{name} has the wrong type"))),
    }
}

fn string(object: &Value, name: &str) -> Result<Option<String>, Status> {
    let value = field(object, name, Value::as_str)?;
    Ok(value.filter(|value| !value.is_empty()).map(str::to_owned))
}

fn list<'a>(object: &'a Value, name: &str) -> Result<&'a [Value], Status> {
    Ok(field(object, name, Value::as_array)?.map_or(&[], Vec::as_slice))
}

fn invalid(error: impl fmt::Display) -> Status {
    Status::invalid_argument(format!("xDS bootstrap: {error}"))
}

impl XdsBootstrap {
    /// Parse a bootstrap document.
    pub fn from_json(json: &str) -> Result<Self, Status> {
        let raw: Value = serde_json::from_str(json).map_err(invalid)?;
        let servers = parse_servers(list(&raw, "xds_servers")?)?;
        let mut authorities = BTreeMap::new();
        for (name, authority) in field(&raw, "authorities", Value::as_object)?
            .into_iter()
            .flatten()
        {
            let template = string(authority, "client_listener_resource_name_template")?
                .unwrap_or_else(|| format!("xdstp://{name}/envoy.config.listener.v3.Listener/%s"));
            if !template.starts_with(&format!("xdstp://{name}/")) {
                return Err(invalid(format_args!(
                    "listener template of authority {name:?} must start with xdstp://{name}/"
                )));
            }
            let own = parse_servers(list(authority, "xds_servers")?)?;
            authorities.insert(
                name.clone(),
                Authority {
                    servers: if own.is_empty() {
                        Arc::clone(&servers)
                    } else {
                        own
                    },
                    listener_template: template,
                },
            );
        }
        if servers.is_empty() {
            return Err(invalid("xds_servers is empty"));
        }
        Ok(Self {
            inner: Arc::new(Parsed {
                node: parse_node(raw.get("node").unwrap_or(&Value::Null))?,
                servers,
                authorities,
                listener_template: string(&raw, "client_default_listener_resource_name_template")?
                    .unwrap_or_else(|| "%s".to_owned()),
                server_template: string(&raw, "server_listener_resource_name_template")?,
                certificates: parse_certificates(&raw)?,
            }),
        })
    }

    /// Read the document that `GRPC_XDS_BOOTSTRAP` points to, or else the
    /// document held in `GRPC_XDS_BOOTSTRAP_CONFIG`.
    pub async fn from_env() -> Result<Self, Status> {
        if let Some(path) = std::env::var_os("GRPC_XDS_BOOTSTRAP").filter(|path| !path.is_empty()) {
            let path = PathBuf::from(path);
            let json = tokio::fs::read_to_string(&path)
                .await
                .map_err(|error| invalid(format_args!("{}: {error}", path.display())))?;
            return Self::from_json(&json);
        }
        match std::env::var("GRPC_XDS_BOOTSTRAP_CONFIG") {
            Ok(json) if !json.is_empty() => Self::from_json(&json),
            _ => Err(invalid(
                "set GRPC_XDS_BOOTSTRAP or GRPC_XDS_BOOTSTRAP_CONFIG, or pass ResolverConfig::with_xds_bootstrap",
            )),
        }
    }

    pub(super) fn certificates(&self, provider: &str) -> Option<&CertificateFiles> {
        self.inner.certificates.get(provider)
    }

    pub(super) fn node(&self) -> &core_pb::Node {
        &self.inner.node
    }

    /// The listener that describes `target`, which is what follows `xds:`.
    pub(super) fn listener_name(&self, target: &Target) -> Result<String, Status> {
        let template = match &target.authority {
            None => &self.inner.listener_template,
            Some(name) => {
                &self
                    .inner
                    .authorities
                    .get(name)
                    .ok_or_else(|| invalid(format_args!("no authority named {name:?}")))?
                    .listener_template
            }
        };
        Ok(fill(template, &target.name))
    }

    /// The listener that configures a server on `address` (A36).
    pub(super) fn server_listener_name(&self, address: SocketAddr) -> Result<String, Status> {
        let template = self
            .inner
            .server_template
            .as_ref()
            .ok_or_else(|| invalid("a server needs server_listener_resource_name_template"))?;
        Ok(fill(template, &address.to_string()))
    }

    /// The servers that own `resource`, best first.
    pub(super) fn servers_for(&self, resource: &str) -> Result<Arc<[Server]>, Status> {
        match authority_of(resource) {
            None => Ok(Arc::clone(&self.inner.servers)),
            Some(name) => self
                .inner
                .authorities
                .get(name)
                .map(|authority| Arc::clone(&authority.servers))
                .ok_or_else(|| invalid(format_args!("no authority named {name:?}"))),
        }
    }
}

impl fmt::Debug for XdsBootstrap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("XdsBootstrap")
            .field("servers", &self.inner.servers)
            .field("authorities", &self.inner.authorities.keys())
            .finish_non_exhaustive()
    }
}

/// The authority of an `xdstp:` resource name. Older names have none.
pub(super) fn authority_of(resource: &str) -> Option<&str> {
    resource.strip_prefix("xdstp://")?.split('/').next()
}

/// An `xds:` URI without its scheme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    authority: Option<String>,
    name: String,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let authority = self.authority.as_deref().unwrap_or_default();
        write!(f, "xds://{authority}/{}", self.name)
    }
}

impl Target {
    /// `None` when `uri` has another scheme.
    pub(crate) fn parse(uri: &str) -> Option<Result<Self, Status>> {
        let (scheme, rest) = uri.split_once(':')?;
        if !scheme.eq_ignore_ascii_case("xds") {
            return None;
        }
        let (authority, name) = match rest.strip_prefix("//") {
            Some(rest) => rest.split_once('/').unwrap_or((rest, "")),
            None => ("", rest),
        };
        if name.is_empty() {
            return Some(Err(Status::invalid_argument(format!(
                "target {uri:?} names no service; use xds:///service"
            ))));
        }
        Some(Ok(Self {
            authority: (!authority.is_empty()).then(|| authority.to_owned()),
            name: name.to_owned(),
        }))
    }

    /// The HTTP/2 authority, which also selects the virtual host (A27).
    pub(crate) fn authority(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}

/// Names in the xdstp form are URIs, so what goes into them is escaped.
fn fill(template: &str, name: &str) -> String {
    if template.starts_with("xdstp:") {
        template.replace("%s", &percent_encode(name))
    } else {
        template.replace("%s", name)
    }
}

/// Escape everything a URI path segment list cannot hold.
fn percent_encode(value: &str) -> String {
    use fmt::Write;
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            write!(out, "%{byte:02X}").ok();
        }
    }
    out
}

fn parse_servers(raw: &[Value]) -> Result<Arc<[Server]>, Status> {
    raw.iter().map(parse_server).collect()
}

fn parse_server(raw: &Value) -> Result<Server, Status> {
    let uri = string(raw, "server_uri")?.ok_or_else(|| invalid("server has no server_uri"))?;
    let mut creds = None;
    for entry in list(raw, "channel_creds")? {
        creds = match string(entry, "type")?.as_deref() {
            Some("insecure") => Some(Creds::Insecure),
            Some("tls") => {
                let config = entry.get("config").unwrap_or(&Value::Null);
                let path = |name| string(config, name).map(|path| path.map(PathBuf::from));
                Some(Creds::Tls(TlsFiles {
                    ca_certificate_file: path("ca_certificate_file")?,
                    spiffe_trust_bundle_map_file: path("spiffe_trust_bundle_map_file")?,
                    certificate_file: path("certificate_file")?,
                    private_key_file: path("private_key_file")?,
                    current: Arc::default(),
                }))
            }
            _ => continue,
        };
        break;
    }
    let mut tokens = Vec::new();
    for entry in list(raw, "call_creds")? {
        if string(entry, "type")?.as_deref() == Some("jwt_token_file") {
            let config = entry.get("config").unwrap_or(&Value::Null);
            let path = string(config, "jwt_token_file")?
                .ok_or_else(|| invalid("jwt_token_file call_creds name no file"))?;
            tokens.push(BearerCredentials::jwt_file(path));
        }
    }
    let features = list(raw, "server_features")?;
    let has = |name: &str| features.iter().any(|feature| feature == name);
    Ok(Server {
        tokens,
        ignore_deletion: has("ignore_resource_deletion"),
        fail_on_data_errors: has("fail_on_data_errors"),
        trusted: has("trusted_xds_server"),
        creds: creds.ok_or_else(|| {
            invalid(format_args!(
                "server {uri:?} lists no supported channel_creds; use insecure or tls"
            ))
        })?,
        uri,
    })
}

/// Providers with an unknown plugin are left out. A cluster that names one is
/// rejected.
fn parse_certificates(raw: &Value) -> Result<BTreeMap<String, CertificateFiles>, Status> {
    let mut providers = BTreeMap::new();
    for (name, provider) in field(raw, "certificate_providers", Value::as_object)?
        .into_iter()
        .flatten()
    {
        if string(provider, "plugin_name")?.as_deref() != Some("file_watcher") {
            continue;
        }
        let config = provider.get("config").unwrap_or(&Value::Null);
        let bad = |what: &str| invalid(format_args!("certificate provider {name:?} {what}"));
        let path = |field| string(config, field).map(|path| path.map(PathBuf::from));
        let identity = match (path("certificate_file")?, path("private_key_file")?) {
            (Some(certificate), Some(key)) => Some((certificate, key)),
            (None, None) => None,
            _ => return Err(bad("needs both certificate_file and private_key_file")),
        };
        // A87: the CA file is for implementations that lack trust bundles.
        let ca = path("ca_certificate_file")?.map(TrustFile::Ca);
        let trust = path("spiffe_trust_bundle_map_file")?
            .map(TrustFile::Spiffe)
            .or(ca);
        if trust.is_none() && identity.is_none() {
            return Err(bad("names no files"));
        }
        let refresh = match string(config, "refresh_interval")? {
            None => REFRESH_INTERVAL,
            Some(text) => {
                parse_duration_str(&text).ok_or_else(|| bad("has a bad refresh_interval"))?
            }
        };
        providers.insert(
            name.clone(),
            CertificateFiles {
                trust,
                identity,
                refresh,
            },
        );
    }
    Ok(providers)
}

fn parse_node(raw: &Value) -> Result<core_pb::Node, Status> {
    let mut node = core_pb::Node::new();
    node.set_id(string(raw, "id")?.unwrap_or_default());
    node.set_cluster(string(raw, "cluster")?.unwrap_or_default());
    if let Some(metadata) = raw.get("metadata").filter(|value| !value.is_null()) {
        node.set_metadata(
            pbrs::wkt::Struct::from_json(&metadata.to_string())
                .map_err(|error| invalid(format_args!("node.metadata: {error}")))?,
        );
    }
    if let Some(raw) = raw.get("locality").filter(|value| !value.is_null()) {
        let mut locality = core_pb::Locality::new();
        locality.set_region(string(raw, "region")?.unwrap_or_default());
        locality.set_zone(string(raw, "zone")?.unwrap_or_default());
        locality.set_sub_zone(string(raw, "sub_zone")?.unwrap_or_default());
        node.set_locality(locality);
    }
    node.set_user_agent_name("pbrs-grpc");
    node.set_user_agent_version(env!("CARGO_PKG_VERSION"));
    for feature in [
        "envoy.lb.does_not_support_overprovisioning",
        "xds.config.resource-in-sotw",
    ] {
        node.client_features_mut().push(feature);
    }
    Ok(node)
}

impl Server {
    /// A channel to this server. Certificate files are read on every
    /// connection attempt, so a rotated one is picked up.
    pub(super) async fn connect(&self) -> Result<Channel, Status> {
        let config = ChannelConfig::default()
            .keep_alive_interval(Duration::from_secs(300))
            .message_limits(crate::MessageLimits::unlimited());
        let address = self
            .uri
            .strip_prefix("dns:")
            .map_or(self.uri.as_str(), |rest| rest.trim_start_matches('/'));
        let static_target = ["unix:", "unix-abstract:", "passthrough:", "ipv4:", "ipv6:"]
            .iter()
            .any(|scheme| address.starts_with(scheme));
        let channel = match (&self.creds, static_target) {
            (Creds::Insecure, false) => Channel::connect_with(address, config).await,
            (Creds::Insecure, true) => {
                Channel::connect_uri_with(address, config, ResolverConfig::static_only()).await
            }
            (Creds::Tls(files), false) => {
                Channel::connect_tls_with(address, config, files.tls(address).await?).await
            }
            (Creds::Tls(_), true) => Err(invalid(format_args!(
                "tls channel_creds need a host:port or dns: server_uri, found {:?}",
                self.uri
            ))),
        }?;
        // Tokens are only sent with TLS (A97), so they fail an insecure server.
        Ok(self
            .tokens
            .iter()
            .cloned()
            .fold(channel, Channel::call_credentials))
    }
}

impl TlsFiles {
    async fn tls(&self, address: &str) -> Result<ClientTls, Status> {
        let build = || self.build(address);
        self.current.get_or_try_init(build).await.cloned()
    }

    async fn build(&self, address: &str) -> Result<ClientTls, Status> {
        let host = address.rsplit_once(':').map_or(address, |(host, _)| host);
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let mut tls = ClientTls::builder(host).refresh_interval(Duration::ZERO);
        if let Some(path) = &self.spiffe_trust_bundle_map_file {
            tls = tls.spiffe_bundles_file(path);
        } else if let Some(path) = &self.ca_certificate_file {
            tls = tls.ca_file(path);
        }
        match (&self.certificate_file, &self.private_key_file) {
            (Some(certificate), Some(key)) => tls = tls.identity_files(certificate, key),
            (None, None) => {}
            _ => {
                return Err(invalid(
                    "tls channel_creds need both certificate_file and private_key_file",
                ));
            }
        }
        tls.build().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"{
        "xds_servers": [{
            "server_uri": "dns:///control.example:443",
            "channel_creds": [{"type": "google_default"}, {"type": "insecure"}],
            "server_features": ["xds_v3", "ignore_resource_deletion"]
        }],
        "node": {"id": "me", "metadata": {"TEAM": "infra"}, "locality": {"zone": "z1"}},
        "authorities": {
            "other": {"xds_servers": [{"server_uri": "b:1", "channel_creds": [{"type": "insecure"}]}]},
            "same": {"client_listener_resource_name_template": "xdstp://same/L/%s?x=1"}
        },
        "unknown": 1
    }"#;

    fn target(uri: &str) -> Target {
        Target::parse(uri).expect("scheme").expect("target")
    }

    #[test]
    fn reads_servers_node_and_authorities() {
        let doc = XdsBootstrap::from_json(DOC).expect("parses");
        let servers = doc.servers_for("plain").expect("default servers");
        assert_eq!(servers.len(), 1);
        assert!(servers[0].ignore_deletion);
        assert_eq!(doc.node().id().as_bytes(), b"me");
        assert_eq!(doc.node().locality().zone().as_bytes(), b"z1");
        let own = doc.servers_for("xdstp://other/x/y").expect("own servers");
        assert_eq!(own[0].uri, "b:1");
        let shared = doc.servers_for("xdstp://same/x/y").expect("shared servers");
        assert_eq!(shared[0].uri, "dns:///control.example:443");
        assert!(doc.servers_for("xdstp://nobody/x/y").is_err());
    }

    #[test]
    fn names_the_listener_from_the_template() {
        let doc = XdsBootstrap::from_json(DOC).expect("parses");
        let name = |uri| doc.listener_name(&target(uri));
        assert_eq!(name("xds:///svc:80").expect("name"), "svc:80");
        assert_eq!(
            name("xds://other/a b").expect("name"),
            "xdstp://other/envoy.config.listener.v3.Listener/a%20b"
        );
        assert_eq!(
            name("xds://same/svc").expect("name"),
            "xdstp://same/L/svc?x=1"
        );
        assert!(name("xds://nobody/svc").is_err());
    }

    #[test]
    fn splits_targets() {
        assert_eq!(target("xds:svc").authority(), "svc");
        assert_eq!(target("XDS:///a/b/svc:1").authority(), "svc:1");
        assert!(Target::parse("dns:///svc").is_none());
        assert!(Target::parse("host:80").is_none());
        assert!(Target::parse("xds://authority").expect("scheme").is_err());
    }

    #[test]
    fn rejects_documents_it_cannot_use() {
        for doc in [
            "{}",
            "[]",
            r#"{"xds_servers": [{"server_uri": "a:1"}]}"#,
            r#"{"xds_servers": [{"server_uri": "a:1", "channel_creds": [{"type": "alts"}]}]}"#,
            r#"{"xds_servers": [{"server_uri": "a:1", "channel_creds": [{"type": "insecure"}]}],
                "authorities": {"x": {"client_listener_resource_name_template": "xdstp://y/%s"}}}"#,
        ] {
            assert!(XdsBootstrap::from_json(doc).is_err(), "{doc}");
        }
    }
}
