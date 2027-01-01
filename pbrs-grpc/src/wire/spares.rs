//! Output buffers that a connection reuses for large messages.
//!
//! A large message takes a fresh allocation, which the connection frees on
//! another thread once the bytes are in the socket. The allocator then hands
//! the pages back to the kernel and faults them in again for the next
//! message. Passing the buffer back to the encoder avoids both.

use bytes::{Bytes, BytesMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

/// Smaller buffers are cheap to allocate.
pub(crate) const MIN_SPARE_BYTES: usize = 256 * 1024;
/// Free buffers kept by one connection while it has open streams.
const MAX_FREE_BYTES: usize = 4 * 1024 * 1024;
/// Sizes vary a little between messages.
const SIZE_STEP: usize = 64 * 1024;

#[expect(
    clippy::disallowed_types,
    reason = "the lock covers a few pointer moves and is never held across an await"
)]
type Mutex<T> = std::sync::Mutex<T>;

/// Free buffers of one connection, most recently used last.
#[derive(Debug, Default)]
pub(crate) struct Spares {
    free: Mutex<Vec<BytesMut>>,
    /// A buffer came back since the last trim.
    used: AtomicBool,
}

/// An encoded frame that returns its buffer when the last slice is dropped.
struct Lent {
    buf: BytesMut,
    spares: Arc<Spares>,
}

impl Spares {
    /// An empty buffer of at least `len` bytes.
    pub(super) fn take(&self, len: usize) -> BytesMut {
        let size = len.checked_next_multiple_of(SIZE_STEP).unwrap_or(len);
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let fits = free
            .iter()
            .rposition(|buf| (len..=size.saturating_mul(2)).contains(&buf.capacity()));
        if let Some(buf) = fits.map(|at| free.remove(at)) {
            return buf;
        }
        drop(free);
        BytesMut::with_capacity(size)
    }

    /// Freeze `buf` so that it comes back here after the last reader.
    pub(super) fn freeze(self: Arc<Self>, buf: BytesMut) -> Bytes {
        Bytes::from_owner(Lent { buf, spares: self })
    }

    fn give(&self, mut buf: BytesMut) {
        buf.clear();
        let size = buf.capacity();
        if !(MIN_SPARE_BYTES..=MAX_FREE_BYTES).contains(&size) {
            return;
        }
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let held: usize = free.iter().map(BytesMut::capacity).sum();
        if held + size <= MAX_FREE_BYTES {
            free.push(buf);
            self.used.store(true, Ordering::Relaxed);
        }
    }

    #[inline]
    pub(crate) fn needs_trim(&self) -> bool {
        self.used.load(Ordering::Relaxed)
    }

    /// Drop all but one buffer of about 1 MiB once no stream is open.
    pub(crate) fn trim(&self) {
        self.used.store(false, Ordering::Relaxed);
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let keep = free
            .pop()
            .filter(|buf| buf.capacity() <= crate::config::DEFAULT_MAX_FRAME_SIZE as usize);
        let rest = std::mem::take(&mut *free);
        free.extend(keep);
        drop(free);
        drop(rest);
    }
}

impl AsRef<[u8]> for Lent {
    fn as_ref(&self) -> &[u8] {
        &self.buf
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.spares.give(std::mem::take(&mut self.buf));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test")]
mod tests {
    use super::*;

    const MIB: usize = 1024 * 1024;

    fn lend(spares: &Arc<Spares>, len: usize) -> Bytes {
        let mut buf = spares.take(len);
        buf.extend_from_slice(&vec![7; len]);
        Arc::clone(spares).freeze(buf)
    }

    fn held(spares: &Spares) -> usize {
        let free = spares.free.lock().unwrap();
        free.iter().map(BytesMut::capacity).sum()
    }

    #[test]
    fn a_buffer_returns_after_its_last_slice() {
        let spares = Arc::new(Spares::default());
        let mut frame = lend(&spares, MIB + 14);
        let at = frame.as_ptr();
        let head = frame.split_to(5);
        drop(frame);
        assert_eq!(held(&spares), 0, "a slice still reads the buffer");
        drop(head);
        assert!(spares.needs_trim());
        let again = spares.take(MIB + 20);
        assert!(again.is_empty());
        assert_eq!(again.as_ptr(), at);
        // A much smaller message does not pin a large buffer.
        drop(Arc::clone(&spares).freeze(again));
        assert_ne!(spares.take(MIN_SPARE_BYTES).as_ptr(), at);
    }

    #[test]
    fn free_buffers_stay_bounded_and_shrink_when_idle() {
        let spares = Arc::new(Spares::default());
        let frames: Vec<_> = (0..8).map(|_| lend(&spares, MIB)).collect();
        drop(frames);
        assert_eq!(held(&spares), MAX_FREE_BYTES);
        spares.trim();
        assert!(!spares.needs_trim());
        assert_eq!(held(&spares), MIB);
        drop(lend(&spares, 2 * MIB));
        spares.trim();
        assert_eq!(held(&spares), 0, "an idle connection holds no more");
        for len in [MIN_SPARE_BYTES / 4, MAX_FREE_BYTES + 1] {
            drop(lend(&spares, len));
            assert_eq!(held(&spares), 0, "{len}");
        }
    }
}
