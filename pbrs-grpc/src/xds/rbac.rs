//! Access rules that the control plane sets for a server (A41, A59).
//!
//! A rule that cannot be evaluated rejects the listener or route
//! configuration. Skipping it could let requests in that it meant to stop.

use super::inbound::Prefix;
use super::proto::envoy::config::rbac::v3 as rbac_pb;
use super::proto::envoy::config::route::v3 as route_pb;
use super::proto::envoy::extensions::filters::http::rbac::v3 as filter_pb;
use super::proto::envoy::r#type::matcher::v3 as matcher_pb;
use super::proto::{udpa, xds};
use super::resource::{
    HeaderMatcher, Invalid, TextMatcher, decode, parse_header_matcher, parse_text_matcher, text,
    url_is,
};
use super::router::{header_matches, header_value};
use crate::authz::{
    AuditCondition, AuditEvent, AuditOptions, PeerPrincipals, StdoutAuditLogger, build_logger,
};
use crate::server::Rpc;
use crate::status::Status;
use pbrs::prelude::*;
use pbrs::wkt;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug)]
pub(super) struct Rbac {
    /// Whether a matching policy lets a request in or keeps it out.
    allow: bool,
    policies: BTreeMap<String, Policy>,
    audit: Option<AuditOptions>,
    encoded: Vec<u8>,
}

impl PartialEq for Rbac {
    fn eq(&self, other: &Self) -> bool {
        self.encoded == other.encoded
    }
}

#[derive(Debug)]
struct Policy {
    permission: Rule,
    principal: Rule,
}

#[derive(Debug)]
enum Rule {
    Constant(bool),
    All(Vec<Rule>),
    Any(Vec<Rule>),
    Not(Box<Rule>),
    Header(HeaderMatcher),
    Path(TextMatcher),
    LocalIp(Prefix),
    LocalPort(u32),
    RemoteIp(Prefix),
    /// A TLS client, with this name if there is one.
    Authenticated(Option<TextMatcher>),
}

/// Read the filter's own settings. `None` enforces nothing.
pub(super) fn parse(any: &wkt::Any) -> Result<Option<Arc<Rbac>>, Invalid> {
    parse_filter(&decode(any, "RBAC")?)
}

/// Read the settings that a route or virtual host uses instead.
pub(super) fn parse_override(any: &wkt::Any) -> Result<Option<Arc<Rbac>>, Invalid> {
    let config: filter_pb::RBACPerRoute = decode(any, "RBACPerRoute")?;
    if !config.has_rbac() {
        return Ok(None);
    }
    parse_filter(&config.rbac())
}

fn parse_filter(filter: &filter_pb::RBAC) -> Result<Option<Arc<Rbac>>, Invalid> {
    if filter.has_matcher() {
        return Err("RBAC matcher is not supported".to_owned());
    }
    if !filter.has_rules() {
        return Ok(None);
    }
    let rules = filter.rules();
    let mut policies = BTreeMap::new();
    for (name, policy) in rules.policies().iter() {
        let name = text(name);
        let policy =
            parse_policy(&policy).map_err(|error| format!("RBAC policy {name:?}: {error}"))?;
        policies.insert(name, policy);
    }
    let allow = match rules.action() {
        rbac_pb::r_b_a_c::Action::Allow => true,
        rbac_pb::r_b_a_c::Action::Deny => false,
        // Logging without enforcing is not implemented by gRPC (A41).
        rbac_pb::r_b_a_c::Action::Log => return Ok(None),
        other => return Err(format!("unknown RBAC action {}", other.0)),
    };
    let audit = if rules.has_audit_logging_options() {
        Some(parse_audit(&rules.audit_logging_options())?)
    } else {
        None
    };
    Ok(Some(Arc::new(Rbac {
        allow,
        policies,
        audit,
        encoded: rules.serialize().map_err(|error| error.to_string())?,
    })))
}

fn parse_policy(policy: &rbac_pb::Policy) -> Result<Policy, Invalid> {
    if policy.has_condition() || policy.has_checked_condition() || policy.has_cel_config() {
        return Err("conditions are not supported".to_owned());
    }
    Ok(Policy {
        permission: Rule::Any(permissions(policy.permissions())?),
        principal: Rule::Any(principals(policy.principals())?),
    })
}

/// An empty list would make `All` match everything.
fn not_empty(rules: Vec<Rule>, what: &str) -> Result<Vec<Rule>, Invalid> {
    if rules.is_empty() {
        return Err(format!("a list of {what} is empty"));
    }
    Ok(rules)
}

fn any_rule(value: bool) -> Result<Rule, Invalid> {
    if value {
        Ok(Rule::Constant(true))
    } else {
        Err("any must be true".to_owned())
    }
}

fn permissions(list: pbrs::RepeatedView<'_, rbac_pb::Permission>) -> Result<Vec<Rule>, Invalid> {
    let rules = list.into_iter().map(|rule| permission(&rule));
    not_empty(rules.collect::<Result<_, _>>()?, "permissions")
}

fn permission(rule: &rbac_pb::Permission) -> Result<Rule, Invalid> {
    Ok(if rule.has_and_rules() {
        Rule::All(permissions(rule.and_rules().rules())?)
    } else if rule.has_or_rules() {
        Rule::Any(permissions(rule.or_rules().rules())?)
    } else if rule.has_not_rule() {
        Rule::Not(Box::new(permission(&rule.not_rule())?))
    } else if rule.has_any() {
        any_rule(rule.any())?
    } else if rule.has_header() {
        header(&rule.header())?
    } else if rule.has_url_path() {
        path(&rule.url_path())?
    } else if rule.has_destination_ip() {
        Rule::LocalIp(Prefix::parse(&rule.destination_ip())?)
    } else if rule.has_destination_port() {
        Rule::LocalPort(rule.destination_port())
    } else if rule.has_metadata() {
        // There is no metadata, so only an inverted rule matches (A41).
        Rule::Constant(rule.metadata().invert())
    } else if rule.has_requested_server_name() {
        // gRPC always compares with an empty name (A41).
        Rule::Constant(parse_text_matcher(&rule.requested_server_name())?.matches(""))
    } else {
        return Err("a permission has no supported rule".to_owned());
    })
}

fn principals(list: pbrs::RepeatedView<'_, rbac_pb::Principal>) -> Result<Vec<Rule>, Invalid> {
    let rules = list.into_iter().map(|rule| principal(&rule));
    not_empty(rules.collect::<Result<_, _>>()?, "principals")
}

fn principal(rule: &rbac_pb::Principal) -> Result<Rule, Invalid> {
    Ok(if rule.has_and_ids() {
        Rule::All(principals(rule.and_ids().ids())?)
    } else if rule.has_or_ids() {
        Rule::Any(principals(rule.or_ids().ids())?)
    } else if rule.has_not_id() {
        Rule::Not(Box::new(principal(&rule.not_id())?))
    } else if rule.has_any() {
        any_rule(rule.any())?
    } else if rule.has_authenticated() {
        let rule = rule.authenticated();
        let name = rule.principal_name_opt();
        Rule::Authenticated(name.map(|name| parse_text_matcher(&name)).transpose()?)
    } else if rule.has_direct_remote_ip() {
        Rule::RemoteIp(Prefix::parse(&rule.direct_remote_ip())?)
    } else if rule.has_remote_ip() {
        // No proxy header is read, so all three mean the peer (A41).
        Rule::RemoteIp(Prefix::parse(&rule.remote_ip())?)
    } else if rule.has_source_ip() {
        Rule::RemoteIp(Prefix::parse(&rule.source_ip())?)
    } else if rule.has_header() {
        header(&rule.header())?
    } else if rule.has_url_path() {
        path(&rule.url_path())?
    } else if rule.has_metadata() {
        Rule::Constant(rule.metadata().invert())
    } else {
        return Err("a principal has no supported rule".to_owned());
    })
}

fn path(rule: &matcher_pb::PathMatcher) -> Result<Rule, Invalid> {
    if !rule.has_path() {
        return Err("url_path has no path".to_owned());
    }
    Ok(Rule::Path(parse_text_matcher(&rule.path())?))
}

fn header(rule: &route_pb::HeaderMatcher) -> Result<Rule, Invalid> {
    let mut rule = parse_header_matcher(rule)?;
    // A41 rejects the first two. Binary values have no text form that all
    // implementations agree on, so a rule could miss what it should stop.
    if rule.name == ":scheme" || rule.name.starts_with("grpc-") || rule.name.ends_with("-bin") {
        return Err(format!("rules cannot use the header {:?}", rule.name));
    }
    if rule.name == "host" {
        ":authority".clone_into(&mut rule.name);
    }
    Ok(Rule::Header(rule))
}

fn parse_audit(options: &rbac_pb::r_b_a_c::AuditLoggingOptions) -> Result<AuditOptions, Invalid> {
    use rbac_pb::r_b_a_c::audit_logging_options::AuditCondition as Condition;
    let condition = match options.audit_condition() {
        Condition::None => AuditCondition::None,
        Condition::OnDeny => AuditCondition::OnDeny,
        Condition::OnAllow => AuditCondition::OnAllow,
        Condition::OnDenyAndAllow => AuditCondition::OnDenyAndAllow,
        other => return Err(format!("unknown audit condition {}", other.0)),
    };
    let mut loggers = Vec::new();
    for config in options.logger_configs() {
        let any = config.audit_logger().typed_config();
        let (name, settings) = if url_is(
            &any,
            "envoy.extensions.rbac.audit_loggers.stream.v3.StdoutAuditLog",
        ) {
            (StdoutAuditLogger::TYPE.to_owned(), Value::Null)
        } else if url_is(&any, "xds.type.v3.TypedStruct") {
            let config: xds::r#type::v3::TypedStruct = decode(&any, "TypedStruct")?;
            custom_logger(config.type_url(), &config.value())?
        } else if url_is(&any, "udpa.type.v1.TypedStruct") {
            let config: udpa::r#type::v1::TypedStruct = decode(&any, "TypedStruct")?;
            custom_logger(config.type_url(), &config.value())?
        } else {
            (text(any.type_url()), Value::Null)
        };
        match build_logger(&name, &settings) {
            Ok(logger) => loggers.push(Arc::from(logger)),
            Err(_) if config.is_optional() => {}
            Err(error) => return Err(format!("audit logger {name:?}: {error}")),
        }
    }
    Ok(AuditOptions::new(condition, loggers))
}

/// Loggers are registered under the last part of the type URL.
fn custom_logger(url: &pbrs::ProtoStr, config: &wkt::Struct) -> Result<(String, Value), Invalid> {
    let url = text(url);
    let name = url.rsplit('/').next().unwrap_or_default().to_owned();
    let settings = config
        .to_json()
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
        .map_err(|error| format!("audit logger {name:?} has bad settings: {error}"))?;
    Ok((name, settings))
}

/// A header as RBAC sees it (A41).
pub(super) fn header_of<'a>(rpc: &'a Rpc, name: &str) -> Option<Cow<'a, str>> {
    match name {
        ":authority" => rpc.authority().map(Cow::Borrowed),
        ":path" => Some(Cow::Borrowed(rpc.path())),
        ":method" => Some(Cow::Borrowed("POST")),
        "te" => None,
        _ => header_value(rpc.metadata(), name),
    }
}

impl Rule {
    fn matches(&self, rpc: &Rpc, peer: &PeerPrincipals) -> bool {
        match self {
            Self::Constant(verdict) => *verdict,
            Self::All(rules) => rules.iter().all(|rule| rule.matches(rpc, peer)),
            Self::Any(rules) => rules.iter().any(|rule| rule.matches(rpc, peer)),
            Self::Not(rule) => !rule.matches(rpc, peer),
            Self::Header(rule) => header_matches(rule, header_of(rpc, &rule.name)),
            Self::Path(rule) => rule.matches(rpc.path()),
            Self::LocalIp(range) => rpc
                .local_addr()
                .is_some_and(|address| range.contains(address.ip().to_canonical())),
            Self::LocalPort(port) => rpc
                .local_addr()
                .is_some_and(|address| u32::from(address.port()) == *port),
            Self::RemoteIp(range) => rpc
                .remote_addr()
                .is_some_and(|address| range.contains(address.ip().to_canonical())),
            Self::Authenticated(name) => {
                let Some(name) = name else {
                    return peer.is_tls;
                };
                let names = peer.identities();
                peer.is_tls
                    && if names.is_empty() {
                        name.matches("")
                    } else {
                        names.into_iter().any(|candidate| name.matches(candidate))
                    }
            }
        }
    }
}

impl Rbac {
    /// `filter` is the name of the filter instance, for audit logs.
    pub(super) fn check(
        &self,
        filter: &str,
        rpc: &Rpc,
        peer: &PeerPrincipals,
    ) -> Result<(), Status> {
        let hit = self
            .policies
            .iter()
            .find(|(_, policy)| {
                policy.permission.matches(rpc, peer) && policy.principal.matches(rpc, peer)
            })
            .map(|(name, _)| name);
        let authorized = hit.is_some() == self.allow;
        if let Some(audit) = &self.audit {
            audit.audit(&AuditEvent {
                rpc_method: rpc.path().to_owned(),
                principal: peer.identities().first().copied().unwrap_or("").to_owned(),
                policy_name: filter.to_owned(),
                matched_rule: hit.cloned().unwrap_or_default(),
                authorized,
            });
        }
        match hit {
            _ if authorized => Ok(()),
            Some(policy) => Err(Status::permission_denied(format!(
                "the request matches the xDS deny policy {policy:?}"
            ))),
            None => Err(Status::permission_denied(
                "no xDS policy allows the request",
            )),
        }
    }
}
