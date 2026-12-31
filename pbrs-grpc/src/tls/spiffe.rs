//! SPIFFE trust bundle maps (A87).

use super::{roots_from_certs, subject_alternative_names};
use crate::status::Status;
use base64::Engine as _;
use rustls::RootCertStore;
use rustls::pki_types::CertificateDer;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Tag of a URI in a list of subject alternative names.
const URI: u8 = 0x86;

/// Trusted certificates for each SPIFFE trust domain
/// ([A87](https://github.com/grpc/proposal/blob/master/A87-mtls-spiffe-support.md)).
///
/// A peer's certificate must name exactly one SPIFFE ID, and its chain must
/// end at a certificate of that ID's trust domain. A certificate from one
/// domain can therefore never vouch for a peer in another.
///
/// Use it with [`ClientTls::builder`](crate::ClientTls::builder) and
/// [`ServerTls::builder`](crate::ServerTls::builder). An empty map is valid
/// and accepts nobody.
///
/// ```
/// # use pbrs_grpc::SpiffeBundleMap;
/// let map = SpiffeBundleMap::from_json(br#"{"trust_domains": {}}"#)?;
/// assert_eq!(map.trust_domains().count(), 0);
/// # Ok::<_, pbrs_grpc::Status>(())
/// ```
#[derive(Clone)]
pub struct SpiffeBundleMap {
    domains: Arc<BTreeMap<String, RootCertStore>>,
}

impl fmt::Debug for SpiffeBundleMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sizes = self.domains.iter().map(|(name, roots)| (name, roots.len()));
        f.debug_map().entries(sizes).finish()
    }
}

impl SpiffeBundleMap {
    /// Parse a map of the form
    /// `{"trust_domains": {"example.org": {"keys": [...]}}}`, where each value
    /// is a SPIFFE trust bundle.
    ///
    /// One invalid entry rejects the whole map. Keys for JWT-SVIDs are valid
    /// and unused.
    pub fn from_json(json: &[u8]) -> Result<Self, Status> {
        let document: Value = serde_json::from_slice(json).map_err(invalid)?;
        let bundles = document
            .get("trust_domains")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("no trust_domains object"))?;
        let domains = bundles
            .iter()
            .map(|(name, bundle)| {
                if !is_trust_domain(name) {
                    return Err(invalid(format_args!("{name:?} is not a trust domain")));
                }
                let roots = parse_bundle(bundle)
                    .map_err(|error| invalid(format_args!("trust domain {name:?}: {error}")))?;
                Ok((name.clone(), roots))
            })
            .collect::<Result<_, Status>>()?;
        Ok(Self {
            domains: Arc::new(domains),
        })
    }

    /// Names of the trust domains in this map, in order.
    pub fn trust_domains(&self) -> impl Iterator<Item = &str> + '_ {
        self.domains.keys().map(String::as_str)
    }

    pub(super) fn roots(&self, trust_domain: &str) -> Option<&RootCertStore> {
        self.domains.get(trust_domain)
    }
}

fn invalid(error: impl fmt::Display) -> Status {
    Status::invalid_argument(format!("SPIFFE trust bundle map: {error}"))
}

fn parse_bundle(bundle: &Value) -> Result<RootCertStore, String> {
    match bundle.get("spiffe_sequence") {
        None => {}
        Some(sequence) if sequence.is_u64() => {}
        Some(_) => return Err("spiffe_sequence is not a number".to_owned()),
    }
    let keys = bundle
        .get("keys")
        .and_then(Value::as_array)
        .ok_or("no keys array")?;
    let mut certificates = Vec::new();
    for (index, key) in keys.iter().enumerate() {
        let bad = |what: &str| format!("key {index} {what}");
        let text = |name| key.get(name).and_then(Value::as_str);
        if !matches!(text("kty"), Some("RSA" | "EC" | "OKP")) {
            return Err(bad("has no supported kty"));
        }
        match text("use") {
            Some("x509-svid") => {}
            Some("jwt-svid") => continue,
            _ => return Err(bad("has no supported use")),
        }
        let Some([certificate]) = key.get("x5c").and_then(Value::as_array).map(Vec::as_slice)
        else {
            return Err(bad("needs one x5c certificate"));
        };
        let certificate = certificate
            .as_str()
            .and_then(|text| base64::engine::general_purpose::STANDARD.decode(text).ok())
            .ok_or_else(|| bad("has an x5c that is not base64"))?;
        certificates.push(CertificateDer::from(certificate));
    }
    if certificates.is_empty() {
        // Valid, and accepts nobody in this domain.
        return Ok(RootCertStore::empty());
    }
    roots_from_certs(certificates).map_err(|status| status.message().to_owned())
}

/// The SPIFFE ID in a certificate. It must be the only URI, because a second
/// one would leave open which of them the issuer vouched for.
pub(super) fn id_of(leaf: &[u8]) -> Option<SpiffeUri<'_>> {
    let mut uris = subject_alternative_names(leaf)
        .into_iter()
        .filter(|(kind, _)| *kind == URI);
    match (uris.next(), uris.next()) {
        (Some((_, uri)), None) => SpiffeUri::parse(std::str::from_utf8(uri).ok()?),
        _ => None,
    }
}

/// A valid SPIFFE ID.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SpiffeUri<'a> {
    pub(super) id: &'a str,
    pub(super) trust_domain: &'a str,
}

impl<'a> SpiffeUri<'a> {
    /// The rules are those of the SPIFFE ID standard, sections 2.1 to 2.3.
    pub(super) fn parse(id: &'a str) -> Option<Self> {
        let rest = id.strip_prefix("spiffe://")?;
        let (trust_domain, path) = match rest.split_once('/') {
            None => (rest, None),
            Some((domain, path)) => (domain, Some(path)),
        };
        let segment = |segment: &str| {
            !matches!(segment, "" | "." | "..")
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
        };
        let valid = id.len() <= 2048
            && is_trust_domain(trust_domain)
            && path.is_none_or(|path| path.split('/').all(segment));
        valid.then_some(Self { id, trust_domain })
    }
}

fn is_trust_domain(name: &str) -> bool {
    (1..=255).contains(&name.len())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
}

#[cfg(test)]
mod tests {
    use super::{SpiffeBundleMap, SpiffeUri};
    use crate::Code;
    use serde_json::{Value, json};

    const CA: &str = include_str!("../../tests/tls_data/workload/ca-a.crt");

    fn der() -> String {
        CA.lines().filter(|line| !line.starts_with('-')).collect()
    }

    fn parse(bundle: &Value) -> Result<SpiffeBundleMap, crate::Status> {
        let map = json!({"trust_domains": {"a.example": bundle}, "comment": "ignored"});
        SpiffeBundleMap::from_json(map.to_string().as_bytes())
    }

    #[test]
    fn reads_the_keys_for_x509() {
        let key = json!({"kty": "EC", "use": "x509-svid", "x5c": [der()], "x": "ignored"});
        let jwt = json!({"kty": "RSA", "use": "jwt-svid", "kid": "k", "n": "", "e": ""});
        let map = parse(&json!({"keys": [key, jwt, key], "spiffe_sequence": 7})).expect("valid");
        assert_eq!(map.roots("a.example").expect("domain").len(), 2);
        assert!(map.roots("b.example").is_none());
        assert_eq!(map.trust_domains().collect::<Vec<_>>(), ["a.example"]);
        let none = parse(&json!({"keys": []})).expect("valid");
        assert!(none.roots("a.example").expect("domain").is_empty());
    }

    #[test]
    fn one_bad_entry_rejects_the_map() {
        let bad = |change: fn(&mut Value)| {
            let good = json!({"kty": "EC", "use": "x509-svid", "x5c": [der()]});
            let mut key = good.clone();
            change(&mut key);
            json!({"keys": [good, key]})
        };
        let cases = [
            ("no keys", json!({})),
            ("keys", json!({"keys": {}})),
            ("bundle", json!([])),
            ("sequence", json!({"keys": [], "spiffe_sequence": "1"})),
            ("negative", json!({"keys": [], "spiffe_sequence": -1})),
            ("no use", bad(|key| key["use"] = Value::Null)),
            ("other use", bad(|key| key["use"] = json!("sig"))),
            ("no kty", bad(|key| key["kty"] = Value::Null)),
            ("other kty", bad(|key| key["kty"] = json!("oct"))),
            ("no x5c", bad(|key| key["x5c"] = Value::Null)),
            ("empty x5c", bad(|key| key["x5c"] = json!([]))),
            ("two in x5c", bad(|key| key["x5c"] = json!([der(), der()]))),
            ("not base64", bad(|key| key["x5c"] = json!(["*"]))),
            ("not a certificate", bad(|key| key["x5c"] = json!(["AAAA"]))),
        ];
        for (case, bundle) in cases {
            let error = parse(&bundle).expect_err(case);
            assert_eq!(error.code(), Code::InvalidArgument, "{case}: {error}");
        }
    }

    #[test]
    fn ids_follow_the_standard() {
        for (id, domain) in [
            ("spiffe://a.example", "a.example"),
            ("spiffe://a_b-1.example/ns/Prod/x.y_z-1", "a_b-1.example"),
        ] {
            assert_eq!(SpiffeUri::parse(id).expect(id).trust_domain, domain);
        }
        let long = format!("spiffe://{}", "a".repeat(256));
        for id in [
            "",
            "a.example",
            "https://a.example/x",
            "spiffe:/a.example",
            "SPIFFE://a.example/x",
            "spiffe://",
            "spiffe:///x",
            "spiffe://A.example/x",
            "spiffe://a.example:80/x",
            "spiffe://user@a.example/x",
            "spiffe://a.example/",
            "spiffe://a.example/x/",
            "spiffe://a.example//x",
            "spiffe://a.example/../x",
            "spiffe://a.example/./x",
            "spiffe://a.example/%41",
            "spiffe://a.example/x?y",
            "spiffe://a.example/x#y",
            &long,
        ] {
            assert_eq!(SpiffeUri::parse(id), None, "{id}");
        }
    }
}
