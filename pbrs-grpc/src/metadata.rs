//! gRPC metadata: ASCII headers and base64 `-bin` headers.

use crate::status::Status;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use http::{HeaderMap, HeaderName, HeaderValue};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

/// Type alias for [`Metadata`] matching common gRPC terminology.
pub type MetadataMap = Metadata;

const MAX_DIAGNOSTIC_KEY_BYTES: usize = 256;

/// Returns true if the metadata header key is considered sensitive and should be redacted.
///
/// Matches standard credentials (`authorization`, `cookie`, `set-cookie`, `proxy-authorization`),
/// peer-provided `user-agent`,
/// binary metadata keys (ending in `-bin`), and keys containing sensitive substrings such as
/// `token`, `secret`, `password`, `credential`, `api-key`, `apikey`, `private-key`, `auth`,
/// `sensitive`, or `signature`.
#[must_use]
pub fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower == "authorization"
        || lower == "cookie"
        || lower == "set-cookie"
        || lower == "proxy-authorization"
        || lower == "user-agent"
        || lower.ends_with("-bin")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("credential")
        || lower.contains("api-key")
        || lower.contains("apikey")
        || lower.contains("private-key")
        || lower.contains("auth")
        || lower.contains("sensitive")
        || lower.contains("signature")
}

/// gRPC metadata, i.e. HTTP/2 headers or trailers minus the reserved ones.
///
/// Keys ending in `-bin` carry arbitrary bytes and travel base64-encoded;
/// every other key carries ASCII. The two namespaces are kept apart by
/// [`Self::insert`] / [`Self::set`] and [`Self::insert_bin`] /
/// [`Self::set_bin`], which reject a mismatched suffix rather than silently
/// producing metadata no gRPC peer can read. `insert` appends; `set`
/// replaces.
///
/// ```
/// use pbrs_grpc::Metadata;
///
/// let mut md = Metadata::new();
/// md.insert("x-request-id", "abc123")?;
/// md.insert("x-request-id", "again")?;
/// md.insert_bin("x-trace-bin", [0xde, 0xad])?;
///
/// assert_eq!(md.get("X-Request-Id"), Some("abc123"));
/// assert_eq!(
///     md.get_all("x-request-id").collect::<Vec<_>>(),
///     vec!["abc123", "again"]
/// );
/// md.set("x-request-id", "other")?;
/// assert_eq!(md.get_all("x-request-id").collect::<Vec<_>>(), vec!["other"]);
/// assert!(md.contains("x-request-id"));
/// md.set_bin("x-trace-bin", [0xbe, 0xef])?;
/// assert_eq!(md.get_bin("x-trace-bin").as_deref(), Some(&[0xbe, 0xef][..]));
/// assert!(md.contains_bin("x-trace-bin"));
/// md.insert("legacy", "drop-me")?;
/// md.retain(|k| k.starts_with("x-"));
/// assert_eq!(md.get("legacy"), None);
/// assert_eq!(md.keys().collect::<Vec<_>>(), vec!["x-request-id", "x-trace-bin"]);
/// md.merge(&md.clone());
/// assert_eq!(md.len(), 4);
/// md.clear();
/// assert!(md.is_empty());
/// assert!(md.insert("bad-bin", "not base64").is_err());
/// # Ok::<(), pbrs_grpc::Status>(())
/// ```
///
/// Reserved keys (`grpc-*`, `content-type`, HTTP/2 pseudo-headers,
/// hop-by-hop headers, ...) are invisible here and are never written out, so
/// echoing received metadata back cannot corrupt the protocol framing.
/// [`Self::insert`], [`Self::set`], [`Self::insert_bin`], and
/// [`Self::set_bin`] reject them rather than storing a value you cannot
/// read back. `Debug` omits them too and masks every remaining value, so a
/// dumped interceptor `Rpc` or `Outgoing` neither looks like it can rewrite
/// `grpc-status` nor exposes an unclassified peer value. Explicit getters
/// remain raw; [`Self::safe_debug`] requires consent plus per-category
/// permission before showing bounded values. `user-agent` is readable; on
/// outbound requests the kernel overwrites it after user metadata so a
/// smuggled value cannot win.
///
/// The total size a peer can send is bounded by
/// [`ServerConfig::max_header_list_size`](crate::ServerConfig::max_header_list_size),
/// not by this type.
#[derive(Clone, Default)]
pub struct Metadata {
    // An untouched request, response or trailer needs no map or shared owner.
    map: Option<HeaderStore>,
    sensitive_keys: Option<Arc<BTreeSet<String>>>,
    mutated: bool,
}

/// Shared stock requests avoid copying the four decoded request headers.
/// A shared map is copied on the first write through `Arc::make_mut`.
/// Boxing owned maps keeps `Metadata` small even for messages without headers.
#[derive(Clone)]
enum HeaderStore {
    Owned(Box<HeaderMap>),
    Shared(Arc<HeaderMap>),
}

impl HeaderStore {
    #[inline]
    fn get(&self) -> &HeaderMap {
        match self {
            Self::Owned(map) => map,
            Self::Shared(map) => map,
        }
    }

    #[inline]
    fn get_mut(&mut self) -> &mut HeaderMap {
        match self {
            Self::Owned(map) => map,
            Self::Shared(map) => Arc::make_mut(map),
        }
    }
}

impl fmt::Debug for Metadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_map();
        let mut count = 0usize;
        const DEFAULT_MAX_METADATA_ENTRIES: usize = 64;

        for (k, _) in self.headers() {
            let key_str = k.as_str();
            if is_reserved(key_str) {
                continue;
            }
            if count >= DEFAULT_MAX_METADATA_ENTRIES {
                s.entry(&"...", &"[TRUNCATED: cardinality limit exceeded]");
                break;
            }
            count += 1;
            let shown_key = crate::telemetry::diagnostic_value(key_str, MAX_DIAGNOSTIC_KEY_BYTES);
            s.entry(&shown_key, &"[REDACTED]");
        }
        s.finish()
    }
}

/// Helper returned by [`Metadata::safe_debug`] to format metadata with custom diagnostic configuration.
pub struct SafeMetadataDebug<'a> {
    metadata: &'a Metadata,
    config: &'a crate::telemetry::DiagnosticConfig,
}

impl fmt::Debug for SafeMetadataDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_map();
        let mut count = 0usize;
        let max_entries = self.config.max_metadata_entries();
        let max_len = self.config.max_value_length();

        for (k, v) in self.metadata.headers() {
            let key_str = k.as_str();
            if is_reserved(key_str) {
                continue;
            }
            if count >= max_entries {
                s.entry(&"...", &"[TRUNCATED: cardinality limit exceeded]");
                break;
            }
            count += 1;
            let shown_key = crate::telemetry::diagnostic_value(key_str, MAX_DIAGNOSTIC_KEY_BYTES);

            let is_custom = self.config.is_custom_sensitive(key_str);
            let is_sens = self.metadata.is_sensitive(key_str) || is_custom;
            let is_bin = key_str.ends_with("-bin");

            let value_allowed = if is_bin {
                self.config.is_binary_metadata_allowed()
                    && self.config.are_sensitive_headers_allowed()
            } else if is_sens {
                self.config.are_sensitive_headers_allowed()
            } else {
                self.config.are_metadata_values_allowed()
            };
            if !value_allowed {
                s.entry(&shown_key, &"[REDACTED]");
            } else if let Ok(val_str) = v.to_str() {
                let bounded = crate::telemetry::diagnostic_value(val_str, max_len);
                s.entry(&shown_key, &bounded);
            } else {
                s.entry(&shown_key, &"[NON-ASCII VALUE]");
            }
        }
        s.finish()
    }
}

impl Metadata {
    /// Empty metadata.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    fn headers(&self) -> &HeaderMap {
        static EMPTY: std::sync::OnceLock<HeaderMap> = std::sync::OnceLock::new();
        match &self.map {
            Some(store) => store.get(),
            None => EMPTY.get_or_init(HeaderMap::new),
        }
    }

    #[inline]
    fn headers_mut(&mut self) -> &mut HeaderMap {
        self.mutated = true;
        self.map
            .get_or_insert_with(|| HeaderStore::Owned(Box::default()))
            .get_mut()
    }

    /// Whether any non-reserved entry is present.
    ///
    /// The stock call carries no user metadata, so the map is empty and the
    /// reserved-key scan does not run.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let Some(store) = &self.map else {
            return true;
        };
        let headers = store.get();
        headers.is_empty() || !Self::has_user_metadata(headers)
    }

    /// `true` when a header map contains a key the application can set.
    #[inline(never)]
    fn has_user_metadata(headers: &HeaderMap) -> bool {
        headers.keys().any(|k| !is_reserved(k.as_str()))
    }

    /// Number of non-reserved entries, counting repeats of the same key.
    #[must_use]
    pub fn len(&self) -> usize {
        self.headers()
            .iter()
            .filter(|(k, _)| !is_reserved(k.as_str()))
            .count()
    }

    /// Add an ASCII entry. The key must not end in `-bin` and must not be a
    /// reserved protocol key (`grpc-*`, `content-type`, hop-by-hop headers,
    /// ...). The `-bin` suffix check is ASCII case-insensitive.
    ///
    /// Repeated keys accumulate rather than replace, matching gRPC's
    /// comma-joined multi-value semantics. To overwrite, use [`Self::set`].
    pub fn insert(&mut self, key: impl AsRef<str>, value: impl AsRef<str>) -> Result<(), Status> {
        let key = key.as_ref();
        if is_reserved(key) {
            return Err(Status::invalid_argument(format!(
                "reserved metadata key {key:?}"
            )));
        }
        if has_binary_suffix(key) {
            return Err(Status::invalid_argument(
                "ascii metadata key must not end in -bin",
            ));
        }
        let name = header_name(key)?;
        let value = ascii_header_value(value.as_ref())?;
        self.headers_mut()
            .try_append(name, value)
            .map_err(too_many_headers)?;
        Ok(())
    }

    /// Replace every ASCII entry for `key` with `value`.
    ///
    /// [`Self::insert`] appends. This is the last-write-wins form an
    /// interceptor uses when it owns a hop (`authorization`, `x-request-id`).
    /// Validation matches [`Self::insert`]: reserved names and `-bin` keys
    /// are rejected, and a failed call leaves the map unchanged.
    pub fn set(&mut self, key: impl AsRef<str>, value: impl AsRef<str>) -> Result<(), Status> {
        let key = key.as_ref();
        if is_reserved(key) {
            return Err(Status::invalid_argument(format!(
                "reserved metadata key {key:?}"
            )));
        }
        if has_binary_suffix(key) {
            return Err(Status::invalid_argument(
                "ascii metadata key must not end in -bin",
            ));
        }
        let name = header_name(key)?;
        let value = ascii_header_value(value.as_ref())?;
        drop(
            self.headers_mut()
                .try_insert(name, value)
                .map_err(too_many_headers)?,
        );
        Ok(())
    }

    /// Add a binary entry. The key must end in `-bin` and must not be reserved.
    /// The suffix check is ASCII case-insensitive.
    ///
    /// Repeats accumulate. To overwrite, use [`Self::set_bin`].
    pub fn insert_bin(
        &mut self,
        key: impl AsRef<str>,
        value: impl AsRef<[u8]>,
    ) -> Result<(), Status> {
        let key = key.as_ref();
        if is_reserved(key) {
            return Err(Status::invalid_argument(format!(
                "reserved metadata key {key:?}"
            )));
        }
        if !has_binary_suffix(key) {
            return Err(Status::invalid_argument(
                "binary metadata key must end in -bin",
            ));
        }
        let name = header_name(key)?;
        let encoded = STANDARD_NO_PAD.encode(value.as_ref());
        let value = HeaderValue::try_from(encoded)
            .map_err(|e| Status::internal(format!("base64 metadata: {e}")))?;
        self.headers_mut()
            .try_append(name, value)
            .map_err(too_many_headers)?;
        Ok(())
    }

    /// Replace every `-bin` entry for `key` with `value`.
    ///
    /// [`Self::insert_bin`] appends. This is the last-write-wins form an
    /// interceptor uses when it owns a `-bin` hop. Validation matches
    /// [`Self::insert_bin`]:
    /// reserved names and non-`-bin` keys are rejected, and a failed call
    /// leaves the map unchanged.
    pub fn set_bin(&mut self, key: impl AsRef<str>, value: impl AsRef<[u8]>) -> Result<(), Status> {
        let key = key.as_ref();
        if is_reserved(key) {
            return Err(Status::invalid_argument(format!(
                "reserved metadata key {key:?}"
            )));
        }
        if !has_binary_suffix(key) {
            return Err(Status::invalid_argument(
                "binary metadata key must end in -bin",
            ));
        }
        let name = header_name(key)?;
        let encoded = STANDARD_NO_PAD.encode(value.as_ref());
        let value = HeaderValue::try_from(encoded)
            .map_err(|e| Status::internal(format!("base64 metadata: {e}")))?;
        drop(
            self.headers_mut()
                .try_insert(name, value)
                .map_err(too_many_headers)?,
        );
        Ok(())
    }

    /// Remove every ASCII entry for `key`. Reserved keys and `-bin` keys are
    /// left alone. Returns whether anything was removed.
    pub fn remove(&mut self, key: &str) -> bool {
        if is_reserved(key) || has_binary_suffix(key) {
            return false;
        }
        let Ok(name) = HeaderName::from_bytes(key.as_bytes()) else {
            return false;
        };
        self.headers_mut().remove(name).is_some()
    }

    /// Remove every `-bin` entry for `key`. Returns whether anything was removed.
    pub fn remove_bin(&mut self, key: &str) -> bool {
        if is_reserved(key) || !has_binary_suffix(key) {
            return false;
        }
        let Ok(name) = HeaderName::from_bytes(key.as_bytes()) else {
            return false;
        };
        self.headers_mut().remove(name).is_some()
    }

    /// Returns the peer-reported number of previous RPC attempts from the
    /// `grpc-previous-rpc-attempts` header. A gRPC client following A6 omits
    /// this header on the first attempt and sends `1` on the first retry.
    ///
    /// A single unsigned decimal value is accepted, including an explicit
    /// zero. Missing, repeated, malformed, or out-of-range values yield `None`.
    #[must_use]
    pub fn previous_rpc_attempts(&self) -> Option<u32> {
        let values = self.headers().get_all("grpc-previous-rpc-attempts");
        let mut values = values.iter();
        let raw = values.next()?.to_str().ok()?;
        if values.next().is_some() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        raw.parse().ok()
    }

    /// First stored value for a non-reserved key, without decoding.
    ///
    /// Matching is case-insensitive. Binary metadata remains base64-encoded,
    /// and an opaque value may contain bytes that are not valid header text.
    /// This provides read-only access to the first stored value; reserved
    /// protocol names and invalid or absent names return `None`.
    ///
    /// [`Self::mark_sensitive`] controls `Metadata` diagnostic formatting;
    /// it does not redact or change the sensitivity flag of returned values.
    /// Formatting or logging a raw value can reveal its contents.
    #[must_use]
    pub fn get_raw(&self, key: &str) -> Option<&HeaderValue> {
        if is_reserved(key) {
            return None;
        }
        self.map.as_ref()?.get().get(key)
    }

    /// Every stored value for a non-reserved key, without decoding.
    ///
    /// Values are returned in insertion order. Binary values are still
    /// base64-encoded; reserved protocol names yield nothing. The values are
    /// not redacted; see [`Self::get_raw`] before logging them.
    pub fn get_all_raw(&self, key: &str) -> impl Iterator<Item = &HeaderValue> + '_ + use<'_> {
        let skip = is_reserved(key);
        self.headers().get_all(key).iter().filter(move |_| !skip)
    }

    /// First value for `key` as ASCII text, matched case-insensitively.
    ///
    /// This does not enforce the `-bin` suffix. For a binary value it can
    /// return the encoded header text.
    ///
    /// Only the first stored value is inspected. If it cannot be read as
    /// text, this returns `None` even if a later value is readable.
    /// [`Self::get_all`] skips values that cannot be read as text.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.get_raw(key)?.to_str().ok()
    }

    /// First value for `key`, base64-decoded.
    ///
    /// This does not enforce the `-bin` suffix; it attempts to decode the
    /// stored header value for any non-reserved name.
    ///
    /// For a comma-joined binary header, this reads the first logical value.
    /// If the first value cannot be decoded, this returns `None`.
    /// [`Self::get_all_bin`] skips values that cannot be decoded.
    #[must_use]
    pub fn get_bin(&self, key: &str) -> Option<Vec<u8>> {
        binary_values(self.get_raw(key)?, has_binary_suffix(key)).next()?
    }

    /// Every value for `key` as ASCII text, in insertion order.
    ///
    /// [`Self::insert`] appends rather than replacing, so a peer (or an
    /// interceptor that adds a second `x-forwarded-for`) is visible here.
    /// [`Self::set`] replaces every value. Values that cannot be read as text
    /// are skipped, and reserved keys yield nothing. Like [`Self::get`], this
    /// does not enforce the binary-key suffix.
    pub fn get_all(&self, key: &str) -> impl Iterator<Item = &str> + '_ + use<'_> {
        let skip = is_reserved(key);
        self.headers()
            .get_all(key)
            .iter()
            .filter(move |_| !skip)
            .filter_map(|value| value.to_str().ok())
    }

    /// Every value for `key`, base64-decoded, in insertion order.
    ///
    /// [`Self::insert_bin`] appends; [`Self::set_bin`] replaces. Values that
    /// cannot be decoded are skipped, and reserved keys yield nothing. Like
    /// [`Self::get_bin`], this decodes values regardless of the suffix.
    pub fn get_all_bin(&self, key: &str) -> impl Iterator<Item = Vec<u8>> + '_ + use<'_> {
        let binary = has_binary_suffix(key);
        self.get_all_raw(key)
            .flat_map(move |value| binary_values(value, binary).flatten())
    }

    /// Whether `key` has an ASCII value. Reserved names are never present.
    /// Uses [`Self::get`], which does not enforce the key suffix.
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Whether `key` has a base64-decodable value. Reserved names are never present.
    /// Uses [`Self::get_bin`], which attempts decoding regardless of suffix.
    #[must_use]
    pub fn contains_bin(&self, key: &str) -> bool {
        self.get_bin(key).is_some()
    }

    /// Unique non-reserved keys, ASCII and `-bin`, in first-insertion order.
    ///
    /// Repeats of the same key appear once; use [`Self::get_all`] /
    /// [`Self::get_all_bin`] for the values. Reserved protocol names are
    /// omitted, matching every other read path.
    pub fn keys(&self) -> impl Iterator<Item = &str> + '_ {
        self.headers().keys().filter_map(|name| {
            let key = name.as_str();
            if is_reserved(key) { None } else { Some(key) }
        })
    }

    /// Drop every entry.
    ///
    /// After this, [`Self::is_empty`] is true and nothing is written on the
    /// wire. An interceptor that wants to forward none of the caller's
    /// metadata can clear and then insert what it still needs.
    pub fn clear(&mut self) {
        self.headers_mut().clear();
        self.sensitive_keys = None;
    }

    /// Append every user entry from `other`.
    ///
    /// Reserved names in `other` are not copied. Repeats accumulate, same as
    /// [`Self::insert`]. `other` is left unchanged.
    pub fn merge(&mut self, other: &Self) {
        for (name, value) in other.headers() {
            if is_reserved(name.as_str()) {
                continue;
            }
            self.headers_mut().append(name.clone(), value.clone());
        }
        self.merge_sensitive_keys(other);
    }

    /// A response can mark a producer's trailer as sensitive without setting a value.
    pub(crate) fn has_trailer_data(&self) -> bool {
        self.sensitive_keys.is_some() || !self.is_empty()
    }

    /// The caller discards the partially merged destination on overflow.
    pub(crate) fn try_merge(&mut self, other: &Self) -> Result<(), Status> {
        if other.map.is_some() {
            other.write_to(self.headers_mut())?;
        }
        self.merge_sensitive_keys(other);
        Ok(())
    }

    fn merge_sensitive_keys(&mut self, other: &Self) {
        if let Some(other_sens) = &other.sensitive_keys {
            let set = self
                .sensitive_keys
                .get_or_insert_with(|| Arc::new(BTreeSet::new()));
            let set_mut = Arc::make_mut(set);
            for k in other_sens.as_ref() {
                set_mut.insert(k.clone());
            }
        }
    }

    /// Mark a custom key sensitive so unclassified-value consent alone cannot reveal it.
    ///
    /// Regular [`fmt::Debug`] always masks values; opted-in [`Self::safe_debug`]
    /// also requires separate sensitive-header consent for this key.
    pub fn mark_sensitive(&mut self, key: impl AsRef<str>) -> &mut Self {
        let set = self
            .sensitive_keys
            .get_or_insert_with(|| Arc::new(BTreeSet::new()));
        let set_mut = Arc::make_mut(set);
        set_mut.insert(key.as_ref().to_ascii_lowercase());
        self
    }

    /// Whether `key` is considered sensitive for this metadata instance.
    #[must_use]
    pub fn is_sensitive(&self, key: &str) -> bool {
        if is_sensitive_key(key) {
            return true;
        }
        if let Some(set) = &self.sensitive_keys {
            if set.contains(&key.to_ascii_lowercase()) {
                return true;
            }
        }
        false
    }

    /// Format this metadata with custom diagnostic configuration and cardinality limits.
    #[must_use]
    pub fn safe_debug<'a>(
        &'a self,
        config: &'a crate::telemetry::DiagnosticConfig,
    ) -> SafeMetadataDebug<'a> {
        SafeMetadataDebug {
            metadata: self,
            config,
        }
    }

    /// Keep user entries for which `f(key)` is true.
    ///
    /// The predicate is called once per unique name; repeats of that name
    /// are kept or dropped together. Reserved protocol names are always
    /// dropped (they were never readable). An interceptor that forwards a
    /// subset of hops uses this instead of rebuilding the map with
    /// [`Self::clear`] and [`Self::insert`].
    pub fn retain(&mut self, mut f: impl FnMut(&str) -> bool) {
        let drop_names: Vec<HeaderName> = self
            .headers()
            .keys()
            .filter(|name| {
                let key = name.as_str();
                is_reserved(key) || !f(key)
            })
            .cloned()
            .collect();
        for name in drop_names {
            drop(self.headers_mut().remove(name));
        }
    }

    /// Every ASCII entry, skipping reserved and `-bin` keys.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.headers().iter().filter_map(|(name, value)| {
            let key = name.as_str();
            if is_reserved(key) || key.ends_with("-bin") {
                return None;
            }
            Some((key, value.to_str().ok()?))
        })
    }

    /// Every `-bin` entry, base64-decoded.
    pub fn iter_bin(&self) -> impl Iterator<Item = (&str, Vec<u8>)> + '_ {
        self.headers()
            .iter()
            .filter(|(name, _)| name.as_str().ends_with("-bin") && !is_reserved(name.as_str()))
            .flat_map(|(name, value)| {
                binary_values(value, true)
                    .flatten()
                    .map(move |bytes| (name.as_str(), bytes))
            })
    }

    /// A16 records the wire trace on receipt, including repeated or joined values.
    /// Application metadata access and forwarding still exclude reserved names.
    pub(crate) fn received_trace_bin(&self) -> impl Iterator<Item = Vec<u8>> + '_ {
        self.headers()
            .get_all("grpc-trace-bin")
            .iter()
            .flat_map(|value| binary_values(value, true).flatten())
    }

    /// Take ownership of a received header map.
    ///
    /// No per-entry copying: reserved keys are filtered on read and on write,
    /// so receiving metadata costs nothing until it is used.
    /// The received header map, including protocol names.
    ///
    /// [`Self::get`] hides those names. Callers that parse `grpc-timeout` or
    /// `grpc-encoding` need this view.
    pub(crate) fn all_headers(&self) -> &HeaderMap {
        self.headers()
    }

    pub(crate) fn from_owned_headers(map: HeaderMap) -> Self {
        Self {
            map: Some(HeaderStore::Owned(Box::new(map))),
            sensitive_keys: None,
            mutated: false,
        }
    }

    /// Share a decoded stock request. The cache keeps the other handle.
    pub(crate) fn from_shared_headers(map: Arc<HeaderMap>) -> Self {
        Self {
            map: Some(HeaderStore::Shared(map)),
            sensitive_keys: None,
            mutated: false,
        }
    }

    pub(crate) fn from_headers(map: &HeaderMap) -> Self {
        Self {
            map: Some(HeaderStore::Owned(Box::new(map.clone()))),
            sensitive_keys: None,
            mutated: false,
        }
    }

    #[inline]
    pub(crate) fn is_mutated(&self) -> bool {
        self.mutated
    }

    #[cfg(feature = "tonic")]
    #[inline]
    pub(crate) fn into_owned_headers(self) -> HeaderMap {
        match self.map {
            None => HeaderMap::new(),
            Some(HeaderStore::Owned(map)) => *map,
            Some(HeaderStore::Shared(map)) => {
                Arc::try_unwrap(map).unwrap_or_else(|map| (*map).clone())
            }
        }
    }

    /// HeaderMap reserves its hash table by distinct name. Repeated values
    /// share one entry, and forwarded protocol fields are never copied.
    pub(crate) fn outgoing_headers(&self, fixed: usize) -> Result<HeaderMap, Status> {
        let keys = self.map.as_ref().map_or(0, |store| store.get().keys_len());
        HeaderMap::try_with_capacity(fixed + keys)
            .or_else(|_| HeaderMap::try_with_capacity(fixed + self.keys().count()))
            .map_err(too_many_headers)
    }

    pub(crate) fn write_to(&self, headers: &mut HeaderMap) -> Result<(), Status> {
        let Some(store) = &self.map else {
            return Ok(());
        };
        for (name, value) in store.get() {
            if is_reserved(name.as_str()) {
                continue;
            }
            headers
                .try_append(name.clone(), value.clone())
                .map_err(too_many_headers)?;
        }
        Ok(())
    }
}

pub(crate) fn too_many_headers(_: http::header::MaxSizeReached) -> Status {
    Status::resource_exhausted("too many metadata fields")
}

fn header_name(key: &str) -> Result<HeaderName, Status> {
    HeaderName::from_bytes(key.as_bytes())
        .map_err(|_| Status::invalid_argument(format!("invalid metadata key {key:?}")))
}

fn ascii_header_value(value: &str) -> Result<HeaderValue, Status> {
    let value = HeaderValue::from_str(value)
        .map_err(|_| Status::invalid_argument("metadata value is not valid ASCII"))?;
    value
        .to_str()
        .map_err(|_| Status::invalid_argument("metadata value is not valid ASCII"))?;
    Ok(value)
}

#[inline]
fn has_binary_suffix(key: &str) -> bool {
    matches!(
        key.as_bytes().last_chunk::<4>(),
        Some([b'-', b'b' | b'B', b'i' | b'I', b'n' | b'N'])
    )
}

/// Keys the gRPC wire protocol owns, plus HTTP/2 hop-by-hop headers.
///
/// The spec forbids user metadata whose names start with `grpc-`. Pseudo-headers
/// and hop-by-hop names (`connection`, `host`, ...) are similarly not metadata.
/// Never surfaced, never echoed.
fn is_reserved(key: &str) -> bool {
    // Each name is a lowercase ASCII literal. Inlining makes its masks
    // constants. Set the case bit only where the name expects a letter,
    // so punctuation (including the dash in grpc-) must match exactly.
    #[inline(always)]
    fn matches(mut key: &[u8], mut name: &[u8]) -> bool {
        if key.len() != name.len() {
            return false;
        }
        while let Some((expected, tail)) = name.split_first_chunk::<4>() {
            let Some((actual, rest)) = key.split_first_chunk::<4>() else {
                return false;
            };
            let mask = expected.map(|b| if b.is_ascii_lowercase() { 0x20 } else { 0 });
            if u32::from_ne_bytes(*actual) | u32::from_ne_bytes(mask)
                != u32::from_ne_bytes(*expected)
            {
                return false;
            }
            name = tail;
            key = rest;
        }
        key.eq_ignore_ascii_case(name)
    }

    let bytes = key.as_bytes();
    if key.starts_with(':') || bytes.get(..5).is_some_and(|p| matches(p, b"grpc-")) {
        return true;
    }
    match key.len() {
        2 => matches(bytes, b"te"),
        4 => matches(bytes, b"host"),
        7 => matches(bytes, b"upgrade"),
        10 => matches(bytes, b"connection") || matches(bytes, b"keep-alive"),
        12 => matches(bytes, b"content-type"),
        14 => matches(bytes, b"content-length"),
        16 => matches(bytes, b"proxy-connection"),
        17 => matches(bytes, b"transfer-encoding"),
        _ => false,
    }
}

// HTTP/2 intermediaries may join repeated binary metadata with a comma.
// Preserve first-value failure semantics and the legacy whole-value ASCII lookup.
fn binary_values(value: &HeaderValue, binary: bool) -> impl Iterator<Item = Option<Vec<u8>>> + '_ {
    value
        .as_bytes()
        .split(move |byte| binary && *byte == b',')
        .map(move |part| {
            let raw = if binary { part.trim_ascii() } else { part };
            decode_base64(raw)
        })
}

pub(crate) fn decode_base64(raw: impl AsRef<[u8]>) -> Option<Vec<u8>> {
    let bytes = raw.as_ref();
    // Each engine validates its own padding rules. Select before allocating
    // the output so padded peer values need only one decode.
    let engine = if bytes.last() == Some(&b'=') {
        &STANDARD
    } else {
        &STANDARD_NO_PAD
    };
    engine.decode(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::Metadata;
    use http::{HeaderMap, HeaderName, HeaderValue};

    #[test]
    fn empty_clones_materialize_headers_only_on_mutation() {
        let mut original = Metadata::new();
        original.mark_sensitive("x-private");
        let mut copy = original.clone();
        assert!(copy.is_sensitive("x-private"));
        assert!(copy.is_empty());
        assert!(copy.all_headers().is_empty());
        assert!(!copy.is_mutated());
        assert!(copy.map.is_none());

        let mut out = HeaderMap::new();
        out.insert("x-context", HeaderValue::from_static("prior"));
        copy.write_to(&mut out).expect("empty metadata");
        assert_eq!(out.len(), 1);
        copy.insert("x-private", "copy").expect("first write");
        assert!(copy.is_mutated());
        assert_eq!(copy.get("x-private"), Some("copy"));
        assert!(original.map.is_none());
        assert_eq!(original.get("x-private"), None);
        #[cfg(feature = "tonic")]
        assert!(original.into_owned_headers().is_empty());
    }

    #[test]
    fn replacing_binary_metadata_on_a_clone_leaves_the_cache_intact() {
        let mut headers = HeaderMap::new();
        let mut first = HeaderValue::from_static("AQ, Ag");
        first.set_sensitive(true);
        headers.append("x-bin", first);
        headers.append("x-bin", HeaderValue::from_static("Aw"));
        let cache = std::sync::Arc::new(headers);
        let original = Metadata::from_shared_headers(cache.clone());
        let mut copy = original.clone();

        copy.set_bin("x-bin", [4]).expect("replace");
        assert_eq!(copy.get_all_bin("x-bin").collect::<Vec<_>>(), [vec![4]]);
        assert_eq!(
            original.get_all_bin("x-bin").collect::<Vec<_>>(),
            [vec![1], vec![2], vec![3]]
        );
        assert!(original.get_raw("x-bin").expect("original").is_sensitive());
        assert_eq!(cache["x-bin"], "AQ, Ag");
        assert!(cache["x-bin"].is_sensitive());
        assert_eq!(cache.get_all("x-bin").iter().nth(1).expect("next"), "Aw");
    }

    #[test]
    fn publicly_empty_received_metadata_keeps_reserved_headers_on_clone() {
        let mut headers = HeaderMap::new();
        headers.insert("grpc-previous-rpc-attempts", HeaderValue::from_static("2"));
        for mut original in [
            Metadata::from_owned_headers(headers.clone()),
            Metadata::from_shared_headers(std::sync::Arc::new(headers)),
        ] {
            assert!(original.is_empty());
            let copy = original.clone();
            original.insert("x-context", "later").expect("first write");
            assert_eq!(copy.previous_rpc_attempts(), Some(2));
            assert_eq!(copy.get("x-context"), None);
            assert!(!copy.is_mutated());
            let mut out = HeaderMap::new();
            copy.write_to(&mut out).expect("reserved headers");
            assert!(out.is_empty());
        }
    }

    #[test]
    fn previous_rpc_attempts_reads_one_unsigned_decimal_from_received_headers() {
        const KEY: &str = "grpc-previous-rpc-attempts";
        assert_eq!(Metadata::new().previous_rpc_attempts(), None);
        let cases: &[(&[&[u8]], Option<u32>)] = &[
            (&[], None),
            (&[b""], None),
            (&[b"0"], Some(0)),
            (&[b"0002"], Some(2)),
            (&[b"4294967295"], Some(u32::MAX)),
            (&[b"4294967296"], None),
            (&[b"+1"], None),
            (&[b"-1"], None),
            (&[b" 1"], None),
            (&[b"1.0"], None),
            (&[b"1,2"], None),
            (&[&[0xff]], None),
            (&[b"1", b"1"], None),
        ];
        for &(values, expected) in cases {
            let mut headers = HeaderMap::new();
            for &value in values {
                headers.append(KEY, HeaderValue::from_bytes(value).expect("test header"));
            }
            for mut md in [
                Metadata::from_owned_headers(headers.clone()),
                Metadata::from_shared_headers(std::sync::Arc::new(headers)),
            ] {
                assert_eq!(md.previous_rpc_attempts(), expected, "{values:?}");
                assert!(md.get_raw(KEY).is_none());
                assert!(md.insert(KEY, "2").is_err());
            }
        }
    }

    #[test]
    fn raw_reads_preserve_bytes_order_and_reserved_filtering() {
        let mut headers = HeaderMap::new();
        headers.append(
            HeaderName::from_static("x-data-bin"),
            HeaderValue::from_bytes(&[0xff]).expect("opaque header"),
        );
        headers.append(
            HeaderName::from_static("x-data-bin"),
            HeaderValue::from_static("AQ"),
        );
        headers.append(
            HeaderName::from_static("grpc-status-details-bin"),
            HeaderValue::from_static("CAU"),
        );
        let metadata = Metadata::from_headers(&headers);

        assert_eq!(
            metadata.get_raw("X-DATA-BIN").map(HeaderValue::as_bytes),
            Some(&[0xff][..])
        );
        assert_eq!(
            metadata
                .get_all_raw("X-Data-Bin")
                .map(HeaderValue::as_bytes)
                .collect::<Vec<_>>(),
            vec![&[0xff][..], &b"AQ"[..]]
        );
        assert!(metadata.get_raw("GRPC-STATUS-DETAILS-BIN").is_none());
        assert_eq!(metadata.get_all_raw("grpc-status-details-bin").count(), 0);
        assert!(metadata.get_raw("missing").is_none());
        assert_eq!(metadata.get_all_raw("invalid key").count(), 0);
    }

    #[test]
    fn raw_accessors_leave_existing_cross_kind_reads_permissive() {
        let mut metadata = Metadata::new();
        metadata.insert("x-text", "AQ").expect("ASCII");
        metadata.insert_bin("x-data-bin", [1]).expect("binary");

        assert_eq!(metadata.get("X-DATA-BIN"), Some("AQ"));
        assert_eq!(
            metadata.get_all("x-data-bin").collect::<Vec<_>>(),
            vec!["AQ"]
        );
        assert!(metadata.contains("X-DATA-BIN"));
        assert_eq!(metadata.get_bin("X-TEXT").as_deref(), Some(&[1][..]));
        assert_eq!(
            metadata.get_all_bin("x-text").collect::<Vec<_>>(),
            vec![vec![1]]
        );
        assert!(metadata.contains_bin("X-TEXT"));
    }

    #[test]
    fn raw_reads_are_not_redacted_by_metadata_sensitivity() {
        let mut metadata = Metadata::new();
        metadata.insert("x-private", "test-value").expect("value");
        assert!(!metadata.get_raw("x-private").expect("raw").is_sensitive());
        metadata.mark_sensitive("x-private");
        assert!(metadata.is_sensitive("x-private"));

        let raw = metadata.get_raw("X-PRIVATE").expect("raw");
        assert_eq!(raw.as_bytes(), b"test-value");
        assert!(!raw.is_sensitive());
        assert!(!format!("{metadata:?}").contains("test-value"));
    }

    #[test]
    fn first_reads_do_not_skip_invalid_values() {
        let mut raw = HeaderMap::new();
        raw.append(
            HeaderName::from_static("x-text"),
            HeaderValue::from_bytes(&[0xff]).expect("opaque HTTP header"),
        );
        raw.append(
            HeaderName::from_static("x-text"),
            HeaderValue::from_static("visible"),
        );
        raw.append(
            HeaderName::from_static("x-data-bin"),
            HeaderValue::from_static("!"),
        );
        raw.append(
            HeaderName::from_static("x-data-bin"),
            HeaderValue::from_static("AQ"),
        );
        let metadata = Metadata::from_headers(&raw);
        assert_eq!(metadata.get("x-text"), None);
        assert!(!metadata.contains("x-text"));
        assert_eq!(
            metadata.get_all("x-text").collect::<Vec<_>>(),
            vec!["visible"]
        );
        assert_eq!(metadata.get_bin("x-data-bin"), None);
        assert!(!metadata.contains_bin("x-data-bin"));
        assert_eq!(
            metadata.get_all_bin("x-data-bin").collect::<Vec<_>>(),
            vec![vec![1]]
        );

        // Tonic retains both typed values and reports the malformed value
        // only when it is decoded; pbrs skips it in the decoded iterator.
        #[cfg(feature = "tonic")]
        {
            let theirs = tonic::metadata::MetadataMap::from_headers(raw.clone());
            let values = theirs.get_all_bin("x-data-bin");
            let decoded = values
                .iter()
                .map(|value| value.to_bytes())
                .collect::<Vec<_>>();
            assert_eq!(decoded.len(), 2);
            assert!(decoded[0].is_err());
            assert_eq!(decoded[1].as_ref().expect("valid").as_ref(), &[1]);
        }
    }

    #[test]
    fn ascii_and_bin_are_separate_namespaces() {
        let mut md = Metadata::new();
        md.insert("a", "1").expect("ascii");
        md.insert_bin("b-bin", [7u8, 8]).expect("bin");
        assert_eq!(md.get("A"), Some("1"));
        assert_eq!(md.get_bin("B-Bin").as_deref(), Some(&[7u8, 8][..]));
        assert!(md.insert("c-bin", "x").is_err());
        assert!(md.insert_bin("d", [0u8]).is_err());
    }

    #[test]
    fn reserved_names_fold_only_ascii_letters() {
        for key in [
            "grpc-",
            "connection",
            "content-type",
            "proxy-connection",
            "transfer-encoding",
        ] {
            let mut bytes = key.as_bytes().to_vec();
            for (i, original) in key.bytes().enumerate() {
                for b in 0..=127 {
                    bytes[i] = b;
                    let input = std::str::from_utf8(&bytes).expect("ASCII");
                    assert_eq!(
                        super::is_reserved(input),
                        input.starts_with(':') || key.eq_ignore_ascii_case(input),
                        "{input:?}"
                    );
                }
                bytes[i] = original;
            }
        }
        assert!(!super::is_reserved("gℝpc-status"));
    }

    #[test]
    fn reserved_names_are_case_insensitive_and_do_not_hide_similar_keys() {
        let mut md = Metadata::new();
        for key in [
            ":path",
            "GRPC-Status",
            "grpc-",
            "Content-Type",
            "content-LENGTH",
            "TE",
            "CONNECTION",
            "Keep-Alive",
            "Proxy-Connection",
            "Transfer-Encoding",
            "Upgrade",
            "HOST",
        ] {
            assert!(super::is_reserved(key), "{key}");
            assert!(md.insert(key, "v").is_err(), "{key}");
        }
        assert!(md.insert_bin("gRpC-test-bin", b"value").is_err());
        assert!(md.map.is_none());
        for key in [
            "grpc",
            "grpcx",
            "content",
            "connection-id",
            "Telemetry",
            "Host-ID",
            "key",
            "Proxy",
            "Transfer",
            "User-Agent",
        ] {
            md.insert(key, "v").expect("application key");
            assert_eq!(md.get(&key.to_ascii_uppercase()), Some("v"), "{key}");
        }
    }

    #[test]
    fn reserved_keys_are_invisible() {
        let mut raw = HeaderMap::new();
        raw.insert(
            HeaderName::from_static("content-type"),
            HeaderValue::from_static("application/grpc"),
        );
        raw.insert(
            HeaderName::from_static("grpc-status"),
            HeaderValue::from_static("0"),
        );
        raw.insert(
            HeaderName::from_static("grpc-status-details-bin"),
            HeaderValue::from_static("CAU"),
        );
        raw.insert(
            HeaderName::from_static("x-real"),
            HeaderValue::from_static("v"),
        );
        let md = Metadata::from_headers(&raw);
        assert!(!md.is_empty());
        assert_eq!(md.len(), 1);
        assert_eq!(md.get("content-type"), None);
        assert_eq!(md.get("grpc-status"), None);
        assert_eq!(md.get_bin("grpc-status-details-bin"), None);
        assert_eq!(md.get("x-real"), Some("v"));
        let shown = format!("{md:?}");
        assert!(shown.contains("x-real"), "{shown}");
        assert!(!shown.contains("grpc-status"), "{shown}");
        assert!(!shown.contains("content-type"), "{shown}");

        let mut out = HeaderMap::new();
        md.write_to(&mut out).expect("write");
        assert_eq!(out.len(), 1);
        assert!(out.contains_key("x-real"));
    }

    #[test]
    fn only_reserved_keys_reads_as_empty() {
        let mut raw = HeaderMap::new();
        raw.insert(
            HeaderName::from_static("content-type"),
            HeaderValue::from_static("application/grpc"),
        );
        assert!(Metadata::from_headers(&raw).is_empty());
    }

    #[test]
    fn repeated_keys_accumulate() {
        let mut md = Metadata::new();
        md.insert("k", "1").expect("first");
        md.insert("k", "2").expect("second");
        assert_eq!(md.len(), 2);
        assert_eq!(md.get("k"), Some("1"));
        let values: Vec<_> = md.iter().collect();
        assert_eq!(values, vec![("k", "1"), ("k", "2")]);
        assert_eq!(md.get_all("k").collect::<Vec<_>>(), vec!["1", "2"]);
        assert_eq!(md.get_all("K").collect::<Vec<_>>(), vec!["1", "2"]);
        assert_eq!(md.get_all("missing").count(), 0);
    }

    #[test]
    fn first_value_lookup_accepts_case_and_invalid_names() {
        let mut md = Metadata::new();
        md.insert("x-request-id", "first").expect("first");
        md.insert("x-request-id", "second").expect("second");
        md.insert_bin("x-trace-bin", [0xde, 0xad]).expect("binary");
        md.insert_bin("x-trace-bin", [0xbe, 0xef])
            .expect("repeated binary");
        for key in ["x-request-id", "X-Request-ID", "X-REQUEST-ID"] {
            assert_eq!(md.get(key), Some("first"));
            assert_eq!(md.get_all(key).next(), Some("first"));
        }
        for key in ["x-trace-bin", "X-Trace-Bin", "X-TRACE-BIN"] {
            assert_eq!(md.get_bin(key).as_deref(), Some(&[0xde, 0xad][..]));
            assert_eq!(
                md.get_all_bin(key).next().as_deref(),
                Some(&[0xde, 0xad][..])
            );
        }
        for key in [
            "",
            "invalid key",
            "invalid\0key",
            "étag",
            "grpc-status",
            "GRPC-STATUS",
            "x-missing",
            "x-missing-bin",
        ] {
            assert_eq!(md.get(key), None);
            assert_eq!(md.get_bin(key), None);
        }

        // Exercise long custom header names after growing the header map.
        for i in 0..96 {
            md.insert(format!("x-fill-{i}"), "value").expect("fill");
        }
        for len in [8, 60, 64, 128, 1024, 16000] {
            let key = format!("x-{}", "a".repeat(len));
            let upper = key.to_ascii_uppercase();
            md.insert(&key, "long").expect("long name");
            assert_eq!(md.get(&key), Some("long"));
            assert_eq!(md.get(&upper), Some("long"));
            assert_eq!(md.get_all(&upper).next(), Some("long"));

            let bin_key = format!("x-{}-bin", "b".repeat(len));
            let bin_upper = bin_key.to_ascii_uppercase();
            md.insert_bin(&bin_key, [1, 2, 3])
                .expect("long binary name");
            assert_eq!(md.get_bin(&bin_key).as_deref(), Some(&[1, 2, 3][..]));
            assert_eq!(md.get_bin(&bin_upper).as_deref(), Some(&[1, 2, 3][..]));
        }
        let too_long = format!("x-{}", "a".repeat(65536));
        assert_eq!(md.get(&too_long), None);
        assert_eq!(md.get_bin(&too_long), None);
    }

    #[test]
    fn get_all_bin_yields_repeated_values() {
        let mut md = Metadata::new();
        md.insert_bin("blob-bin", [1u8]).expect("first");
        md.insert_bin("blob-bin", [2u8]).expect("second");
        assert_eq!(md.get_bin("blob-bin").as_deref(), Some(&[1u8][..]));
        assert_eq!(
            md.get_all_bin("blob-bin").collect::<Vec<_>>(),
            vec![vec![1u8], vec![2u8]]
        );
        assert_eq!(md.get_all_bin("missing-bin").count(), 0);
    }

    #[test]
    fn get_all_hides_reserved_keys() {
        let mut raw = HeaderMap::new();
        raw.append(
            HeaderName::from_static("grpc-status"),
            HeaderValue::from_static("5"),
        );
        raw.append(
            HeaderName::from_static("grpc-status"),
            HeaderValue::from_static("14"),
        );
        raw.append(
            HeaderName::from_static("grpc-status-details-bin"),
            HeaderValue::from_static("CAU"),
        );
        let md = Metadata::from_headers(&raw);
        assert_eq!(md.get_all("grpc-status").count(), 0);
        assert_eq!(md.get_all_bin("grpc-status-details-bin").count(), 0);
        assert!(!md.contains("grpc-status"));
        assert!(!md.contains_bin("grpc-status-details-bin"));
    }

    #[test]
    fn contains_matches_get() {
        let mut md = Metadata::new();
        md.insert("x-tenant", "acme").expect("ascii");
        md.insert_bin("x-trace-bin", [0xdeu8, 0xad]).expect("bin");
        assert!(md.contains("X-Tenant"));
        assert!(md.contains_bin("x-trace-bin"));
        assert!(!md.contains("missing"));
        assert!(!md.contains_bin("missing-bin"));
        assert!(!md.contains("grpc-timeout"));
        assert!(!md.contains_bin("grpc-status-details-bin"));
    }

    #[test]
    fn remove_drops_user_keys_and_ignores_reserved() {
        let mut md = Metadata::new();
        md.insert("x-trace", "a").expect("ascii");
        md.insert_bin("x-blob-bin", [1u8]).expect("bin");
        assert!(md.remove("x-trace"));
        assert!(!md.remove("x-trace"));
        assert_eq!(md.get("x-trace"), None);
        assert!(md.remove_bin("x-blob-bin"));
        assert_eq!(md.get_bin("x-blob-bin"), None);
        assert!(md.insert("grpc-status", "5").is_err());
        assert!(!md.remove("grpc-status"));
    }

    #[test]
    fn remove_preserves_case_validation_mutation_and_clone_semantics() {
        let mut md = Metadata::new();
        for key in ["", "bad NAME", "x-é", "GRPC-STATUS", "x-wrong-BIN"] {
            assert!(!md.remove(key), "{key:?}");
        }
        for key in [
            "",
            "bad NAME-BIN",
            "x-é-BIN",
            "GRPC-STATUS-DETAILS-BIN",
            "x-wrong",
        ] {
            assert!(!md.remove_bin(key), "{key:?}");
        }
        assert!(!md.is_mutated());

        let mut ascii_absent = md.clone();
        let mut binary_absent = md.clone();
        assert!(!ascii_absent.remove("X-Missing"));
        assert!(!binary_absent.remove_bin("X-Missing-BIN"));
        assert!(ascii_absent.is_mutated() && binary_absent.is_mutated());
        assert!(!md.is_mutated());

        md.insert("x-trace", "first").expect("first ASCII value");
        md.insert("x-trace", "second").expect("second ASCII value");
        md.insert_bin("x-blob-bin", [1])
            .expect("first binary value");
        md.insert_bin("x-blob-bin", [2])
            .expect("second binary value");
        let original = md.clone();
        assert!(!md.remove("X-Blob-BIN"));
        assert!(!md.remove_bin("X-Trace"));
        assert!(md.remove("X-TrAcE"));
        assert!(md.remove_bin("X-BlOb-BiN"));
        assert!(!md.remove("x-trace"));
        assert!(!md.remove_bin("x-blob-bin"));
        assert!(md.is_empty());
        assert_eq!(original.get_all("x-trace").count(), 2);
        assert_eq!(original.get_all_bin("x-blob-bin").count(), 2);

        let long_ascii = format!("x-{}", "A".repeat(1024));
        let long_bin = format!("{long_ascii}-BIN");
        md.insert(&long_ascii, "v").expect("long ASCII name");
        md.insert_bin(&long_bin, [3]).expect("long binary name");
        assert!(md.remove(&long_ascii));
        assert!(md.remove_bin(&long_bin));
    }

    #[test]
    fn insert_rejects_reserved_keys() {
        let mut md = Metadata::new();
        assert!(md.insert("grpc-timeout", "1S").is_err());
        assert!(md.insert("GRPC-previous-rpc-attempts", "1").is_err());
        assert!(md.insert("grpc-foo", "x").is_err());
        assert!(md.insert("content-type", "application/grpc").is_err());
        assert!(md.insert("connection", "close").is_err());
        assert!(md.insert("host", "evil").is_err());
        assert!(md.insert_bin("grpc-status-details-bin", [1u8]).is_err());
        assert!(md.insert_bin("grpc-retry-pushback-ms", [1u8]).is_err());
        assert!(md.is_empty());
    }

    #[test]
    fn keys_lists_unique_user_names() {
        let mut md = Metadata::new();
        md.insert("x-tenant", "acme").expect("ascii");
        md.insert("x-tenant", "other").expect("repeat");
        md.insert_bin("x-trace-bin", [1u8]).expect("bin");
        assert_eq!(
            md.keys().collect::<Vec<_>>(),
            vec!["x-tenant", "x-trace-bin"]
        );

        let mut raw = HeaderMap::new();
        raw.insert(
            HeaderName::from_static("grpc-status"),
            HeaderValue::from_static("0"),
        );
        raw.insert(
            HeaderName::from_static("content-type"),
            HeaderValue::from_static("application/grpc"),
        );
        raw.insert(
            HeaderName::from_static("x-real"),
            HeaderValue::from_static("v"),
        );
        let md = Metadata::from_headers(&raw);
        assert_eq!(md.keys().collect::<Vec<_>>(), vec!["x-real"]);
        assert!(Metadata::new().keys().next().is_none());
    }

    #[test]
    fn clear_drops_user_entries() {
        let mut md = Metadata::new();
        md.insert("x-tenant", "acme").expect("ascii");
        md.insert_bin("x-trace-bin", [1u8]).expect("bin");
        md.clear();
        assert!(md.is_empty());
        assert_eq!(md.len(), 0);
        assert!(md.keys().next().is_none());

        let mut raw = HeaderMap::new();
        raw.insert(
            HeaderName::from_static("grpc-status"),
            HeaderValue::from_static("0"),
        );
        raw.insert(
            HeaderName::from_static("x-real"),
            HeaderValue::from_static("v"),
        );
        let mut md = Metadata::from_headers(&raw);
        md.clear();
        assert!(md.is_empty());
        assert_eq!(md.get("x-real"), None);
        assert_eq!(md.get("grpc-status"), None);
    }

    #[test]
    fn merge_appends_user_entries_and_skips_reserved() {
        let mut src = HeaderMap::new();
        src.insert(
            HeaderName::from_static("grpc-status"),
            HeaderValue::from_static("5"),
        );
        src.insert(
            HeaderName::from_static("x-from"),
            HeaderValue::from_static("a"),
        );
        src.append(
            HeaderName::from_static("x-from"),
            HeaderValue::from_static("b"),
        );
        src.insert(
            HeaderName::from_static("blob-bin"),
            HeaderValue::from_static("AQ"),
        );
        let src = Metadata::from_headers(&src);

        let mut dst = Metadata::new();
        dst.insert("x-from", "keep").expect("existing");
        dst.merge(&src);
        assert_eq!(
            dst.get_all("x-from").collect::<Vec<_>>(),
            vec!["keep", "a", "b"]
        );
        assert_eq!(dst.get_bin("blob-bin").as_deref(), Some(&[1u8][..]));
        assert_eq!(dst.get_all("grpc-status").count(), 0);
        assert_eq!(src.get("x-from"), Some("a"));
    }

    #[test]
    fn checked_merge_keeps_both_sets_of_sensitive_keys() {
        let mut response = Metadata::new();
        response.mark_sensitive("x-response");
        let mut status = Metadata::new();
        status.mark_sensitive("x-status");
        response.try_merge(&status).expect("merge");
        assert!(response.is_sensitive("x-response"));
        assert!(response.is_sensitive("x-status"));
    }

    #[test]
    fn set_replaces_existing_values() {
        let mut md = Metadata::new();
        md.insert("x-id", "a").expect("first");
        md.insert("x-id", "b").expect("second");
        assert_eq!(md.len(), 2);
        md.set("x-id", "c").expect("replace");
        assert_eq!(md.get("x-id"), Some("c"));
        assert_eq!(md.get_all("x-id").collect::<Vec<_>>(), vec!["c"]);
        assert_eq!(md.len(), 1);
        md.insert("x-id", "d").expect("append after set");
        assert_eq!(md.get_all("x-id").collect::<Vec<_>>(), vec!["c", "d"]);
    }

    #[test]
    fn set_bin_replaces_existing_values() {
        let mut md = Metadata::new();
        md.insert_bin("x-token-bin", b"aa").expect("first");
        md.insert_bin("x-token-bin", b"bb").expect("second");
        assert_eq!(md.len(), 2);
        md.set_bin("x-token-bin", b"cc").expect("replace");
        assert_eq!(md.get_bin("x-token-bin").as_deref(), Some(&b"cc"[..]));
        assert_eq!(
            md.get_all_bin("x-token-bin").collect::<Vec<_>>(),
            vec![b"cc".to_vec()]
        );
        assert_eq!(md.len(), 1);
        md.insert_bin("x-token-bin", b"dd")
            .expect("append after set");
        assert_eq!(
            md.get_all_bin("x-token-bin").collect::<Vec<_>>(),
            vec![b"cc".to_vec(), b"dd".to_vec()]
        );
    }

    #[test]
    fn set_rejects_reserved_and_leaves_map() {
        let mut md = Metadata::new();
        md.insert("x-ok", "v").expect("seed");
        assert!(md.set("grpc-status", "0").is_err());
        assert!(md.set("x-token-bin", "ascii").is_err());
        assert!(md.set("x-ok", "line\nbreak").is_err());
        assert!(md.set_bin("authorization", b"x").is_err());
        assert!(md.set_bin("x-ok", b"x").is_err());
        assert_eq!(md.len(), 1);
        assert_eq!(md.get("x-ok"), Some("v"));
    }

    #[test]
    fn retain_keeps_matching_keys() {
        let mut md = Metadata::new();
        md.insert("x-keep", "a").expect("ascii");
        md.insert("x-keep", "b").expect("repeat");
        md.insert("y-drop", "c").expect("other");
        md.insert_bin("x-trace-bin", [1u8]).expect("bin");
        md.retain(|k| k.starts_with("x-"));
        assert_eq!(md.get_all("x-keep").collect::<Vec<_>>(), vec!["a", "b"]);
        assert_eq!(md.get("y-drop"), None);
        assert_eq!(md.get_bin("x-trace-bin").as_deref(), Some(&[1u8][..]));
        assert_eq!(md.keys().collect::<Vec<_>>(), vec!["x-keep", "x-trace-bin"]);
    }

    #[test]
    fn retain_drops_reserved_names() {
        let mut raw = HeaderMap::new();
        raw.insert(
            HeaderName::from_static("grpc-status"),
            HeaderValue::from_static("0"),
        );
        raw.insert(
            HeaderName::from_static("x-ok"),
            HeaderValue::from_static("v"),
        );
        let mut md = Metadata::from_headers(&raw);
        md.retain(|_| true);
        assert_eq!(md.get("x-ok"), Some("v"));
        assert_eq!(md.get("grpc-status"), None);
        md.retain(|_| false);
        assert!(md.is_empty());
        assert_eq!(md.len(), 0);
    }

    #[test]
    fn iterators_split_by_suffix() {
        let mut md = Metadata::new();
        md.insert("plain", "v").expect("ascii");
        md.insert_bin("blob-bin", b"raw").expect("bin");
        assert_eq!(md.iter().collect::<Vec<_>>(), vec![("plain", "v")]);
        let bins: Vec<_> = md.iter_bin().collect();
        assert_eq!(bins, vec![("blob-bin", b"raw".to_vec())]);
    }

    #[test]
    fn joined_binary_fields_preserve_logical_values() {
        let mut raw = HeaderMap::new();
        raw.append("blob-bin", HeaderValue::from_static("AQ==, Ag,,!"));
        raw.append("blob-bin", HeaderValue::from_static("Aw"));
        raw.append("plain", HeaderValue::from_static("AQ,Ag"));
        let md = Metadata::from_headers(&raw);
        let values = vec![vec![1], vec![2], vec![], vec![3]];
        assert_eq!(md.get_bin("BLOB-BIN"), Some(vec![1]));
        assert_eq!(md.get_all_bin("Blob-Bin").collect::<Vec<_>>(), values);
        assert_eq!(md.iter_bin().map(|(_, v)| v).collect::<Vec<_>>(), values);
        assert_eq!(md.get_bin("plain"), None);
        assert_eq!(md.get("blob-bin"), Some("AQ==, Ag,,!"));
    }

    #[test]
    fn padded_and_unpadded_bin_values_decode() {
        let mut raw = HeaderMap::new();
        raw.insert(
            HeaderName::from_static("a-bin"),
            HeaderValue::from_static("AA"),
        );
        raw.insert(
            HeaderName::from_static("b-bin"),
            HeaderValue::from_static("AA=="),
        );
        let md = Metadata::from_headers(&raw);
        assert_eq!(md.get_bin("a-bin").as_deref(), Some(&[0u8][..]));
        assert_eq!(md.get_bin("b-bin").as_deref(), Some(&[0u8][..]));
    }

    #[test]
    fn malformed_padding_and_noncanonical_trailing_bits_are_rejected() {
        for invalid in ["AQ=", "AQ===", "A=AA", "AR==", "AR", "AQI==", "AQJ="] {
            assert_eq!(super::decode_base64(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn opted_in_debug_does_not_print_non_ascii_header_bytes() {
        let mut raw = HeaderMap::new();
        raw.insert(
            HeaderName::from_static("x-opaque"),
            HeaderValue::from_bytes(&[0xff, 0x80]).expect("opaque HTTP header"),
        );
        let metadata = Metadata::from_headers(&raw);
        let config = crate::telemetry::DiagnosticConfig::new()
            .with_consent(true)
            .with_metadata_values(true);
        let shown = format!("{:?}", metadata.safe_debug(&config));
        assert!(
            shown.contains("\"x-opaque\": \"[NON-ASCII VALUE]\""),
            "{shown}"
        );
    }

    #[test]
    fn diagnostic_key_names_are_bounded_even_when_values_are_opted_in() {
        let mut metadata = Metadata::new();
        let key = format!("x-{}", "k".repeat(320));
        metadata.insert(&key, "opaque-marker").expect("long header");
        let expected = format!("{}... [TRUNCATED]", &key[..super::MAX_DIAGNOSTIC_KEY_BYTES]);
        let ordinary = format!("{metadata:?}");
        assert!(ordinary.contains(&format!("{expected:?}: \"[REDACTED]\"")));
        assert!(!ordinary.contains(&key));
        assert!(!ordinary.contains("opaque-marker"));

        let config = crate::telemetry::DiagnosticConfig::new()
            .with_consent(true)
            .with_metadata_values(true);
        let opted_in = format!("{:?}", metadata.safe_debug(&config));
        assert!(opted_in.contains(&format!("{expected:?}: \"opaque-marker\"")));
        assert!(!opted_in.contains(&key));
        assert_eq!(metadata.get(&key), Some("opaque-marker"));
    }

    #[test]
    fn invalid_keys_and_values_are_rejected() {
        let mut md = Metadata::new();
        assert!(md.insert("bad key", "v").is_err());
        assert!(md.insert("k", "line\nbreak").is_err());
    }
}
