//! Stateful session affinity (A55, A60).
//!
//! The control plane names a cookie. The client reads it to send a session's
//! requests to the backend that the session started on, and tells the caller
//! in `set-cookie` which backend that is.

use super::lrs::Lock;
use super::proto::envoy::extensions::filters::http::stateful_session::v3 as session_pb;
use super::proto::envoy::extensions::http::stateful_session::cookie::v3 as cookie_pb;
use super::resource::{Invalid, decode, duration, text, url_is};
use crate::ResponseParts;
use crate::interceptor::ResponseInterceptor;
use crate::metadata::Metadata;
use crate::resolver::ResolvedAddress;
use crate::status::Status;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http::HeaderValue;
use pbrs::wkt;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const FILTER: &str = "envoy.extensions.filters.http.stateful_session.v3.StatefulSession";
const OVERRIDE: &str = "envoy.extensions.filters.http.stateful_session.v3.StatefulSessionPerRoute";
const COOKIE: &str = "envoy.extensions.http.stateful_session.cookie.v3.CookieBasedSessionState";

/// The cookie that carries a session.
#[derive(Debug, PartialEq)]
pub(super) struct Session {
    name: String,
    /// Empty for every path.
    path: String,
    /// Zero for a cookie that lasts as long as the caller's own session.
    max_age: u64,
}

/// Whether `any` configures the filter in a listener.
pub(super) fn is_filter(any: &wkt::Any) -> bool {
    url_is(any, FILTER)
}

/// Whether `any` replaces the filter's settings for some requests.
pub(super) fn is_override(any: &wkt::Any) -> bool {
    url_is(any, OVERRIDE)
}

/// `None` keeps no sessions.
pub(super) fn parse(any: &wkt::Any) -> Result<Option<Arc<Session>>, Invalid> {
    parse_filter(&decode(any, "StatefulSession")?)
}

pub(super) fn parse_override(any: &wkt::Any) -> Result<Option<Arc<Session>>, Invalid> {
    let route: session_pb::StatefulSessionPerRoute = decode(any, "StatefulSessionPerRoute")?;
    if route.disabled() || !route.has_stateful_session() {
        return Ok(None);
    }
    parse_filter(&route.stateful_session().to_owned())
}

fn parse_filter(filter: &session_pb::StatefulSession) -> Result<Option<Arc<Session>>, Invalid> {
    if !filter.has_session_state() {
        return Ok(None);
    }
    let config = filter.session_state().typed_config();
    if !url_is(&config, COOKIE) {
        return Err(format!(
            "session_state has unsupported type {:?}",
            text(config.type_url())
        ));
    }
    let state: cookie_pb::CookieBasedSessionState = decode(&config, "CookieBasedSessionState")?;
    if !state.has_cookie() {
        return Err("CookieBasedSessionState has no cookie".to_owned());
    }
    let cookie = state.cookie();
    let name = text(cookie.name());
    let path = text(cookie.path());
    if name.is_empty() {
        return Err("the session cookie has no name".to_owned());
    }
    // These would end up in a header of every response.
    let plain = |value: &str| HeaderValue::from_str(value).is_ok() && !value.contains(';');
    if !plain(&name) || name.contains('=') || !plain(&path) {
        return Err("the session cookie has a bad name or path".to_owned());
    }
    let max_age = cookie
        .ttl_opt()
        .map(|ttl| duration(&ttl, "session cookie ttl"))
        .transpose()?
        .map_or(0, |ttl| ttl.as_secs());
    Ok(Some(Arc::new(Session {
        name,
        path,
        max_age,
    })))
}

impl Session {
    /// RFC 6265, section 5.1.4.
    pub(super) fn covers(&self, path: &str) -> bool {
        path.strip_prefix(self.path.as_str()).is_some_and(|rest| {
            self.path.is_empty()
                || self.path.ends_with('/')
                || rest.is_empty()
                || rest.starts_with('/')
        })
    }

    /// The backend addresses and the cluster in the request's cookie. Both
    /// are empty for a new session.
    fn read(&self, metadata: &Metadata) -> (String, String) {
        let cookie = metadata
            .get_all("cookie")
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(name, _)| *name == self.name)
            .and_then(|(_, value)| crate::metadata::decode_base64(value))
            .and_then(|value| String::from_utf8(value).ok())
            .unwrap_or_default();
        match cookie.split_once(';') {
            Some((addresses, cluster)) => (addresses.to_owned(), cluster.to_owned()),
            None => (cookie, String::new()),
        }
    }

    fn write(&self, addresses: &str, cluster: &str) -> String {
        let value = STANDARD.encode(format!("{addresses};{cluster}"));
        let mut out = format!("{}={value}; HttpOnly", self.name);
        if !self.path.is_empty() {
            out.push_str("; Path=");
            out.push_str(&self.path);
        }
        if self.max_age > 0 {
            out.push_str("; Max-Age=");
            out.push_str(&self.max_age.to_string());
        }
        out
    }
}

/// The session of one RPC: the backend it asked for and the one it got.
pub(crate) struct Affinity {
    session: Arc<Session>,
    /// What the request's cookie said.
    asked: (String, String),
    /// `asked`, for load balancers.
    hosts: Vec<ResolvedAddress>,
    /// The cluster the RPC goes to.
    cluster: String,
    /// The addresses of the backend the latest attempt went to.
    used: Lock<Option<Arc<str>>>,
    /// The session's backend could not be reached.
    lost: AtomicBool,
}

impl fmt::Debug for Affinity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Affinity")
            .field("hosts", &self.hosts)
            .field("cluster", &self.cluster)
            .finish_non_exhaustive()
    }
}

impl Affinity {
    /// Read the session of a request. `cluster` is empty until
    /// [`Self::settle`].
    pub(super) fn new(session: Arc<Session>, metadata: &Metadata) -> Self {
        let asked = session.read(metadata);
        let hosts = asked
            .0
            .split(',')
            .filter_map(|address| address.parse().ok().map(ResolvedAddress::Tcp))
            .collect();
        Self {
            session,
            asked,
            hosts,
            cluster: String::new(),
            used: Lock::default(),
            lost: AtomicBool::new(false),
        }
    }

    /// The cluster the session started in, or empty.
    pub(super) fn wanted_cluster(&self) -> &str {
        &self.asked.1
    }

    /// Fix the cluster the RPC goes to.
    pub(super) fn settle(mut self, cluster: &str) -> Arc<Self> {
        cluster.clone_into(&mut self.cluster);
        Arc::new(self)
    }

    /// The backend to prefer, by any of its addresses.
    pub(crate) fn hosts(&self) -> &[ResolvedAddress] {
        if self.lost.load(Ordering::Relaxed) {
            &[]
        } else {
            &self.hosts
        }
    }

    /// Stop asking for the session's backend.
    pub(crate) fn give_up(&self) {
        self.lost.store(true, Ordering::Relaxed);
    }

    /// An attempt goes to the backend with these addresses.
    pub(crate) fn picked(&self, addresses: Arc<str>) {
        self.used.with(|used| *used = Some(addresses));
    }

    /// The `set-cookie` value, unless the caller's cookie is right already.
    pub(crate) fn cookie(&self) -> Option<HeaderValue> {
        let used = self.used.with(|used| used.clone())?;
        let (addresses, cluster) = &self.asked;
        if **addresses == *used && *cluster == self.cluster {
            return None;
        }
        HeaderValue::from_str(&self.session.write(&used, &self.cluster)).ok()
    }

    /// Add the cookie to what the caller receives.
    pub(super) fn tag(&self, metadata: &mut Metadata) {
        if let Some(cookie) = self.cookie() {
            if let Ok(cookie) = cookie.to_str() {
                // The name and the characters are valid.
                metadata.insert("set-cookie", cookie).ok();
            }
        }
    }
}

/// Tags the response before the application's own interceptors see it.
pub(super) struct Tag(pub(super) Arc<Affinity>);

impl ResponseInterceptor for Tag {
    fn intercept(&self, parts: &mut ResponseParts) -> Result<(), Status> {
        self.0.tag(parts.metadata_mut());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(path: &str, max_age: u64) -> Arc<Session> {
        Arc::new(Session {
            name: "sid".to_owned(),
            path: path.to_owned(),
            max_age,
        })
    }

    #[test]
    fn a_cookie_covers_its_path_and_below() {
        for (cookie, path, covered) in [
            ("", "/a.B/C", true),
            ("/", "/a.B/C", true),
            ("/a.B", "/a.B/C", true),
            ("/a.B/", "/a.B/C", true),
            ("/a.B/C", "/a.B/C", true),
            ("/a.B/C", "/a.B/Cd", false),
            ("/a", "/a.B/C", false),
            ("/x", "/a.B/C", false),
        ] {
            assert_eq!(session(cookie, 0).covers(path), covered, "{cookie} {path}");
        }
    }

    #[test]
    fn a_cookie_round_trips() {
        let session = session("/p", 60);
        let written = session.write("10.0.0.1:80,[::1]:80", "blue");
        let encoded = STANDARD.encode("10.0.0.1:80,[::1]:80;blue");
        assert_eq!(
            written,
            format!("sid={encoded}; HttpOnly; Path=/p; Max-Age=60")
        );
        let mut metadata = Metadata::new();
        metadata.insert("cookie", "other=1").expect("cookie");
        metadata
            .insert("cookie", format!("a=b; sid={encoded}; sid=second"))
            .expect("cookie");
        let affinity = Affinity::new(Arc::clone(&session), &metadata);
        assert_eq!(affinity.hosts().len(), 2);
        assert_eq!(affinity.wanted_cluster(), "blue");

        // The same backend and cluster need no new cookie.
        let affinity = affinity.settle("blue");
        assert_eq!(affinity.cookie(), None);
        affinity.picked("10.0.0.1:80,[::1]:80".into());
        assert_eq!(affinity.cookie(), None);
        affinity.picked("10.0.0.2:80".into());
        assert!(affinity.cookie().is_some());
        affinity.give_up();
        assert!(affinity.hosts().is_empty());
    }

    #[test]
    fn a_broken_cookie_starts_a_new_session() {
        for cookie in ["", "sid", "sid=", "sid=%%%", "sid=/w==", "xsid=MQ=="] {
            let mut metadata = Metadata::new();
            metadata.insert("cookie", cookie).expect("cookie");
            let affinity = Affinity::new(session("", 0), &metadata);
            assert!(affinity.hosts().is_empty(), "{cookie}");
            assert_eq!(affinity.wanted_cluster(), "");
        }
    }
}
