//! Per-call credentials: metadata that is fetched, cached and refreshed
//! before a call opens its stream.
//!
//! Attach them with [`Channel::call_credentials`](crate::Channel::call_credentials).
//! They run after client interceptors, once per RPC, and count against the
//! call's deadline. A failure ends the call. It is never sent without its
//! credentials.

use crate::metadata::Metadata;
use crate::short_lock::Mutex;
use crate::status::{Code, Status};
use base64::Engine as _;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::watch;
use tokio::time::Instant;

/// The future a [`CallCredentials`] returns.
pub type CredentialsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Metadata, Status>> + Send + 'a>>;

/// Supplies metadata, such as an `authorization` token, for each call.
///
/// Use [`BearerCredentials`] for tokens that expire. Implement this trait when
/// the metadata depends on the call or is not a bearer token.
///
/// ```
/// use pbrs_grpc::{CallContext, CallCredentials, CredentialsFuture, Metadata};
///
/// struct Tenant(String);
///
/// impl CallCredentials for Tenant {
///     fn metadata<'a>(&'a self, call: &'a CallContext<'a>) -> CredentialsFuture<'a> {
///         Box::pin(async move {
///             let mut metadata = Metadata::new();
///             metadata.set("x-tenant", format!("{}@{}", self.0, call.authority()))?;
///             Ok(metadata)
///         })
///     }
/// }
/// ```
pub trait CallCredentials: Send + Sync + 'static {
    /// Metadata to add to this call. It replaces entries with the same key.
    ///
    /// The future is dropped when the call is cancelled or its deadline
    /// passes. Share slow work between calls, as [`BearerCredentials`] does.
    fn metadata<'a>(&'a self, call: &'a CallContext<'a>) -> CredentialsFuture<'a>;

    /// Whether a call over a connection without TLS must fail. The default
    /// is `true`, so a token cannot leak in plaintext.
    fn requires_transport_security(&self) -> bool {
        true
    }
}

/// The call that credentials are for.
#[derive(Clone, Copy, Debug)]
pub struct CallContext<'a> {
    authority: &'a str,
    path: &'a str,
}

impl<'a> CallContext<'a> {
    /// The `:authority` of the call.
    #[must_use]
    pub fn authority(&self) -> &'a str {
        self.authority
    }

    /// The method, as `/package.Service/Method`.
    #[must_use]
    pub fn path(&self) -> &'a str {
        self.path
    }

    /// `https://authority/package.Service`, the audience that a self-signed
    /// JWT names. The default port is left out.
    #[must_use]
    pub fn service_url(&self) -> String {
        let host = self
            .authority
            .strip_suffix(":443")
            .unwrap_or(self.authority);
        let service = self
            .path
            .rsplit_once('/')
            .map_or("", |(service, _)| service);
        format!("https://{host}{service}")
    }
}

pub(crate) type CredentialsHook = Arc<dyn CallCredentials>;

/// Ask every hook in order and merge what they return into `metadata`.
pub(crate) async fn apply(
    hooks: &[CredentialsHook],
    authority: &str,
    path: &str,
    secure: bool,
    metadata: &mut Metadata,
) -> Result<(), Status> {
    let call = CallContext { authority, path };
    for hook in hooks {
        if !secure && hook.requires_transport_security() {
            return Err(needs_tls());
        }
        let added = hook.metadata(&call).await.map_err(local_failure)?;
        for (key, _) in added.iter() {
            metadata.remove(key);
        }
        for (key, value) in added.iter() {
            metadata.insert(key, value)?;
        }
        for (key, _) in added.iter_bin() {
            metadata.remove_bin(key);
        }
        for (key, value) in added.iter_bin() {
            metadata.insert_bin(key, value)?;
        }
    }
    Ok(())
}

pub(crate) fn needs_tls() -> Status {
    Status::unauthenticated("call credentials need a connection with TLS")
}

/// Codes that would look like the server's answer become INTERNAL (A54).
fn local_failure(status: Status) -> Status {
    match status.code() {
        Code::Ok
        | Code::InvalidArgument
        | Code::NotFound
        | Code::AlreadyExists
        | Code::FailedPrecondition
        | Code::Aborted
        | Code::OutOfRange
        | Code::DataLoss => Status::internal(format!(
            "call credentials failed with {:?}: {}",
            status.code(),
            status.message()
        )),
        _ => status,
    }
}

/// A bearer token and when it stops working.
#[derive(Clone)]
pub struct AccessToken {
    value: String,
    expires_at: Option<SystemTime>,
}

impl AccessToken {
    /// A token that does not expire.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            expires_at: None,
        }
    }

    /// Set the expiry as a time from now, such as OAuth 2's `expires_in`.
    #[must_use]
    pub fn expires_in(self, lifetime: Duration) -> Self {
        let expires_at = SystemTime::now().checked_add(lifetime);
        Self { expires_at, ..self }
    }

    /// Set the expiry.
    #[must_use]
    pub fn expires_at(self, time: SystemTime) -> Self {
        Self {
            expires_at: Some(time),
            ..self
        }
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessToken")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// A token is not used in its last 30 seconds, which covers clock skew and
/// the time the server takes (A97).
const MARGIN: Duration = Duration::from_secs(30);
/// Calls start a refresh this long before the token becomes unusable, and
/// keep using it meanwhile.
const EARLY: Duration = Duration::from_secs(60);
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(120);

type Fetch =
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<AccessToken, Status>> + Send>> + Send + Sync;
type Answer = Result<Arc<str>, Status>;

/// Sends `authorization: Bearer <token>` and renews the token.
///
/// The token is cached. One fetch serves every call that waits for it, and it
/// continues when a waiting call gives up. Fetching starts a minute early and
/// only while calls are made. After a failure, calls fail with its status
/// until the next attempt, which backs off from one second to two minutes.
///
/// Clones share the cache. Calls over a connection without TLS fail.
///
/// ```no_run
/// # use pbrs_grpc::{AccessToken, BearerCredentials, Channel, Status};
/// # use std::time::Duration;
/// # async fn exchange() -> Result<(String, u64), Status> { unimplemented!() }
/// # fn attach(channel: Channel) -> Channel {
/// let credentials = BearerCredentials::refreshing(|| async {
///     let (token, seconds) = exchange().await?;
///     Ok(AccessToken::new(token).expires_in(Duration::from_secs(seconds)))
/// });
/// channel.call_credentials(credentials)
/// # }
/// ```
#[derive(Clone)]
pub struct BearerCredentials {
    shared: Arc<Shared>,
}

struct Shared {
    fetch: Box<Fetch>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The header value.
    token: Option<Arc<str>>,
    /// `None` when the token never expires.
    expires_at: Option<SystemTime>,
    /// The fetch in progress.
    refresh: Option<watch::Receiver<Option<Answer>>>,
    failure: Option<Failure>,
}

struct Failure {
    status: Status,
    retry_at: Instant,
    backoff: Duration,
}

impl State {
    /// Whether the token still works `ahead` of the unusable margin.
    fn usable(&self, ahead: Duration) -> bool {
        self.token.is_some()
            && self.expires_at.is_none_or(|at| {
                at.duration_since(SystemTime::now())
                    .is_ok_and(|left| left > ahead + MARGIN)
            })
    }

    fn backing_off(&self) -> Option<&Status> {
        let failure = self.failure.as_ref()?;
        (Instant::now() < failure.retry_at).then_some(&failure.status)
    }
}

impl BearerCredentials {
    /// Always send `token`.
    #[must_use]
    pub fn fixed(token: impl Into<String>) -> Self {
        let token = AccessToken::new(token);
        Self::refreshing(move || std::future::ready(Ok(token.clone())))
    }

    /// Call `fetch` for the first token and again before each one expires.
    ///
    /// Return UNAVAILABLE for a problem that may pass, and UNAUTHENTICATED
    /// for one that will not. Do not put secrets in the message.
    pub fn refreshing<F, T>(fetch: F) -> Self
    where
        F: Fn() -> T + Send + Sync + 'static,
        T: Future<Output = Result<AccessToken, Status>> + Send + 'static,
    {
        Self {
            shared: Arc::new(Shared {
                fetch: Box::new(move || Box::pin(fetch())),
                state: Mutex::default(),
            }),
        }
    }

    /// Read a JWT from a file, as Kubernetes projects them
    /// ([A97](https://github.com/grpc/proposal/blob/master/A97-jwt-call-creds.md)).
    ///
    /// The file is read again before the token's `exp` claim. The signature
    /// is left for the server to check.
    #[must_use]
    pub fn jwt_file(path: impl Into<PathBuf>) -> Self {
        let path: PathBuf = path.into();
        Self::refreshing(move || {
            let path = path.clone();
            async move {
                let text = tokio::fs::read_to_string(&path).await.map_err(|error| {
                    Status::unavailable(format!("JWT file {}: {error}", path.display()))
                })?;
                parse_jwt(text.trim()).map_err(|error| {
                    Status::unauthenticated(format!("JWT file {}: {error}", path.display()))
                })
            }
        })
    }

    async fn token(&self) -> Answer {
        let mut answer = {
            let mut state = self.shared.state.lock().await;
            if state.usable(EARLY) {
                return state.current();
            }
            let backing_off = state.backing_off().cloned();
            if state.usable(Duration::ZERO) {
                if backing_off.is_none() {
                    self.refresh(&mut state);
                }
                return state.current();
            }
            if let Some(status) = backing_off {
                return Err(status);
            }
            self.refresh(&mut state)
        };
        let answer = answer
            .wait_for(Option::is_some)
            .await
            .map_err(|_| Status::internal("fetching the token panicked"))?;
        answer
            .clone()
            .unwrap_or_else(|| Err(Status::internal("no token")))
    }

    /// Join the fetch in progress, or start one.
    fn refresh(&self, state: &mut State) -> watch::Receiver<Option<Answer>> {
        // A closed channel means that the last fetch panicked.
        if let Some(running) = state.refresh.as_ref().filter(|r| r.has_changed().is_ok()) {
            return running.clone();
        }
        let (done, answer) = watch::channel(None);
        state.refresh = Some(answer.clone());
        let shared = Arc::clone(&self.shared);
        tokio::spawn(async move {
            let result = (shared.fetch)().await;
            let mut state = shared.state.lock().await;
            state.refresh = None;
            done.send_replace(Some(state.store(result)));
        });
        answer
    }
}

impl State {
    fn current(&self) -> Answer {
        self.token
            .clone()
            .ok_or_else(|| Status::internal("no token"))
    }

    fn store(&mut self, result: Result<AccessToken, Status>) -> Answer {
        let status = match result {
            Ok(token) => {
                self.token = Some(format!("Bearer {}", token.value).into());
                self.expires_at = token.expires_at;
                if self.usable(Duration::ZERO) {
                    self.failure = None;
                    return self.current();
                }
                Status::unauthenticated("the new token has already expired")
            }
            Err(status) => status,
        };
        let backoff = self.failure.as_ref().map_or(FIRST_BACKOFF, |failure| {
            failure.backoff.mul_f64(1.6).min(MAX_BACKOFF)
        });
        self.failure = Some(Failure {
            status: status.clone(),
            retry_at: Instant::now() + backoff,
            backoff,
        });
        Err(status)
    }
}

impl CallCredentials for BearerCredentials {
    fn metadata<'a>(&'a self, _call: &'a CallContext<'a>) -> CredentialsFuture<'a> {
        Box::pin(async move {
            let token = self.token().await?;
            let mut metadata = Metadata::new();
            metadata
                .set("authorization", &*token)
                // The original error could quote the token.
                .map_err(|_| Status::unauthenticated("the token is not a valid header value"))?;
            Ok(metadata)
        })
    }
}

impl fmt::Debug for BearerCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BearerCredentials").finish_non_exhaustive()
    }
}

/// Read the expiry of a JWT. Errors do not quote the token.
fn parse_jwt(token: &str) -> Result<AccessToken, &'static str> {
    let mut parts = token.split('.');
    let (Some(_), Some(claims), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("a JWT has three parts");
    };
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(claims)
        .map_err(|_| "the claims are not base64url")?;
    let claims: serde_json::Value =
        serde_json::from_slice(&claims).map_err(|_| "the claims are not JSON")?;
    // NumericDate may have a fraction.
    let since_epoch = claims
        .get("exp")
        .and_then(serde_json::Value::as_f64)
        .ok_or("the token has no exp claim")?;
    let expires_at = Duration::try_from_secs_f64(since_epoch)
        .ok()
        .and_then(|since| SystemTime::UNIX_EPOCH.checked_add(since))
        .ok_or("the exp claim is out of range")?;
    Ok(AccessToken::new(token).expires_at(expires_at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counted(lifetime: Duration, fail: usize) -> (BearerCredentials, Arc<AtomicUsize>) {
        let fetches = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&fetches);
        let credentials = BearerCredentials::refreshing(move || {
            let n = count.fetch_add(1, Ordering::SeqCst);
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                if n < fail {
                    return Err(Status::unavailable("token server is down"));
                }
                Ok(AccessToken::new(format!("t{n}")).expires_in(lifetime))
            }
        });
        (credentials, fetches)
    }

    #[tokio::test(start_paused = true)]
    async fn one_fetch_serves_every_waiting_call() {
        let (credentials, fetches) = counted(Duration::from_secs(3600), 0);
        // The call that started the fetch gives up. The fetch goes on.
        tokio::time::timeout(Duration::from_millis(50), credentials.token())
            .await
            .expect_err("times out");
        let (a, b) = tokio::join!(credentials.token(), credentials.token());
        assert_eq!(&*a.expect("token"), "Bearer t0");
        assert_eq!(&*b.expect("token"), "Bearer t0");
        credentials.token().await.expect("cached");
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn renews_early_without_blocking() {
        // Within the early window from the start, but still usable.
        let (credentials, fetches) = counted(Duration::from_secs(60), 0);
        assert_eq!(&*credentials.token().await.expect("first"), "Bearer t0");
        let before = Instant::now();
        assert_eq!(&*credentials.token().await.expect("old"), "Bearer t0");
        assert_eq!(before.elapsed(), Duration::ZERO);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(&*credentials.token().await.expect("new"), "Bearer t1");
        assert!(fetches.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test(start_paused = true)]
    async fn failures_back_off_and_recover() {
        let (credentials, fetches) = counted(Duration::from_secs(3600), 2);
        for _ in 0..3 {
            let status = credentials.token().await.expect_err("down");
            assert_eq!(status.code(), Code::Unavailable);
        }
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(1100)).await;
        credentials.token().await.expect_err("still down");
        tokio::time::sleep(Duration::from_millis(1100)).await;
        credentials.token().await.expect_err("backing off longer");
        assert_eq!(fetches.load(Ordering::SeqCst), 2);
        tokio::time::sleep(Duration::from_millis(600)).await;
        credentials.token().await.expect("recovered");
    }

    #[tokio::test]
    async fn an_expired_token_is_never_sent() {
        let (credentials, _) = counted(Duration::from_secs(20), 0);
        let status = credentials.token().await.expect_err("inside the margin");
        assert_eq!(status.code(), Code::Unauthenticated);
    }

    #[test]
    fn reads_the_expiry_of_a_jwt() {
        let jwt = |claims: &str| {
            let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims);
            format!("h.{claims}.s")
        };
        let token = parse_jwt(&jwt(r#"{"exp": 4102444800}"#)).expect("valid");
        assert_eq!(
            token.expires_at,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(4_102_444_800))
        );
        assert!(!format!("{token:?}").contains("h."));
        for bad in [
            "",
            "a.b",
            "a.b.c.d",
            "a.!.c",
            &jwt("{}"),
            &jwt("no"),
            &jwt(r#"{"exp": -1}"#),
        ] {
            parse_jwt(bad).expect_err(bad);
        }
    }

    #[test]
    fn names_the_service_as_audience() {
        let call = |authority| {
            CallContext {
                authority,
                path: "/shop.Cart/Get",
            }
            .service_url()
        };
        assert_eq!(call("api.example:443"), "https://api.example/shop.Cart");
        assert_eq!(
            call("api.example:8443"),
            "https://api.example:8443/shop.Cart"
        );
    }
}
