//! Resource caps applied to every RPC.
//!
//! Frame lengths are checked from the 5-byte header before allocating carry
//! buffers. Decompression bounds output reservations and probes one extra
//! byte for overflow. Decoder workspace, codec scratch and allocator overhead
//! are separate costs; these caps do not bound total process memory.
//! See [the threat model](crate#threat-model).

use crate::status::Status;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Default inbound message cap: 4 MiB, matching gRPC's cross-language default.
pub const DEFAULT_MAX_DECODING_MESSAGE_SIZE: usize = 4 * 1024 * 1024;

/// Tracks byte charges against an optional limit.
///
/// The native client and server charge selected outbound frames while sending.
/// A charge can end when data is queued in HTTP/2, before that data is written
/// or freed. Native receive buffers are not charged. This is not a bound on all
/// transport memory or process memory.
///
/// Acquire charges with [`Self::try_acquire`] or [`Self::acquire`]. Dropping or
/// releasing a [`BytePermit`] returns its charge to the tracker.
#[derive(Clone, Debug)]
pub struct ByteBudgetTracker {
    inner: Arc<ByteBudgetInner>,
}

#[derive(Debug)]
struct ByteBudgetInner {
    limit: Option<usize>,
    allocated: AtomicUsize,
    peak_allocated: AtomicUsize,
    active_byte_permit_tokens: AtomicUsize,
    peak_active_byte_permit_tokens: AtomicUsize,
}

// Never publish a wrapped value, including briefly between an overflowing
// add and a rollback. Relaxed ordering is sufficient for independent counts;
// ownership and buffer synchronization are managed by the permit itself.
#[inline]
fn checked_atomic_add(counter: &AtomicUsize, bytes: usize) -> Result<usize, usize> {
    let mut current = counter.load(Ordering::Relaxed);
    loop {
        let Some(next) = current.checked_add(bytes) else {
            return Err(current);
        };
        match counter.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Ok(current),
            Err(actual) => current = actual,
        }
    }
}

impl Default for ByteBudgetTracker {
    fn default() -> Self {
        Self::unlimited()
    }
}

impl ByteBudgetTracker {
    /// Create a new byte budget tracker with an optional limit.
    /// `None` means there is no configured byte limit. Counter overflow can
    /// still reject an acquisition.
    #[must_use]
    pub fn new(limit: Option<usize>) -> Self {
        Self {
            inner: Arc::new(ByteBudgetInner {
                limit,
                allocated: AtomicUsize::new(0),
                peak_allocated: AtomicUsize::new(0),
                active_byte_permit_tokens: AtomicUsize::new(0),
                peak_active_byte_permit_tokens: AtomicUsize::new(0),
            }),
        }
    }

    /// Create a tracker with no configured byte limit.
    #[must_use]
    pub fn unlimited() -> Self {
        Self::new(None)
    }

    /// Create a tracker capped at `limit` bytes.
    #[must_use]
    pub fn with_limit(limit: usize) -> Self {
        Self::new(Some(limit))
    }

    /// The configured byte limit, if any.
    #[must_use]
    pub fn limit(&self) -> Option<usize> {
        self.inner.limit
    }

    /// Bytes currently charged to this budget, including any deliberately forgotten permits.
    #[must_use]
    pub fn allocated(&self) -> usize {
        self.inner.allocated.load(Ordering::SeqCst)
    }

    /// High-water mark of bytes charged to this tracker over its lifetime.
    ///
    /// Exact after acquisitions finish; a concurrent read can briefly precede
    /// an acquiring task's peak update. Includes warmup and earlier calls when
    /// a tracker is reused; it is not process RSS or an interval-specific
    /// memory measurement.
    #[must_use]
    pub fn peak_allocated(&self) -> usize {
        self.inner.peak_allocated.load(Ordering::SeqCst)
    }

    /// Live [`BytePermit`] tokens sharing this tracker, including zero-byte permits.
    ///
    /// This counts byte-budget handles, not HTTP/2 streams, active RPCs,
    /// semaphore slots, allocated bytes, or process memory. Merging permits
    /// on the same tracker reduces the token count without releasing bytes.
    #[must_use]
    pub fn active_byte_permit_tokens(&self) -> usize {
        self.inner.active_byte_permit_tokens.load(Ordering::SeqCst)
    }

    /// Lifetime high-water mark of live byte-permit tokens across clones.
    ///
    /// Exact after acquisitions finish; a concurrent read can briefly precede
    /// an acquiring task's peak update. Includes warmup and earlier calls
    /// when a tracker is reused, not just a benchmark measurement interval.
    #[must_use]
    pub fn peak_active_byte_permit_tokens(&self) -> usize {
        self.inner
            .peak_active_byte_permit_tokens
            .load(Ordering::SeqCst)
    }

    /// Remaining bytes before the limit is reached, or `None` if unlimited.
    #[must_use]
    pub fn available(&self) -> Option<usize> {
        self.inner
            .limit
            .map(|lim| lim.saturating_sub(self.allocated()))
    }

    /// Whether there are currently zero charged bytes.
    ///
    /// This can be true while a zero-byte permit is live or uncharged transport
    /// buffers remain. It does not mean all RPCs or streams have finished.
    #[must_use]
    pub fn is_quiescent(&self) -> bool {
        self.allocated() == 0
    }

    fn acquire_token_count(&self) -> Result<(), Status> {
        // Never publish a wrapped value: another acquisition or release can
        // observe it before a fetch_add overflow is rolled back.
        let prev = checked_atomic_add(&self.inner.active_byte_permit_tokens, 1).map_err(|_| {
            Status::resource_exhausted("transport byte permit token counter overflow")
        })?;
        let next = prev + 1;
        if next
            > self
                .inner
                .peak_active_byte_permit_tokens
                .load(Ordering::Relaxed)
        {
            self.inner
                .peak_active_byte_permit_tokens
                .fetch_max(next, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Try to acquire a permit for `bytes`.
    ///
    /// If the charge would exceed the configured limit or a counter would
    /// overflow, returns `Status::resource_exhausted`. Otherwise, returns an
    /// RAII [`BytePermit`] that releases the charge when dropped.
    pub fn try_acquire(&self, bytes: usize) -> Result<BytePermit, Status> {
        // The unlimited tracker still checks representational overflow.
        match self.inner.limit {
            None => self.acquire_unlimited(bytes),
            Some(limit) => self.acquire_limited(bytes, limit),
        }
    }

    fn acquire_unlimited(&self, bytes: usize) -> Result<BytePermit, Status> {
        if bytes == 0 {
            self.acquire_token_count()?;
            return Ok(BytePermit {
                tracker: Some(self.clone()),
                bytes: 0,
            });
        }
        // A checked atomic update keeps overflow rejection linearizable with
        // concurrent acquisitions and releases; no wrapped value is visible.
        let current = checked_atomic_add(&self.inner.allocated, bytes)
            .map_err(|current| Self::budget_counter_overflow(bytes, current))?;
        let next = current + bytes;
        if let Err(error) = self.acquire_token_count() {
            self.inner.allocated.fetch_sub(bytes, Ordering::Relaxed);
            return Err(error);
        }
        if next > self.inner.peak_allocated.load(Ordering::Relaxed) {
            self.inner.peak_allocated.fetch_max(next, Ordering::Relaxed);
        }
        Ok(BytePermit {
            tracker: Some(self.clone()),
            bytes,
        })
    }

    #[cold]
    #[inline(never)]
    fn acquire_limited(&self, bytes: usize, limit: usize) -> Result<BytePermit, Status> {
        if bytes == 0 {
            self.acquire_token_count()?;
            return Ok(BytePermit {
                tracker: Some(self.clone()),
                bytes: 0,
            });
        }

        let mut current = self.inner.allocated.load(Ordering::SeqCst);
        loop {
            let Some(next) = current.checked_add(bytes) else {
                return Err(Self::budget_counter_overflow(bytes, current));
            };
            if next > limit {
                return Err(Self::budget_limit_exceeded(bytes, current, limit));
            }
            match self.inner.allocated.compare_exchange_weak(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => {
                    if let Err(error) = self.acquire_token_count() {
                        self.release_bytes(bytes);
                        return Err(error);
                    }
                    // A stale low read only causes an extra fetch_max; peaks never decrease.
                    if next > self.inner.peak_allocated.load(Ordering::Relaxed) {
                        self.inner.peak_allocated.fetch_max(next, Ordering::SeqCst);
                    }
                    break;
                }
                Err(actual) => current = actual,
            }
        }

        Ok(BytePermit {
            tracker: Some(self.clone()),
            bytes,
        })
    }

    /// Synonym for [`Self::try_acquire`].
    pub fn acquire(&self, bytes: usize) -> Result<BytePermit, Status> {
        self.try_acquire(bytes)
    }

    /// Charge `bytes` into an existing [`BytePermit`] when it already belongs
    /// to `self`, avoiding per-message `Arc` clones and permit-token atomics
    /// across a streaming burst.
    #[inline]
    pub(crate) fn acquire_into(&self, permit: &mut BytePermit, bytes: usize) -> Result<(), Status> {
        if permit
            .tracker
            .as_ref()
            .is_some_and(|existing| Arc::ptr_eq(&existing.inner, &self.inner))
        {
            if bytes == 0 {
                return Ok(());
            }
            let Some(next_permit_bytes) = permit.bytes.checked_add(bytes) else {
                return Err(Self::budget_counter_overflow(bytes, permit.bytes));
            };
            match self.inner.limit {
                None => self.charge_additional_unlimited(bytes)?,
                Some(limit) => self.charge_additional_limited(bytes, limit)?,
            }
            permit.bytes = next_permit_bytes;
            return Ok(());
        }
        let acquired = self.try_acquire(bytes)?;
        if permit.tracker.is_none() {
            *permit = acquired;
        } else {
            permit.merge(acquired);
        }
        Ok(())
    }

    #[inline]
    fn charge_additional_unlimited(&self, bytes: usize) -> Result<(), Status> {
        let current = checked_atomic_add(&self.inner.allocated, bytes)
            .map_err(|current| Self::budget_counter_overflow(bytes, current))?;
        let next = current + bytes;
        if next > self.inner.peak_allocated.load(Ordering::Relaxed) {
            self.inner.peak_allocated.fetch_max(next, Ordering::Relaxed);
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn charge_additional_limited(&self, bytes: usize, limit: usize) -> Result<(), Status> {
        let mut current = self.inner.allocated.load(Ordering::SeqCst);
        loop {
            let Some(next) = current.checked_add(bytes) else {
                return Err(Self::budget_counter_overflow(bytes, current));
            };
            if next > limit {
                return Err(Self::budget_limit_exceeded(bytes, current, limit));
            }
            match self.inner.allocated.compare_exchange_weak(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => {
                    if next > self.inner.peak_allocated.load(Ordering::Relaxed) {
                        self.inner.peak_allocated.fetch_max(next, Ordering::SeqCst);
                    }
                    return Ok(());
                }
                Err(actual) => current = actual,
            }
        }
    }

    /// Overflow text stays out of the acquire loop. The hot path never formats.
    #[cold]
    #[inline(never)]
    fn budget_counter_overflow(bytes: usize, current: usize) -> Status {
        Status::resource_exhausted(format!(
            "transport byte budget counter overflow: requested {bytes} bytes, current allocated {current}"
        ))
    }

    /// Limit text stays out of the acquire loop. The hot path never formats.
    #[cold]
    #[inline(never)]
    fn budget_limit_exceeded(bytes: usize, current: usize, limit: usize) -> Status {
        Status::resource_exhausted(format!(
            "transport byte budget exceeded: requested {bytes} bytes, current allocated {current}, limit {limit}"
        ))
    }

    pub(crate) fn release(&self, bytes: usize) {
        self.release_bytes(bytes);
        self.release_token_count();
    }

    fn release_bytes(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        if self.inner.limit.is_none() {
            let current = self.inner.allocated.fetch_sub(bytes, Ordering::Relaxed);
            assert!(current >= bytes, "byte permit released more than allocated");
            return;
        }
        self.release_bytes_limited(bytes);
    }

    #[cold]
    #[inline(never)]
    fn release_bytes_limited(&self, bytes: usize) {
        let mut current = self.inner.allocated.load(Ordering::SeqCst);
        loop {
            assert!(current >= bytes, "byte permit released more than allocated");
            let next = current - bytes;
            match self.inner.allocated.compare_exchange_weak(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
    }

    fn release_token_count(&self) {
        let prev = self
            .inner
            .active_byte_permit_tokens
            .fetch_sub(1, Ordering::Relaxed);
        assert!(prev > 0, "byte permit token counter underflow");
    }
}

/// An RAII permit representing bytes charged to a [`ByteBudgetTracker`].
///
/// Dropping the permit or calling [`Self::release`] returns its charge.
#[derive(Debug)]
pub struct BytePermit {
    tracker: Option<ByteBudgetTracker>,
    bytes: usize,
}

impl BytePermit {
    /// An empty permit representing zero allocated bytes.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            tracker: None,
            bytes: 0,
        }
    }

    /// Number of bytes guarded by this permit.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Explicitly release the permit back to its tracker.
    pub fn release(mut self) {
        if let Some(tracker) = self.tracker.take() {
            tracker.release(self.bytes);
        }
    }

    /// Forget the permit without returning bytes to the tracker.
    ///
    /// The token is no longer active, but its bytes remain charged to the budget.
    pub fn forget(mut self) {
        if let Some(tracker) = self.tracker.take() {
            tracker.release_token_count();
        }
    }

    /// Merge another permit into this one, provided they belong to the same tracker.
    pub fn merge(&mut self, mut other: BytePermit) {
        if other.bytes == 0 {
            return;
        }
        if self.bytes == 0 {
            if let Some(tracker) = self.tracker.take() {
                tracker.release_token_count();
            }
            self.tracker = other.tracker.take();
            self.bytes = other.bytes;
            return;
        }
        if let (Some(t1), Some(t2)) = (&self.tracker, &other.tracker) {
            if Arc::ptr_eq(&t1.inner, &t2.inner) {
                assert!(
                    self.bytes <= usize::MAX - other.bytes,
                    "merged byte permits exceed representable tracker accounting"
                );
                self.bytes += other.bytes;
                other.forget();
            }
        }
    }
}

impl Drop for BytePermit {
    fn drop(&mut self) {
        if let Some(tracker) = self.tracker.take() {
            tracker.release(self.bytes);
        }
    }
}

/// Message-size, compression-work and optional decoder history limits.
///
/// Inbound limits apply to both wire payloads and decompressed protobuf bytes.
/// Outbound limits count uncompressed protobuf bytes. `None` removes the
/// corresponding message-size cap. With Zstd enabled, the history window has
/// a separate 8 MiB default cap, configurable with `with_max_zstd_window`.
/// Each message also admits at most 1,024 compressed frames or gzip members.
///
/// ```
/// # use pbrs_grpc::MessageLimits;
/// let limits = MessageLimits::default();
/// assert_eq!(limits.max_decoding(), Some(4 * 1024 * 1024));
/// assert_eq!(limits.max_encoding(), None);
///
/// let unlimited = MessageLimits::unlimited();
/// assert_eq!(unlimited.max_decoding(), None);
/// ```
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MessageLimits {
    // Store effective maxima so each byte check is one comparison. Keep
    // the tags together instead of padding each Option to two words.
    // An explicit MAX and no configured limit still round-trip distinctly.
    max_decoding: usize,
    max_encoding: usize,
    max_compression_frames: usize,
    #[cfg(feature = "zstd")]
    max_zstd_window: u64,
    decoding_set: bool,
    encoding_set: bool,
    compression_frames_set: bool,
    #[cfg(feature = "zstd")]
    zstd_window_set: bool,
}

impl std::fmt::Debug for MessageLimits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut limits = f.debug_struct("MessageLimits");
        limits
            .field("max_decoding", &self.max_decoding())
            .field("max_encoding", &self.max_encoding())
            .field("max_compression_frames", &self.max_compression_frames());
        #[cfg(feature = "zstd")]
        limits.field("max_zstd_window", &self.max_zstd_window());
        limits.finish()
    }
}

impl Default for MessageLimits {
    /// 4 MiB inbound, unlimited outbound, 1,024 compressed frames per message,
    /// and an 8 MiB Zstd window when enabled.
    ///
    /// Inbound is capped because a peer controls it; outbound is not because
    /// the local service does.
    fn default() -> Self {
        let limits = Self::unlimited()
            .with_max_decoding(DEFAULT_MAX_DECODING_MESSAGE_SIZE)
            .with_max_compression_frames(1024);
        #[cfg(feature = "zstd")]
        let limits = limits.with_max_zstd_window(8 * 1024 * 1024);
        limits
    }
}

impl MessageLimits {
    /// `base` with the named groups of caps taken from `self`.
    pub(crate) fn over(self, base: Self, decoding: bool, encoding: bool, frames: bool) -> Self {
        let mut merged = if frames { self } else { base };
        let from = |own: bool| if own { self } else { base };
        merged.max_decoding = from(decoding).max_decoding;
        merged.decoding_set = from(decoding).decoding_set;
        merged.max_encoding = from(encoding).max_encoding;
        merged.encoding_set = from(encoding).encoding_set;
        merged
    }

    /// Defaults: 4 MiB inbound, unlimited outbound, 1,024 compressed frames
    /// per message, and an 8 MiB Zstd window when enabled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// No message-size or compression-frame count caps.
    ///
    /// With Zstd enabled, this also leaves the history window at the backend's
    /// 100 MiB cap. Use `with_max_zstd_window` to set a smaller cap.
    ///
    /// Only appropriate when every peer is trusted: a single hostile frame
    /// header can then ask for as much memory as `u32::MAX` allows.
    #[must_use]
    pub fn unlimited() -> Self {
        Self {
            max_decoding: usize::MAX,
            max_encoding: usize::MAX,
            max_compression_frames: usize::MAX,
            #[cfg(feature = "zstd")]
            max_zstd_window: u64::MAX,
            decoding_set: false,
            encoding_set: false,
            compression_frames_set: false,
            #[cfg(feature = "zstd")]
            zstd_window_set: false,
        }
    }

    /// Cap inbound frame payloads and decompressed messages at `limit` bytes.
    /// Applies to every call shape.
    #[must_use]
    pub fn with_max_decoding(mut self, limit: usize) -> Self {
        self.max_decoding = limit;
        self.decoding_set = true;
        self
    }

    /// Cap outbound messages at `limit` uncompressed bytes.
    /// Applies to every call shape.
    #[must_use]
    pub fn with_max_encoding(mut self, limit: usize) -> Self {
        self.max_encoding = limit;
        self.encoding_set = true;
        self
    }

    /// Lift the inbound cap.
    #[must_use]
    pub fn with_unlimited_decoding(mut self) -> Self {
        self.max_decoding = usize::MAX;
        self.decoding_set = false;
        self
    }

    /// Lift the outbound cap.
    #[must_use]
    pub fn with_unlimited_encoding(mut self) -> Self {
        self.max_encoding = usize::MAX;
        self.encoding_set = false;
        self
    }

    /// Inbound cap in bytes.
    #[must_use]
    pub fn max_decoding(self) -> Option<usize> {
        self.decoding_set.then_some(self.max_decoding)
    }

    /// Outbound cap in bytes.
    #[must_use]
    pub fn max_encoding(self) -> Option<usize> {
        self.encoding_set.then_some(self.max_encoding)
    }

    /// Limit gzip members and Zstd standard or skippable frames per gRPC message.
    ///
    /// Defaults to 1,024. Empty members and skippable frames count too. This
    /// bounds decoder setup work independently of decoded bytes; it does not
    /// preempt an admitted frame or limit the number of messages in an RPC.
    /// Exceeding the limit returns `RESOURCE_EXHAUSTED` before the next reset.
    #[must_use]
    pub fn with_max_compression_frames(mut self, limit: usize) -> Self {
        self.max_compression_frames = limit;
        self.compression_frames_set = true;
        self
    }

    /// Lift the per-message compression-frame count limit for trusted input.
    #[must_use]
    pub fn with_unlimited_compression_frames(mut self) -> Self {
        self.max_compression_frames = usize::MAX;
        self.compression_frames_set = false;
        self
    }

    /// Compression-frame count limit, independent of byte and history limits.
    ///
    /// [`Self::with_unlimited_decoding`] preserves this limit.
    #[must_use]
    pub fn max_compression_frames(self) -> Option<usize> {
        self.compression_frames_set
            .then_some(self.max_compression_frames)
    }

    /// Cap the history window accepted from a Zstd frame, in bytes.
    ///
    /// The default is 8 MiB, independently of the decoded message limit.
    /// A larger advertised window fails with `RESOURCE_EXHAUSTED` before
    /// allocation, even when the message itself would be small. Raising this
    /// permits more decoder memory; it does not raise the decoded message cap.
    #[cfg(feature = "zstd")]
    #[must_use]
    pub fn with_max_zstd_window(mut self, limit: u64) -> Self {
        self.max_zstd_window = limit;
        self.zstd_window_set = true;
        self
    }

    /// The configured Zstd window cap. `None` uses the backend's 100 MiB cap.
    ///
    /// Defaults to `Some(8 * 1024 * 1024)`. [`Self::unlimited`] uses `None`;
    /// [`Self::with_unlimited_decoding`] preserves this independent window cap.
    #[cfg(feature = "zstd")]
    #[must_use]
    pub fn max_zstd_window(self) -> Option<u64> {
        self.zstd_window_set.then_some(self.max_zstd_window)
    }

    pub(crate) fn check_decode(self, n: usize) -> Result<(), Status> {
        if n > self.max_decoding {
            return Err(Self::decoding_limit_exceeded(n, self.max_decoding));
        }
        Ok(())
    }

    pub(crate) fn check_encode(self, n: usize) -> Result<(), Status> {
        if n > self.max_encoding {
            return Err(Self::encoding_limit_exceeded(n, self.max_encoding));
        }
        Ok(())
    }

    /// The limit strings stay off the per-message compare.
    #[cold]
    #[inline(never)]
    fn decoding_limit_exceeded(n: usize, max: usize) -> Status {
        Status::resource_exhausted(format!("decoded message length {n} exceeds limit {max}"))
    }

    #[cold]
    #[inline(never)]
    fn encoding_limit_exceeded(n: usize, max: usize) -> Status {
        Status::resource_exhausted(format!("encoded message length {n} exceeds limit {max}"))
    }

    /// How many decompressed bytes an inbound frame may produce.
    ///
    /// An unlimited configuration really is unlimited here: bounded inflate can
    /// only stop where a cap tells it to. That is why [`Self::unlimited`]
    /// documents itself as trusted-peer only.
    pub(crate) fn inflate_budget(self) -> usize {
        self.max_decoding
    }
}

#[cfg(test)]
mod tests;
