//! Server listeners: which filter chain a connection gets (A36).

use super::proto::envoy::config::core::v3 as core_pb;
use super::proto::envoy::config::listener::v3 as listener_pb;
use super::resource::{Invalid, Manager, RouteSource, Side, parse_manager, text};
use super::security::{self, ServerSecurity};
use listener_pb::filter_chain_match::ConnectionSourceType;
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

#[derive(Debug)]
pub(super) struct Inbound {
    pub(super) address: SocketAddr,
    pub(super) chains: Vec<Chain>,
    rules: Vec<Match>,
    /// Takes connections that no rule matches.
    fallback: Option<usize>,
    /// The encoded resource. An unchanged one leaves connections alone.
    encoded: Vec<u8>,
}

impl PartialEq for Inbound {
    fn eq(&self, other: &Self) -> bool {
        self.encoded == other.encoded
    }
}

#[derive(Debug)]
pub(super) struct Chain {
    pub(super) routes: RouteSource,
    /// HTTP filters in order, by instance name.
    pub(super) filters: Vec<(String, super::resource::Filter)>,
    /// `None` leaves the transport to the application.
    pub(super) security: Option<Arc<ServerSecurity>>,
}

/// One combination of match criteria. A chain has one for each combination of
/// the prefixes and ports it lists.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Match {
    destination: Option<Prefix>,
    source_kind: SourceKind,
    source: Option<Prefix>,
    source_port: Option<u16>,
    chain: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SourceKind {
    Any,
    SameHost,
    External,
}

/// A range of IP addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Prefix {
    network: IpAddr,
    bits: u32,
}

/// The address as a left-aligned number.
fn aligned(address: IpAddr) -> u128 {
    match address {
        IpAddr::V4(address) => u128::from(address.to_bits()) << 96,
        IpAddr::V6(address) => address.to_bits(),
    }
}

/// The leading `bits` bits of an aligned address.
fn leading(address: u128, bits: u32) -> u128 {
    address & u128::MAX.checked_shl(128 - bits).unwrap_or(0)
}

impl Prefix {
    pub(super) fn parse(range: &core_pb::CidrRange) -> Result<Self, Invalid> {
        let address = text(range.address_prefix());
        let network = address
            .parse::<IpAddr>()
            .map_err(|_| format!("{address:?} is not an IP address"))?
            .to_canonical();
        let bits = range.prefix_len().value();
        if bits > if network.is_ipv4() { 32 } else { 128 } {
            return Err(format!("prefix length {bits} is too long for {address}"));
        }
        Ok(Self { network, bits }.masked())
    }

    fn masked(self) -> Self {
        let bits = leading(aligned(self.network), self.bits);
        let network = match self.network {
            IpAddr::V4(_) => IpAddr::V4(u32::try_from(bits >> 96).unwrap_or(0).into()),
            IpAddr::V6(_) => IpAddr::V6(bits.into()),
        };
        Self { network, ..self }
    }

    /// `address` must be canonical: not an IPv4 address in IPv6 form.
    pub(super) fn contains(&self, address: IpAddr) -> bool {
        self.network.is_ipv4() == address.is_ipv4()
            && leading(aligned(address), self.bits) == aligned(self.network)
    }
}

pub(super) fn parse(listener: &listener_pb::Listener, encoded: &[u8]) -> Result<Inbound, Invalid> {
    for (set, name) in [
        (!listener.listener_filters().is_empty(), "listener_filters"),
        (listener.use_original_dst().value(), "use_original_dst"),
        (listener.has_filter_chain_matcher(), "filter_chain_matcher"),
        (listener.has_fcds_config(), "fcds_config"),
    ] {
        if set {
            return Err(format!("{name} is not supported"));
        }
    }
    let address = listener.address().socket_address();
    if address.protocol() != core_pb::socket_address::Protocol::Tcp {
        return Err("the listener address must use TCP".to_owned());
    }
    let ip = text(address.address());
    let address = SocketAddr::new(
        ip.parse()
            .map_err(|_| format!("the listener address {ip:?} is not an IP address"))?,
        u16::try_from(address.port_value())
            .map_err(|_| format!("port {} is out of range", address.port_value()))?,
    );

    let mut chains = Vec::new();
    let mut rules = Vec::new();
    // Destinations with a chain that names the raw_buffer transport.
    let mut raw = HashSet::new();
    let mut found = Vec::new();
    for chain in listener.filter_chains() {
        let rule = chain.filter_chain_match();
        // This server cannot tell whether these criteria hold, so a chain
        // that has any of them never matches.
        if rule.has_destination_port()
            || !rule.server_names().is_empty()
            || !rule.application_protocols().is_empty()
            || !rule.direct_source_prefix_ranges().is_empty()
            || !rule.address_suffix().as_bytes().is_empty()
            || rule.has_suffix_len()
        {
            continue;
        }
        let explicit = match rule.transport_protocol().as_bytes() {
            b"" => false,
            b"raw_buffer" => true,
            _ => continue,
        };
        for destination in prefixes(rule.prefix_ranges())? {
            if explicit {
                raw.insert(destination);
            }
            for source in prefixes(rule.source_prefix_ranges())? {
                let ports: Vec<_> = rule.source_ports().into_iter().collect();
                let ports = if ports.is_empty() {
                    vec![None]
                } else {
                    let port = |port| match u16::try_from(port) {
                        Ok(port) if port > 0 => Ok(Some(port)),
                        _ => Err(format!("source port {port} is out of range")),
                    };
                    ports.into_iter().map(port).collect::<Result<_, _>>()?
                };
                for source_port in ports {
                    found.push((
                        explicit,
                        Match {
                            destination,
                            source_kind: match rule.source_type() {
                                ConnectionSourceType::Any => SourceKind::Any,
                                ConnectionSourceType::SameIpOrLoopback => SourceKind::SameHost,
                                ConnectionSourceType::External => SourceKind::External,
                                other => return Err(format!("unknown source_type {}", other.0)),
                            },
                            source,
                            source_port,
                            chain: chains.len(),
                        },
                    ));
                }
            }
        }
        chains.push(parse_chain(&chain)?);
    }
    let mut seen = HashSet::new();
    for (explicit, rule) in found {
        // An explicit raw_buffer is the more specific match.
        if !explicit && raw.contains(&rule.destination) {
            continue;
        }
        if !seen.insert(Match {
            chain: 0,
            ..rule.clone()
        }) {
            return Err("two filter chains have the same match criteria".to_owned());
        }
        rules.push(rule);
    }
    let fallback = if listener.has_default_filter_chain() {
        chains.push(parse_chain(&listener.default_filter_chain())?);
        Some(chains.len() - 1)
    } else {
        None
    };
    if rules.is_empty() && fallback.is_none() {
        return Err("the listener has no filter chain that this server supports".to_owned());
    }
    Ok(Inbound {
        address,
        chains,
        rules,
        fallback,
        encoded: encoded.to_vec(),
    })
}

/// No prefixes at all is a criterion of its own, the least specific one.
fn prefixes(
    ranges: pbrs::RepeatedView<'_, core_pb::CidrRange>,
) -> Result<Vec<Option<Prefix>>, Invalid> {
    if ranges.is_empty() {
        return Ok(vec![None]);
    }
    let mut out = Vec::new();
    for range in ranges {
        let prefix = Some(Prefix::parse(&range)?);
        if !out.contains(&prefix) {
            out.push(prefix);
        }
    }
    Ok(out)
}

fn parse_chain(chain: &listener_pb::FilterChain) -> Result<Chain, Invalid> {
    let name = text(chain.name());
    let context = |error: Invalid| format!("filter chain {name:?}: {error}");
    let mut names = HashSet::new();
    let mut manager: Option<Manager> = None;
    for filter in chain.filters() {
        let filter_name = text(filter.name());
        if filter_name.is_empty() {
            return Err(context("network filter has no name".to_owned()));
        }
        if !filter.has_typed_config() {
            return Err(context(format!("filter {filter_name:?} has no config")));
        }
        // Filters after the first are never reached, but must be valid.
        let parsed = parse_manager(&filter.typed_config(), Side::Server).map_err(context)?;
        manager.get_or_insert(parsed);
        if !names.insert(filter_name) {
            return Err(context("duplicate network filter name".to_owned()));
        }
    }
    let manager = manager.ok_or_else(|| context("no HttpConnectionManager".to_owned()))?;
    let security = if chain.has_transport_socket() {
        security::parse_server(&chain.transport_socket())
            .map_err(context)
            .map(|security| Some(Arc::new(security)))?
    } else {
        None
    };
    Ok(Chain {
        routes: manager.routes,
        filters: manager.filters,
        security,
    })
}

impl Inbound {
    /// The index of the chain for a connection. `None` means to close it.
    pub(super) fn select(&self, local: SocketAddr, remote: SocketAddr) -> Option<usize> {
        let destination = local.ip().to_canonical();
        let source = remote.ip().to_canonical();
        let mut rules: Vec<&Match> = self.rules.iter().collect();
        // Each step keeps the most specific matches and drops the others. A
        // connection to a listener with one address has nothing to compare.
        if self.address.ip().is_unspecified() {
            keep_longest(&mut rules, destination, |rule| rule.destination);
        }
        let kind = if source == destination || source.is_loopback() {
            SourceKind::SameHost
        } else {
            SourceKind::External
        };
        keep_exact(&mut rules, |rule| match rule.source_kind {
            SourceKind::Any => None,
            other => Some(other == kind),
        });
        keep_longest(&mut rules, source, |rule| rule.source);
        keep_exact(&mut rules, |rule| {
            rule.source_port.map(|port| port == remote.port())
        });
        match rules.as_slice() {
            [] => self.fallback,
            [rule] => Some(rule.chain),
            // Several destinations can remain when they were not compared.
            _ => None,
        }
    }
}

fn keep_longest(
    rules: &mut Vec<&Match>,
    address: IpAddr,
    prefix: impl Fn(&Match) -> Option<Prefix>,
) {
    rules.retain(|rule| prefix(rule).is_none_or(|prefix| prefix.contains(address)));
    let length = |rule: &Match| prefix(rule).map(|prefix| prefix.bits);
    let longest = rules.iter().map(|rule| length(rule)).max().flatten();
    rules.retain(|rule| length(rule) == longest);
}

/// `verdict` is `None` for a rule that accepts anything. Such rules apply
/// only when no specific one does.
fn keep_exact(rules: &mut Vec<&Match>, verdict: impl Fn(&Match) -> Option<bool>) {
    rules.retain(|rule| verdict(rule) != Some(false));
    if rules.iter().any(|rule| verdict(rule).is_some()) {
        rules.retain(|rule| verdict(rule).is_some());
    }
}
