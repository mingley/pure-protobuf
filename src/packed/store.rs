//! Storage behind a populated packed field.

use crate::lazy::Wire;

/// The unread payload of a packed field.
#[derive(Clone, Default)]
pub(super) enum Run {
    #[default]
    None,
    /// Short payloads live here. Copying them costs less than sharing the
    /// input, and lets go of its frame.
    Inline {
        len: u8,
        buf: [u8; Run::INLINE],
    },
    /// A short fixed-width payload, aligned so its values can be borrowed.
    Words {
        len: u8,
        buf: [u64; Run::WORDS / 8],
    },
    Wire(Wire),
}

impl Run {
    /// Fills the space that a [`Wire`] and the tag take anyway. Holds eight
    /// `uint64` values of mixed widths, or sixteen `uint32` values.
    pub(super) const INLINE: usize = size_of::<Wire>() + 6;

    /// The part of the inline space that starts at an aligned address.
    pub(super) const WORDS: usize = Self::INLINE / 8 * 8;

    /// Copy a fixed-width payload of at most [`Self::WORDS`] bytes.
    #[inline]
    pub(super) fn words(payload: &[u8]) -> Self {
        let mut buf = [0; Self::WORDS / 8];
        // Writing each word in memory order keeps the wire bytes as they are.
        assert!(payload.len() <= Self::WORDS);
        let mut words = payload.chunks_exact(8);
        for (slot, word) in buf.iter_mut().zip(&mut words) {
            *slot = u64::from_ne_bytes([
                word[0], word[1], word[2], word[3], word[4], word[5], word[6], word[7],
            ]);
        }
        if let ([first, ..], Some(slot)) = (words.remainder(), buf.get_mut(payload.len() / 8)) {
            let mut last = [*first; 8];
            for (to, from) in last.iter_mut().zip(words.remainder()) {
                *to = *from;
            }
            *slot = u64::from_ne_bytes(last);
        }
        Self::Words {
            len: payload.len() as u8,
            buf,
        }
    }

    /// Copy a nonempty payload out of its frame.
    pub(super) fn detached(payload: &[u8]) -> Self {
        let mut run = Self::None;
        if !run.append_inline(payload) {
            run = Self::Wire(Wire::from_slice(payload));
        }
        run
    }

    /// Keep a nonempty payload. A bounded frame can stay shared. A sparse
    /// span of a large one detaches just its bytes.
    pub(super) fn retain(wire: Wire) -> Self {
        let payload = wire.as_slice();
        if payload.len() > Self::INLINE && wire.should_window_span(payload.len()) {
            Self::Wire(wire)
        } else {
            Self::detached(payload)
        }
    }

    /// Extend an empty or inline run, provided that the payload fits. The
    /// caller has validated each field occurrence separately.
    #[inline]
    pub(super) fn append_inline(&mut self, payload: &[u8]) -> bool {
        if payload.len() > Self::INLINE {
            return false;
        }
        if let Self::None = self {
            *self = Self::Inline {
                len: 0,
                buf: [0; Self::INLINE],
            };
        }
        let Self::Inline { len, buf } = self else {
            return false;
        };
        let start = usize::from(*len);
        let end = start + payload.len();
        let Some(dst) = buf.get_mut(start..end) else {
            return false;
        };
        // Constant sizes compile to a few moves. Longer runs overlap two.
        if let (33.., Some((head, _)), Some((_, tail))) = (
            payload.len(),
            payload.split_first_chunk::<32>(),
            payload.split_last_chunk::<16>(),
        ) {
            dst[..32].copy_from_slice(head);
            dst[payload.len() - 16..].copy_from_slice(tail);
        } else {
            crate::string::copy_inline_into(dst, payload);
        }
        *len = end as u8;
        true
    }

    #[inline]
    pub(super) fn as_slice(&self) -> Option<&[u8]> {
        match self {
            Self::None => None,
            Self::Inline { len, buf } => Some(&buf[..usize::from(*len)]),
            Self::Words { len, buf } => {
                let bytes = usize::from(*len).min(size_of_val(buf));
                // SAFETY: every byte of the initialized words is a valid u8
                // and `bytes` stays inside the borrowed array.
                Some(unsafe { core::slice::from_raw_parts(buf.as_ptr().cast(), bytes) })
            }
            Self::Wire(wire) => Some(wire.as_slice()),
        }
    }

    #[inline]
    pub(super) fn single_byte(&self) -> Option<&[u8]> {
        match self {
            Self::Inline { len: 1, buf } => Some(&buf[..1]),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    #[inline]
    pub(super) fn take(&mut self) -> Self {
        core::mem::take(self)
    }
}

pub(super) use caches::Caches;

/// The decoded values and the canonical encoding of a field.
///
/// `std::sync::OnceLock` pays for two locked instructions and an indirect
/// call on the first read, which is a visible part of reading eight values.
/// Here every reader computes its vector first. One of them publishes it
/// with a single locked instruction and the others drop theirs.
#[cfg(pbrs_std)]
mod caches {
    use core::cell::UnsafeCell;
    use core::panic::{RefUnwindSafe, UnwindSafe};
    use core::sync::atomic::{AtomicU8, Ordering};

    const EMPTY: u8 = 0;
    /// One thread is moving a finished vector into the slot. It runs no
    /// other code before it stores `READY`.
    const MOVING: u8 = 1;
    const READY: u8 = 2;

    /// Both slots hold a valid vector in every state. It has no allocation
    /// until its state reaches `READY`.
    pub(in super::super) struct Caches<E> {
        decoded: UnsafeCell<Vec<E>>,
        encoded: UnsafeCell<Vec<u8>>,
        decoded_state: AtomicU8,
        encoded_state: AtomicU8,
    }

    // SAFETY: a slot is written through a shared reference only by the
    // thread that moved its state from EMPTY to MOVING, and read only after
    // an Acquire load sees the Release store of READY. A READY slot does not
    // change again without exclusive access. E: Send lets a different thread
    // drop the values and E: Sync lets several read them.
    unsafe impl<E: Send + Sync> Sync for Caches<E> {}

    // The cells never expose a partly written vector, even after a panic.
    // Keep the auto traits that OnceLock gave to generated messages.
    impl<E: RefUnwindSafe + UnwindSafe> RefUnwindSafe for Caches<E> {}

    impl<E> Default for Caches<E> {
        #[inline]
        fn default() -> Self {
            Self {
                decoded: UnsafeCell::new(Vec::new()),
                encoded: UnsafeCell::new(Vec::new()),
                decoded_state: AtomicU8::new(EMPTY),
                encoded_state: AtomicU8::new(EMPTY),
            }
        }
    }

    #[inline(always)]
    fn get<'a, T>(slot: &'a UnsafeCell<Vec<T>>, state: &AtomicU8) -> Option<&'a Vec<T>> {
        if state.load(Ordering::Acquire) != READY {
            return None;
        }
        // SAFETY: Acquire saw the READY store, so the vector is complete.
        // Nothing writes to the slot while the field is borrowed.
        Some(unsafe { &*slot.get() })
    }

    #[inline(always)]
    fn publish<'a, T>(
        slot: &'a UnsafeCell<Vec<T>>,
        state: &AtomicU8,
        values: Vec<T>,
    ) -> &'a Vec<T> {
        if state
            .compare_exchange(EMPTY, MOVING, Ordering::Acquire, Ordering::Acquire)
            .is_ok()
        {
            // SAFETY: this thread alone holds the MOVING state, and readers
            // wait for READY. The old vector is empty and has no allocation
            // to free, so overwriting it leaks nothing.
            unsafe { slot.get().write(values) };
            state.store(READY, Ordering::Release);
        } else {
            drop(values);
            wait(state);
        }
        // SAFETY: READY was stored by this thread or seen by `wait`.
        unsafe { &*slot.get() }
    }

    /// Another reader is moving three words. It is almost always done. If it
    /// was preempted, let it run, even below this thread's priority.
    #[inline(never)]
    #[cold]
    #[allow(
        clippy::disallowed_methods,
        reason = "the other thread needs three moves to finish, not an executor"
    )]
    fn wait(state: &AtomicU8) {
        let mut tries = 0u32;
        while state.load(Ordering::Acquire) != READY {
            match tries {
                0..64 => core::hint::spin_loop(),
                64..128 => std::thread::yield_now(),
                _ => std::thread::sleep(core::time::Duration::from_micros(100)),
            }
            tries = tries.saturating_add(1);
        }
    }

    impl<E> Caches<E> {
        #[inline(always)]
        pub(in super::super) fn decoded(&self) -> Option<&Vec<E>> {
            get(&self.decoded, &self.decoded_state)
        }

        #[inline(always)]
        pub(in super::super) fn encoded(&self) -> Option<&Vec<u8>> {
            get(&self.encoded, &self.encoded_state)
        }

        #[inline]
        pub(in super::super) fn decode_with(&self, init: impl FnOnce() -> Vec<E>) -> &Vec<E> {
            match self.decoded() {
                Some(values) => values,
                None => publish(&self.decoded, &self.decoded_state, init()),
            }
        }

        #[inline]
        pub(in super::super) fn encode_with(&self, init: impl FnOnce() -> Vec<u8>) -> &Vec<u8> {
            match self.encoded() {
                Some(bytes) => bytes,
                None => publish(&self.encoded, &self.encoded_state, init()),
            }
        }

        #[inline]
        pub(in super::super) fn decoded_mut(&mut self) -> Option<&mut Vec<E>> {
            (*self.decoded_state.get_mut() == READY).then_some(self.decoded.get_mut())
        }

        #[inline]
        pub(in super::super) fn set_decoded(&mut self, values: Vec<E>) {
            *self.decoded.get_mut() = values;
            *self.decoded_state.get_mut() = READY;
        }

        #[inline]
        pub(in super::super) fn take_decoded(&mut self) -> Option<Vec<E>> {
            let ready = core::mem::replace(self.decoded_state.get_mut(), EMPTY) == READY;
            ready.then(|| core::mem::take(self.decoded.get_mut()))
        }

        #[inline]
        pub(in super::super) fn clear_encoded(&mut self) {
            if *self.encoded_state.get_mut() != EMPTY {
                *self.encoded.get_mut() = Vec::new();
                *self.encoded_state.get_mut() = EMPTY;
            }
        }
    }
}

/// Without threads to yield to, waiting for another reader could deadlock.
/// The publication cell never waits.
#[cfg(not(pbrs_std))]
mod caches {
    use crate::rt::MemoCell;
    use alloc::vec::Vec;

    pub(in super::super) struct Caches<E> {
        decoded: MemoCell<Vec<E>>,
        encoded: MemoCell<Vec<u8>>,
    }

    impl<E> Default for Caches<E> {
        fn default() -> Self {
            Self {
                decoded: MemoCell::new(),
                encoded: MemoCell::new(),
            }
        }
    }

    impl<E> Caches<E> {
        pub(in super::super) fn decoded(&self) -> Option<&Vec<E>> {
            self.decoded.get()
        }

        pub(in super::super) fn decode_with(&self, init: impl FnOnce() -> Vec<E>) -> &Vec<E> {
            self.decoded.get_or_init(init)
        }

        pub(in super::super) fn encode_with(&self, init: impl FnOnce() -> Vec<u8>) -> &Vec<u8> {
            self.encoded.get_or_init(init)
        }

        pub(in super::super) fn decoded_mut(&mut self) -> Option<&mut Vec<E>> {
            self.decoded.get_mut()
        }

        pub(in super::super) fn set_decoded(&mut self, values: Vec<E>) {
            self.decoded = MemoCell::from(values);
        }

        pub(in super::super) fn take_decoded(&mut self) -> Option<Vec<E>> {
            self.decoded.take()
        }

        pub(in super::super) fn clear_encoded(&mut self) {
            drop(self.encoded.take());
        }
    }
}
