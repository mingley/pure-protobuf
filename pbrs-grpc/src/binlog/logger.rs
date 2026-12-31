//! Loggers: method filtering, size caps, masking, and event emission.
//!
//! [`BinaryLogger`] owns the filter, the sink, and the call-id counter.
//! [`BinaryLogger::start_call`] resolves one RPC against the filter and
//! hands back a [`CallLogger`] that numbers that call's entries. Taps on
//! the call paths hold the `CallLogger` by value (`None` when the method
//! is not logged, so disabled logging is one branch).
//!
//! # Metadata policy
//!
//! A16 includes each received `grpc-trace-bin` value in full, outside the
//! header budget. Application metadata hides reserved `grpc-` keys and
//! cannot forward them to a subsequent call. Transport keys (`user-agent`,
//! `content-encoding`, `lb-token`) are omitted on both sides, and
//! credential headers are omitted too (`authorization` everywhere,
//! `proxy-authorization` on the client). Everything else that
//! [`Metadata::is_sensitive`] (or a custom [`Metadata::mark_sensitive`]
//! key) flags is emitted with its value replaced by `[REDACTED]`, per the
//! OB-03 default; [`BinaryLogger::allow_sensitive_values`] opts out with
//! explicit consent.
//!
//! [`Metadata`]: crate::metadata::Metadata
#![allow(
    clippy::disallowed_types,
    reason = "one short std Mutex guards the pending peer, never held over callbacks or await"
)]

use super::entry::{
    Address, AddressType, ClientHeader, EventType, GrpcLogEntry, LoggedMessage, Logger, Payload,
    ServerHeader, Trailer,
};
use super::filter::{BinaryLogFilter, Cap, FilterError, Rule};
use super::sink::{LogRecord, Sink};
use crate::metadata::Metadata;
use crate::status::{Code, Status};
use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, SystemTime};

/// Marker replacing a masked metadata value.
const REDACTED: &[u8] = b"[REDACTED]";

/// Owns binary-log configuration and hands out per-call loggers.
#[derive(Debug)]
pub struct BinaryLogger {
    filter: BinaryLogFilter,
    sink: Arc<dyn Sink>,
    next_call_id: AtomicU64,
    mask_sensitive: bool,
}

impl BinaryLogger {
    /// Log per `filter`, emitting to `sink`. Call ids start at 1.
    ///
    /// Sensitive metadata values are masked by default; see
    /// [`Self::allow_sensitive_values`].
    #[must_use]
    pub fn new(filter: BinaryLogFilter, sink: Arc<dyn Sink>) -> Self {
        Self {
            filter,
            sink,
            next_call_id: AtomicU64::new(1),
            mask_sensitive: true,
        }
    }

    /// Build from `GRPC_BINARY_LOG_FILTER`, emitting to `sink`.
    ///
    /// Returns `None` when the variable is unset or blank (logging stays
    /// off) and an error when it is malformed — the caller must refuse to
    /// start logging, per A16.
    pub fn from_env(sink: Arc<dyn Sink>) -> Result<Option<Self>, FilterError> {
        let value = std::env::var("GRPC_BINARY_LOG_FILTER").unwrap_or_default();
        if value.trim().is_empty() {
            return Ok(None);
        }
        Ok(Some(Self::new(BinaryLogFilter::parse(&value)?, sink)))
    }

    /// Log sensitive metadata values raw instead of masking them.
    ///
    /// This is the explicit-consent escape hatch for the OB-03 default:
    /// `authorization` stays omitted (A16), but cookies, `-bin` values,
    /// tokens, and custom sensitive keys are recorded as sent. Only use it
    /// on non-production traffic or a sink with matching access controls.
    #[must_use]
    pub fn allow_sensitive_values(mut self) -> Self {
        self.mask_sensitive = false;
        self
    }

    /// Start logging one call to `path` (`/<service>/<method>`).
    ///
    /// Returns `None` when the filter excludes the method, in which case
    /// the caller logs nothing for the call.
    #[must_use]
    pub fn start_call(&self, path: &str, logger: Logger) -> Option<CallLogger> {
        let rule = self.filter.resolve(path)?;
        let call_id = self.next_call_id.fetch_add(1, Ordering::Relaxed);
        Some(CallLogger {
            inner: Arc::new(CallState {
                sink: self.sink.clone(),
                rule,
                logger,
                call_id,
                sequence: AtomicU64::new(1),
                peer: std::sync::Mutex::new(PendingPeer::Explicit(None)),
                peer_logged: AtomicBool::new(false),
                request_header_logged: AtomicBool::new(false),
                request_half_closed: Once::new(),
                streaming_cancel_logged: AtomicBool::new(false),
                streaming_sender_failed: AtomicBool::new(false),
                mask_sensitive: self.mask_sensitive,
            }),
            meter: None,
        })
    }
}

/// Logs one call's entries. Cheap to clone; sequence ids stay ordered.
#[derive(Clone, Debug)]
pub struct CallLogger {
    inner: Arc<CallState>,
    /// Counts message bytes for one attempt. See [`Self::metered`].
    meter: Option<Arc<crate::telemetry::ByteMeter>>,
}

#[derive(Debug)]
struct NoSink;

impl Sink for NoSink {
    fn emit(&self, _: &LogRecord) {}
}

/// State for a logger that only counts bytes. The empty rule skips headers
/// and messages, and every one-shot event counts as already logged.
fn silent() -> Arc<CallState> {
    static STATE: std::sync::OnceLock<Arc<CallState>> = std::sync::OnceLock::new();
    Arc::clone(STATE.get_or_init(|| {
        let request_half_closed = Once::new();
        request_half_closed.call_once(|| {});
        Arc::new(CallState {
            sink: Arc::new(NoSink),
            rule: Rule {
                headers: None,
                messages: None,
            },
            logger: Logger::Unknown,
            call_id: 0,
            sequence: AtomicU64::new(1),
            peer: std::sync::Mutex::new(PendingPeer::Explicit(None)),
            peer_logged: AtomicBool::new(true),
            request_header_logged: AtomicBool::new(true),
            request_half_closed,
            streaming_cancel_logged: AtomicBool::new(true),
            streaming_sender_failed: AtomicBool::new(false),
            mask_sensitive: true,
        })
    }))
}

#[derive(Debug)]
struct CallState {
    sink: Arc<dyn Sink>,
    rule: Rule,
    logger: Logger,
    call_id: u64,
    sequence: AtomicU64,
    peer: std::sync::Mutex<PendingPeer>,
    peer_logged: AtomicBool,
    request_header_logged: AtomicBool,
    request_half_closed: Once,
    streaming_cancel_logged: AtomicBool,
    streaming_sender_failed: AtomicBool,
    mask_sensitive: bool,
}

// A sequential policy can discard a trailers-only rejection. The Status
// already owns the received metadata and details. Keep only the source of
// the candidate trailer until the policy selects or discards this attempt.
#[derive(Debug)]
enum PendingPeer {
    Explicit(Option<Address>),
    Sequential(Option<(Code, Option<SocketAddr>)>),
}

fn log_address(peer: SocketAddr) -> Address {
    match peer {
        SocketAddr::V4(addr) => Address {
            addr_type: AddressType::Ipv4,
            address: addr.ip().to_string(),
            ip_port: u32::from(addr.port()),
        },
        SocketAddr::V6(addr) => Address {
            addr_type: AddressType::Ipv6,
            address: addr.ip().to_string(),
            ip_port: u32::from(addr.port()),
        },
    }
}

impl CallLogger {
    /// Count the messages of one attempt while logging to `log`, if any.
    /// Every body reader and upload writer already carries the logger.
    pub(crate) fn metered(log: Option<&Self>, meter: Arc<crate::telemetry::ByteMeter>) -> Self {
        Self {
            inner: log.map_or_else(silent, |log| Arc::clone(&log.inner)),
            meter: Some(meter),
        }
    }

    /// Whether this writes a log at all, rather than only counting bytes.
    pub(crate) fn logs(&self) -> bool {
        self.inner.call_id != 0
    }

    /// Record the peer address for the first incoming event.
    ///
    /// A server logger attaches it to the client header; a client logger
    /// to the server header, or to the trailer when the response is
    /// trailers-only. Later events never repeat it.
    pub fn set_peer(&self, peer: SocketAddr) {
        *self.inner.peer.lock().unwrap_or_else(|e| e.into_inner()) =
            PendingPeer::Explicit(Some(log_address(peer)));
    }

    pub(crate) fn defer_retry_trailers(&self) {
        *self.inner.peer.lock().unwrap_or_else(|e| e.into_inner()) = PendingPeer::Sequential(None);
    }

    // None discards the attempt before backoff, including when cancellation
    // or a deadline prevents the replacement from ever reaching the wire.
    pub(crate) fn resolve_retry_trailer(&self, selected: Option<&Status>) {
        if self.inner.rule.headers.is_none() || self.inner.peer_logged.load(Ordering::Relaxed) {
            return;
        }
        let pending = {
            let mut slot = self.inner.peer.lock().unwrap_or_else(|e| e.into_inner());
            match &mut *slot {
                PendingPeer::Sequential(pending) => pending.take(),
                PendingPeer::Explicit(_) => return,
            }
        };
        if let (Some(status), Some((code, peer))) = (selected, pending) {
            if status.is_peer_error() && status.code() == code {
                self.emit_trailer(status.metadata(), status, || peer);
            }
        }
    }

    // Sequential retries share a logical request. Keep the cancellation guard
    // on each open, but report only the first header. Concurrent hedges
    // instead claim the one guard in RpcCancel::begin_hedge_header.
    pub(crate) fn log_sequential_header(
        &self,
        md: &Metadata,
        method: &str,
        authority: &str,
        timeout: Option<Duration>,
    ) {
        if !self
            .inner
            .request_header_logged
            .swap(true, Ordering::Relaxed)
        {
            self.log_client_header(md, method, authority, timeout);
        }
    }

    // A refused stream can fail before sending the request. Only a successful
    // end-of-stream write closes the request for logging purposes.
    pub(crate) fn request_half_closed(&self) -> bool {
        self.inner.request_half_closed.is_completed()
    }

    // Reserve consecutive IDs before any sibling can observe a finished
    // write. Run no sink or payload processing inside call_once.
    fn reserve_close(&self, count: u64) -> Option<u64> {
        let mut first = None;
        self.inner.request_half_closed.call_once(|| {
            first = Some(self.inner.sequence.fetch_add(count, Ordering::Relaxed));
        });
        first
    }

    pub(crate) fn log_sequential_half_close(&self) {
        if let Some(id) = self.reserve_close(1) {
            self.emit_at(id, EventType::ClientHalfClose, None, false, None);
        }
    }

    pub(crate) fn log_hedged_send(&self, frame: &crate::wire::SegFrame) {
        let messages = u64::from(self.inner.rule.messages.is_some());
        let Some(first) = self.reserve_close(messages + 1) else {
            return;
        };
        if messages != 0 {
            self.written_segments_at(
                frame.total_len(),
                frame.segments().map(AsRef::as_ref),
                Some(first),
            );
        }
        self.emit_at(
            first + messages,
            EventType::ClientHalfClose,
            None,
            false,
            None,
        );
    }

    pub(crate) fn reserve_client_header(&self) -> Option<u64> {
        self.inner
            .rule
            .headers
            .map(|_| self.inner.sequence.fetch_add(1, Ordering::Relaxed))
    }

    /// Log a header sent from client to server.
    ///
    /// Emitted only when the rule logs headers. A server logger attaches
    /// the peer set by [`Self::set_peer`].
    pub fn log_client_header(
        &self,
        md: &Metadata,
        method: &str,
        authority: &str,
        timeout: Option<Duration>,
    ) {
        if let Some(id) = self.reserve_client_header() {
            self.log_client_header_at(id, md, method, authority, timeout);
        }
    }

    pub(crate) fn log_client_header_at(
        &self,
        id: u64,
        md: &Metadata,
        method: &str,
        authority: &str,
        timeout: Option<Duration>,
    ) {
        let Some(cap) = self.inner.rule.headers else {
            return;
        };
        let (metadata, truncated) = self.metadata_entries(md, cap, Logger::Server);
        let peer = self.take_peer(matches!(self.inner.logger, Logger::Server), || None);
        self.emit_at(
            id,
            EventType::ClientHeader,
            Some(Payload::ClientHeader(ClientHeader {
                metadata,
                method_name: method.to_owned(),
                authority: authority.to_owned(),
                timeout,
            })),
            truncated,
            peer,
        );
    }

    /// Log a header sent from server to client.
    ///
    /// Emitted only when the rule logs headers. A client logger attaches
    /// the peer set by [`Self::set_peer`].
    pub fn log_server_header(&self, md: &Metadata) {
        self.log_server_header_from(md, || None);
    }

    pub(crate) fn log_server_header_from(
        &self,
        md: &Metadata,
        peer: impl FnOnce() -> Option<SocketAddr>,
    ) {
        let Some(cap) = self.inner.rule.headers else {
            return;
        };
        let (metadata, truncated) = self.metadata_entries(md, cap, Logger::Client);
        let peer = self.take_peer(matches!(self.inner.logger, Logger::Client), peer);
        self.emit(
            EventType::ServerHeader,
            Some(Payload::ServerHeader(ServerHeader { metadata })),
            truncated,
            peer,
        );
    }

    /// Log message bytes read from the peer: a client message on a server
    /// logger, a server message on a client logger.
    ///
    /// Emitted only when the rule logs messages. `payload` is the exact
    /// frame payload as transmitted (still compressed when the
    /// Compressed-Flag was set).
    pub fn log_read(&self, payload: &[u8]) {
        if let Some(meter) = &self.meter {
            meter.received(payload.len());
        }
        let event = match self.inner.logger {
            Logger::Server => EventType::ClientMessage,
            _ => EventType::ServerMessage,
        };
        self.log_message(event, payload.len(), std::iter::once(payload), None);
    }

    /// Log one outbound frame's bytes: a server message on a server
    /// logger, a client message on a client logger.
    ///
    /// Emitted only when the rule logs messages. `frame` is one full
    /// gRPC frame (the 5-byte prefix plus payload); the prefix is
    /// stripped and the transmitted payload logged.
    pub fn log_written(&self, frame: &[u8]) {
        self.log_written_segments(frame.len(), std::iter::once(frame));
    }

    pub(crate) fn log_written_frame(&self, frame: &crate::wire::SegFrame) {
        self.log_written_segments(frame.total_len(), frame.segments().map(AsRef::as_ref));
    }

    /// Emit one outbound message, stripping its gRPC prefix once across all segments.
    ///
    /// Only this encoder path counts sent bytes. Single-request calls
    /// count theirs where they start the attempt.
    pub(crate) fn log_upload<'a>(
        &self,
        frame_len: usize,
        segments: impl Iterator<Item = &'a [u8]>,
    ) {
        self.note_sent(frame_len);
        self.log_written_segments(frame_len, segments);
    }

    /// Count one outbound frame without logging it, as for a replayed message.
    pub(crate) fn note_sent(&self, frame_len: usize) {
        if let Some(meter) = &self.meter {
            meter.sent_frame(frame_len);
        }
    }

    /// Emit one outbound message, stripping its gRPC prefix once across all segments.
    pub(crate) fn log_written_segments<'a>(
        &self,
        frame_len: usize,
        segments: impl Iterator<Item = &'a [u8]>,
    ) {
        self.written_segments_at(frame_len, segments, None);
    }

    fn written_segments_at<'a>(
        &self,
        frame_len: usize,
        segments: impl Iterator<Item = &'a [u8]>,
        id: Option<u64>,
    ) {
        let event = match self.inner.logger {
            Logger::Server => EventType::ServerMessage,
            _ => EventType::ClientMessage,
        };
        // Public log_written also accepts a short raw slice as the payload.
        let prefix = if frame_len >= crate::codec::HEADER_LEN {
            crate::codec::HEADER_LEN
        } else {
            0
        };
        let mut skip = prefix;
        let payload = segments.map(move |segment| {
            let count = skip.min(segment.len());
            skip -= count;
            segment.split_at(count).1
        });
        self.log_message(event, frame_len - prefix, payload, id);
    }

    /// Log the client half-close signal.
    pub fn log_half_close(&self) {
        self.emit(EventType::ClientHalfClose, None, false, None);
    }

    /// Log the trailer ending the RPC.
    ///
    /// Emitted only when the rule logs headers. A client logger attaches
    /// a not-yet-logged peer here, which is the trailers-only case.
    pub fn log_trailer(&self, md: &Metadata, status: &Status) {
        self.log_trailer_from(md, status, || None);
    }

    pub(crate) fn log_trailer_from(
        &self,
        md: &Metadata,
        status: &Status,
        peer: impl FnOnce() -> Option<SocketAddr>,
    ) {
        if self.inner.rule.headers.is_some()
            && self.inner.request_header_logged.load(Ordering::Relaxed)
            && !self.inner.peer_logged.load(Ordering::Relaxed)
            && status.is_peer_error()
        {
            let address = peer();
            {
                let mut slot = self.inner.peer.lock().unwrap_or_else(|e| e.into_inner());
                if let PendingPeer::Sequential(pending) = &mut *slot {
                    *pending = Some((status.code(), address));
                    return;
                }
            }
            self.emit_trailer(md, status, || address);
        } else {
            self.emit_trailer(md, status, peer);
        }
    }

    fn emit_trailer(
        &self,
        md: &Metadata,
        status: &Status,
        peer: impl FnOnce() -> Option<SocketAddr>,
    ) {
        let Some(cap) = self.inner.rule.headers else {
            return;
        };
        let (metadata, truncated) = self.metadata_entries(md, cap, Logger::Client);
        let peer = self.take_peer(matches!(self.inner.logger, Logger::Client), peer);
        self.emit(
            EventType::ServerTrailer,
            Some(Payload::Trailer(Trailer {
                metadata,
                status_code: status.code() as u32,
                status_message: status.message().to_owned(),
                status_details: status.details().to_vec(),
            })),
            truncated,
            peer,
        );
    }

    /// Log cancellation: requested by the app on a client logger,
    /// detected on a server logger.
    pub fn log_cancel(&self) {
        self.emit(EventType::Cancel, None, false, None);
    }

    /// Share a single cancellation event between the upload pump and the
    /// existing streaming status paths.
    pub(crate) fn log_streaming_cancel_once(&self) {
        if !self
            .inner
            .streaming_cancel_logged
            .swap(true, Ordering::Relaxed)
        {
            self.log_cancel();
        }
    }

    /// Remember a native sender failure that the ordered upload pump reached.
    pub(crate) fn note_streaming_sender_failure(&self) {
        self.inner
            .streaming_sender_failed
            .store(true, Ordering::Release);
    }

    /// Emit after the failure outcome is selected. Sink panics must not replace
    /// the status supplied by the sender.
    #[allow(
        clippy::mem_forget,
        reason = "a second panic payload may panic when dropped"
    )]
    pub(crate) fn log_pending_streaming_sender_failure(&self) {
        if self.inner.streaming_sender_failed.load(Ordering::Acquire) {
            if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.log_streaming_cancel_once();
            })) {
                // Dropping the caught panic payload can panic. Contain that
                // unwind too, and forget its payload to avoid another drop.
                if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    drop(payload);
                })) {
                    std::mem::forget(payload);
                }
            }
        }
    }

    /// Which side this logger records.
    #[must_use]
    pub fn role(&self) -> Logger {
        self.inner.logger
    }

    /// This call's id. Never zero.
    #[must_use]
    pub fn call_id(&self) -> u64 {
        self.inner.call_id
    }

    fn log_message<'a>(
        &self,
        event: EventType,
        length: usize,
        segments: impl Iterator<Item = &'a [u8]>,
        id: Option<u64>,
    ) {
        let Some(cap) = self.inner.rule.messages else {
            return;
        };
        let limit = match cap {
            Cap::Full => usize::MAX,
            Cap::Bytes(n) => usize::try_from(n).unwrap_or(usize::MAX),
        };
        let cut = limit.min(length);
        let mut data = Vec::with_capacity(cut);
        for segment in segments {
            let count = (cut - data.len()).min(segment.len());
            data.extend_from_slice(segment.split_at(count).0);
            if data.len() == cut {
                break;
            }
        }
        let truncated = cut < length;
        self.emit_at(
            id.unwrap_or_else(|| self.inner.sequence.fetch_add(1, Ordering::Relaxed)),
            event,
            Some(Payload::Message(LoggedMessage {
                length: u32::try_from(length).unwrap_or(u32::MAX),
                data,
            })),
            truncated,
            None,
        );
    }

    /// Charge each complete key and emitted value to this event's budget.
    /// An omitted oversized pair leaves room for later pairs.
    fn metadata_entries(
        &self,
        md: &Metadata,
        cap: Cap,
        receiver: Logger,
    ) -> (Vec<(String, Vec<u8>)>, bool) {
        let mut remaining = match cap {
            Cap::Full => usize::MAX,
            Cap::Bytes(n) => usize::try_from(n).unwrap_or(usize::MAX),
        };
        let client = matches!(self.inner.logger, Logger::Client);
        let mut truncated = false;
        let mut entries = Vec::new();
        for key in md.keys() {
            if omit_key(key, client) {
                continue;
            }
            let masked = self.inner.mask_sensitive && md.is_sensitive(key);
            let mut push = |value: Cow<'_, [u8]>| {
                let value = if masked {
                    Cow::Borrowed(REDACTED)
                } else {
                    value
                };
                let size = key.len() + value.len();
                if size > remaining {
                    truncated = true;
                } else {
                    remaining -= size;
                    entries.push((key.to_owned(), value.into_owned()));
                }
            };
            if key.ends_with("-bin") {
                for bytes in md.get_all_bin(key) {
                    push(Cow::Owned(bytes));
                }
            } else {
                for text in md.get_all(key) {
                    push(Cow::Borrowed(text.as_bytes()));
                }
            }
        }
        // Application code can reuse a received Metadata on another hop.
        // write_to strips reserved keys, so only its incoming log can carry the trace.
        if self.inner.logger == receiver {
            entries.extend(
                md.received_trace_bin()
                    .map(|value| ("grpc-trace-bin".to_owned(), value)),
            );
        }
        (entries, truncated)
    }

    /// Take the pending peer when this event may carry it.
    fn take_peer(
        &self,
        eligible: bool,
        peer: impl FnOnce() -> Option<SocketAddr>,
    ) -> Option<Address> {
        if !eligible || self.inner.peer_logged.swap(true, Ordering::Relaxed) {
            return None;
        }
        // Consult the stream that supplied this event after winning the shared
        // first-event gate. Concurrent attempts never publish an address into
        // a shared slot from which a sibling could subsequently read it.
        if let Some(peer) = peer() {
            return Some(log_address(peer));
        }
        match &mut *self.inner.peer.lock().unwrap_or_else(|e| e.into_inner()) {
            PendingPeer::Explicit(peer) => peer.take(),
            PendingPeer::Sequential(_) => None,
        }
    }

    fn emit(
        &self,
        event: EventType,
        payload: Option<Payload>,
        payload_truncated: bool,
        peer: Option<Address>,
    ) {
        let id = self.inner.sequence.fetch_add(1, Ordering::Relaxed);
        self.emit_at(id, event, payload, payload_truncated, peer);
    }

    fn emit_at(
        &self,
        sequence_id_within_call: u64,
        event: EventType,
        payload: Option<Payload>,
        payload_truncated: bool,
        peer: Option<Address>,
    ) {
        if !self.logs() {
            return;
        }
        let entry = GrpcLogEntry {
            timestamp: SystemTime::now(),
            call_id: self.inner.call_id,
            sequence_id_within_call,
            event,
            logger: self.inner.logger,
            payload,
            payload_truncated,
            peer,
        };
        let bytes = entry.encode();
        self.inner.sink.emit(&LogRecord { entry, bytes });
    }
}

/// Keys the log never records. `grpc-*` and pseudo-headers cannot appear:
/// [`Metadata`] rejects them on insert.
fn omit_key(key: &str, client: bool) -> bool {
    key.eq_ignore_ascii_case("user-agent")
        || key.eq_ignore_ascii_case("content-encoding")
        || key.eq_ignore_ascii_case("lb-token")
        || key.eq_ignore_ascii_case("authorization")
        || (client && key.eq_ignore_ascii_case("proxy-authorization"))
}
