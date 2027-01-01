//! Eager-validate, lazy-materialize string/bytes over a shared wire buffer.
#![allow(
    clippy::expect_used,
    reason = "OnceLock get_mut after ensure is an internal invariant"
)]

use crate::error::ParseError;
#[cfg(pbrs_std)]
use crate::once::RaceCell as MemoCell;
#[cfg(not(pbrs_std))]
use crate::rt::MemoCell;
use crate::shared_buf::{SharedBuf, Shares};
use crate::string::{OwnedStr, ProtoStr};
#[cfg(not(pbrs_std))]
use alloc::{boxed::Box, vec::Vec};
use bytes::Bytes;

/// Proto3 string UTF-8 check via `simdutf8`.
///
/// [`LazyStr::from_parse_span`] uses this validator for inline fields
/// containing non-ASCII bytes. It accepts inline ASCII directly.
#[inline(always)]
pub fn require_utf8(b: &[u8]) -> Result<(), ParseError> {
    // Most fields are short and ASCII. Longer ones have a vector path.
    if b.len() < 64 && is_short_ascii(b) {
        return Ok(());
    }
    match simdutf8::basic::from_utf8(b) {
        Ok(_) => Ok(()),
        Err(_) => Err(ParseError::new("invalid utf-8")),
    }
}

/// `is_ascii` for short slices. The last word overlaps the one before it, so
/// there is no loop over the remainder.
#[inline]
fn is_short_ascii(b: &[u8]) -> bool {
    const HIGH: u64 = 0x8080_8080_8080_8080;
    if let (Some(first), Some(last)) = (b.first_chunk::<8>(), b.last_chunk::<8>()) {
        let mut bits = u64::from_ne_bytes(*first) | u64::from_ne_bytes(*last);
        let mut rest = &b[8..];
        while let (true, Some(word)) = (rest.len() > 8, rest.first_chunk::<8>()) {
            bits |= u64::from_ne_bytes(*word);
            rest = &rest[8..];
        }
        return bits & HIGH == 0;
    }
    if let (Some(first), Some(last)) = (b.first_chunk::<4>(), b.last_chunk::<4>()) {
        let bits = u32::from_ne_bytes(*first) | u32::from_ne_bytes(*last);
        return bits & HIGH as u32 == 0;
    }
    match b {
        [first, .., last] => (first | b[1] | last).is_ascii(),
        [byte] => byte.is_ascii(),
        [] => true,
    }
}

/// Immutable wire bytes. Windows retain the backing buffer or copy a few inline words.
///
/// [`Self::from_slice`] makes a private counted copy. [`Self::from_bytes`]
/// shares the caller's [`Bytes`]. Generated parsers can store a small private
/// payload inline when no parent buffer exists. Empty windows release the
/// backing buffer.
#[derive(Clone, Debug)]
#[repr(transparent)]
pub struct Wire {
    inner: WireInner,
}

// A 32-bit tag next to root_len keeps the shared header compact.
// It also lets the parser move the tag into Option<Wire> as a unit.
#[derive(Clone, Debug)]
#[repr(u32)]
enum WireInner {
    Inline {
        buf: [u8; Wire::INLINE],
        start: u8,
        end: u8,
    },
    Private {
        buf: SharedBuf,
        start: u32,
        end: u32,
    },
    Shared {
        root_len: u32,
        bytes: Bytes,
    },
}

/// Private-window offset as `u32`, fail-closed above `u32::MAX` (PB07-F4:
/// a silent `as` truncation would corrupt the window; single frames over
/// 4 GiB are outside the qualified envelope).
fn u32_offset(base: usize, rel: usize) -> u32 {
    let sum = base.checked_add(rel).expect("Wire offset overflow");
    u32::try_from(sum).expect("Wire offset exceeds u32")
}

impl Wire {
    // The discriminant is four bytes in every variant. Inline storage
    // uses two bounds in place of the shared variant's four-byte root length.
    pub(crate) const INLINE: usize = core::mem::size_of::<Bytes>() + 2;

    pub fn empty() -> Self {
        Self {
            inner: WireInner::Shared {
                bytes: Bytes::new(),
                root_len: 0,
            },
        }
    }

    pub fn from_slice(data: &[u8]) -> Self {
        if data.is_empty() {
            return Self::empty();
        }
        Self::private(Self::copy_buffer(data), 0, u32_offset(data.len(), 0))
    }

    /// Whether this keeps a buffer, whose owner may run code when it goes.
    #[cfg(pbrs_std)]
    #[inline(always)]
    #[cfg_attr(
        feature = "fixed-kernel",
        allow(dead_code, reason = "only the default kernel asks")
    )]
    fn is_foreign(&self) -> bool {
        !matches!(self.inner, WireInner::Inline { .. })
    }

    /// A detached payload has no sibling fields to share its backing allocation.
    #[inline]
    pub(crate) fn detached(data: &[u8]) -> Self {
        if data.is_empty() || data.len() > Self::INLINE {
            return Self::from_slice(data);
        }
        let buf = crate::string::copy_inline(data);
        Self {
            inner: WireInner::Inline {
                buf,
                start: 0,
                end: data.len() as u8,
            },
        }
    }

    /// Extend a private inline packed run, provided the new payload fits.
    /// The caller has already validated each field occurrence separately.
    #[inline]
    pub(crate) fn append_inline(slot: &mut Option<Self>, payload: &[u8]) -> bool {
        if payload.len() > Self::INLINE {
            return false;
        }
        let wire = slot.get_or_insert_with(|| Self {
            inner: WireInner::Inline {
                buf: [0; Self::INLINE],
                start: 0,
                end: 0,
            },
        });
        let WireInner::Inline { buf, end, .. } = &mut wire.inner else {
            return false;
        };
        let start = usize::from(*end);
        let stop = start + payload.len();
        let Some(dst) = buf.get_mut(start..stop) else {
            return false;
        };
        // The four-byte discriminant and the first 12 bytes fill one
        // 16-byte block. Splitting there avoids two overlapping stores
        // across a page boundary when a fresh field starts near one.
        let (dst, payload) = if let Some((first, rest)) = payload.split_first_chunk::<12>() {
            let (head, tail) = dst.split_at_mut(12);
            head.copy_from_slice(first);
            (tail, rest)
        } else {
            (dst, payload)
        };
        crate::string::copy_inline_into(dst, payload);
        *end = stop as u8;
        true
    }

    /// Acquire one child window for both validation and subsequent lazy reads.
    #[doc(hidden)]
    pub fn child_window(slot: &mut Option<Self>, data: &[u8], start: usize, end: usize) -> Self {
        if let Some(parent) = slot {
            return parent.window(start, end);
        }
        // Keep the same private frame bound as Wire::ensure.
        let _ = u32_offset(data.len(), 0);
        let payload = &data[start..end];
        if payload.len() <= Self::INLINE || end == data.len() {
            return Self::detached(payload);
        }
        Self::first_window(slot, data, start, end)
    }

    /// Run a generated parser with this window as its parent slot, without
    /// counting another reference to the shared bytes.
    ///
    /// # Safety
    ///
    /// `parse` must leave a populated slot as it is. It may read the window,
    /// clone it or make child windows. Generated parsers only fill empty slots.
    #[doc(hidden)]
    #[inline(always)]
    pub unsafe fn lend<R>(&self, parse: impl FnOnce(&mut Option<Self>) -> R) -> R {
        // SAFETY: the copy lives shorter than `self`, which keeps the bytes
        // alive, and is never dropped. The caller keeps `parse` from
        // dropping or replacing it, so the original stays the only owner.
        let copy = unsafe { core::ptr::read(self) };
        let mut slot = core::mem::ManuallyDrop::new(Some(copy));
        parse(&mut slot)
    }

    /// Run `read` with the window that [`Self::window`] would return. It does
    /// not count another reference to a private buffer.
    #[doc(hidden)]
    #[inline(always)]
    pub fn with_window<R>(
        &self,
        rel_start: usize,
        rel_end: usize,
        read: impl FnOnce(&Self) -> R,
    ) -> R {
        let WireInner::Private { buf, start, end } = &self.inner else {
            return read(&self.window(rel_start, rel_end));
        };
        let base = *start as usize;
        let (start, limit) = (u32_offset(base, rel_start), u32_offset(base, rel_end));
        assert!(start <= limit && limit <= *end);
        // SAFETY: the copy lives shorter than `self`, which keeps the bytes
        // alive. It is only lent out by shared reference and never dropped.
        let buf = unsafe { core::ptr::read(buf) };
        read(&core::mem::ManuallyDrop::new(Self::private(
            buf, start, limit,
        )))
    }

    fn copy_buffer(data: &[u8]) -> SharedBuf {
        crate::copy_counts::note_wire(data.len());
        SharedBuf::copy_from(data)
    }

    fn private(buf: SharedBuf, start: u32, end: u32) -> Self {
        Self {
            inner: WireInner::Private { buf, start, end },
        }
    }

    /// Make a private parent and its first nonempty window together.
    /// The caller has already sliced the same range from `data`.
    fn first_window(slot: &mut Option<Self>, data: &[u8], start: usize, end: usize) -> Self {
        debug_assert!(slot.is_none() && start < end && end <= data.len());
        let limit = u32_offset(data.len(), 0);
        crate::copy_counts::note_wire(data.len());
        let (buf, parent) = SharedBuf::copy_twice(data);
        *slot = Some(Self::private(parent, 0, limit));
        Self::private(buf, u32_offset(0, start), u32_offset(0, end))
    }

    /// Share `data` without copying. No copy counter fires: this is the
    /// zero-copy entry point [`Parse::parse_bytes`](crate::Parse::parse_bytes)
    /// builds on.
    pub fn from_bytes(data: Bytes) -> Self {
        if data.is_empty() {
            return Self::empty();
        }
        let root_len = u32::try_from(data.len()).unwrap_or(u32::MAX);
        Self {
            inner: WireInner::Shared {
                bytes: data,
                root_len,
            },
        }
    }

    /// One-pass copy of `s` into a private buffer, with a high-bit scan.
    ///
    /// ASCII is valid UTF-8. Non-ASCII falls back to `str::from_utf8`.
    /// Used for long parsed strings so we do not pay `from_utf8` and then a
    /// second parent-frame `ensure` (that pair was the `name_4kib` vs
    /// `blob_4kib` decode gap).
    #[inline]
    pub fn from_utf8_payload(s: &[u8]) -> Result<Self, ParseError> {
        // memcpy into a private buffer first so the UTF-8/ASCII scan hits
        // the copy (L1), instead of `str::from_utf8` on the source plus a
        // second parent copy.
        let w = Self::from_slice(s);
        require_utf8(w.as_slice())?;
        Ok(w)
    }

    pub fn as_slice(&self) -> &[u8] {
        match &self.inner {
            WireInner::Inline { buf, start, end } => &buf[usize::from(*start)..usize::from(*end)],
            WireInner::Private { buf, start, end } => {
                &buf.as_slice()[*start as usize..*end as usize]
            }
            WireInner::Shared { bytes, .. } => bytes,
        }
    }

    /// This window as a shareable [`Bytes`]: a refcount clone for shared
    /// backing; a copy for private backing (only `parse_bytes` shares).
    pub fn as_bytes(&self) -> Bytes {
        match &self.inner {
            WireInner::Inline { .. } | WireInner::Private { .. } => {
                Bytes::copy_from_slice(self.as_slice())
            }
            WireInner::Shared { bytes, .. } => bytes.clone(),
        }
    }

    /// Whether this window shares a caller-owned buffer (`from_bytes`).
    /// Private windows (`from_slice`) only pin memory the message owns.
    pub fn is_shared(&self) -> bool {
        matches!(self.inner, WireInner::Shared { .. })
    }

    /// Whether slicing a `span_len`-byte field out of this `Wire` is safe
    /// without pinning a disproportionately large shared frame.
    ///
    /// Private backings always window. Shared backings window when
    /// `span_len >= LazyBytes::SHARE_THRESHOLD`, when the root shared frame is
    /// bounded (`<= LazyStr::LARGE_FRAME`), or when the field accounts for at
    /// least a quarter of the root shared frame.
    #[inline]
    pub fn should_window_span(&self, span_len: usize) -> bool {
        match &self.inner {
            WireInner::Inline { .. } | WireInner::Private { .. } => true,
            WireInner::Shared { root_len, .. } => {
                let root = *root_len as usize;
                span_len >= LazyBytes::SHARE_THRESHOLD
                    || root <= LazyStr::LARGE_FRAME
                    || span_len.saturating_mul(4) >= root
            }
        }
    }

    /// Return a buffer suitable for retaining in a segmented sink. Require the
    /// window to cover at least a quarter of the logical root input view.
    /// The caller's Bytes can itself borrow a larger backing allocation.
    #[inline]
    pub(crate) fn shared_for_encode(&self) -> Option<&Bytes> {
        match &self.inner {
            WireInner::Shared { bytes, root_len }
                if bytes.len() >= crate::wire::SHARED_SEND_THRESHOLD
                    && *root_len != u32::MAX
                    && bytes.len().saturating_mul(4) >= *root_len as usize =>
            {
                Some(bytes)
            }
            _ => None,
        }
    }

    /// Build a `Wire` the first time a lazy string/bytes/nested/packed-varint
    /// field needs a stable backing buffer. Scalar-only parses skip this copy.
    #[inline]
    pub fn ensure<'a>(slot: &'a mut Option<Wire>, data: &[u8]) -> &'a Wire {
        slot.get_or_insert_with(|| Wire::from_slice(data))
    }

    /// Clone a string or bytes value that may outlive its message. A short
    /// value gets its own copy, so that it does not hold a parent more than
    /// four times its size.
    fn clone_value(&self) -> Self {
        self.own_copy().unwrap_or_else(|| self.clone())
    }

    fn own_copy(&self) -> Option<Self> {
        let WireInner::Private { buf, .. } = &self.inner else {
            return None;
        };
        let value = self.as_slice();
        (value.len() <= 1024 && value.len().saturating_mul(4) < buf.as_slice().len())
            .then(|| Self::detached(value))
    }

    #[inline(always)]
    fn held(&self) -> Held<'_> {
        match &self.inner {
            WireInner::Inline { .. } => Held::Nothing,
            WireInner::Private { buf, .. } => Held::Buffer(buf),
            WireInner::Shared { .. } => Held::Other,
        }
    }

    /// Take the references for `count` windows of a private buffer at once.
    fn share_private(&self, count: usize) -> Option<RunWindows> {
        let WireInner::Private { buf, start, end } = &self.inner else {
            return None;
        };
        Some(RunWindows {
            shares: buf.share(count),
            start: *start,
            end: *end,
        })
    }

    /// `rel_start..rel_end` are indices into [`Self::as_slice`].
    pub fn window(&self, rel_start: usize, rel_end: usize) -> Self {
        if rel_start == rel_end {
            return Self::empty();
        }
        match &self.inner {
            WireInner::Inline { buf, start, end } => {
                assert!(rel_start <= rel_end && rel_end <= usize::from(end - start));
                Self {
                    inner: WireInner::Inline {
                        buf: *buf,
                        start: start + rel_start as u8,
                        end: start + rel_end as u8,
                    },
                }
            }
            WireInner::Private { buf, start, end } => {
                let base = *start as usize;
                debug_assert!(base + rel_end <= *end as usize);
                debug_assert!(rel_start <= rel_end);
                Self::private(
                    buf.clone(),
                    u32_offset(base, rel_start),
                    u32_offset(base, rel_end),
                )
            }
            WireInner::Shared { bytes, root_len } => {
                debug_assert!(rel_end <= bytes.len());
                debug_assert!(rel_start <= rel_end);
                Self {
                    inner: WireInner::Shared {
                        bytes: bytes.slice(rel_start..rel_end),
                        root_len: *root_len,
                    },
                }
            }
        }
    }
}

/// Owned protobuf `string`. May contain invalid UTF-8 (C++ interop).
///
/// A parsed value can be a window over the parse buffer. Setters store it
/// inline or on the heap. Both forms compare and hash by content.
#[derive(Clone, Default)]
#[repr(transparent)]
pub struct ProtoString(StrRepr);

/// Earlier name of [`ProtoString`] in generated code.
#[doc(hidden)]
pub type LazyStr = ProtoString;

// Generated zeroed defaults require a defined zero tag, independent of the
// compiler's niche choices for the payloads on each target.
// A tag of a whole word lets a new value move without a partial-word stall.
#[repr(usize)]
#[derive(Default)]
enum StrRepr {
    #[default]
    Empty = 0,
    Wire(Wire),
    Owned(OwnedStr),
}

impl ProtoString {
    /// The value as `str`, or an error at the first invalid byte.
    pub fn to_str(&self) -> Result<&str, crate::string::Utf8Error> {
        self.as_view().to_str()
    }

    /// Always copy this much inline, even when a parent window exists.
    pub(crate) const INLINE: usize = 23;
    /// Strings at or below this size copy into exact [`ProtoString`]
    /// storage whenever they would otherwise pin a much larger parent
    /// frame; above it, payload-only [`Wire`] copies win (validate the hot
    /// copy, `name_4kib`).
    const MEDIUM_OWNED_COPY: usize = 256;
    /// Frames larger than this are "large": a sparse small field must not
    /// pin one (PK-15). Smaller frames keep historical parent windowing.
    const LARGE_FRAME: usize = 1024;

    /// An empty string.
    pub fn new() -> Self {
        Self::default()
    }

    /// Identity on the merged type. Generated setters written for earlier
    /// releases still call it.
    #[doc(hidden)]
    pub fn owned(s: Self) -> Self {
        s
    }

    pub(crate) fn owned_storage(s: OwnedStr) -> Self {
        if s.is_empty() {
            Self(StrRepr::Empty)
        } else {
            Self(StrRepr::Owned(s))
        }
    }

    /// Whether dropping this may run code of a buffer's owner.
    #[cfg(pbrs_std)]
    #[inline(always)]
    #[cfg_attr(
        feature = "fixed-kernel",
        allow(dead_code, reason = "only the default kernel asks")
    )]
    pub(crate) fn is_foreign(&self) -> bool {
        matches!(&self.0, StrRepr::Wire(wire) if wire.is_foreign())
    }

    /// Wrap bytes that may not be UTF-8.
    pub fn from_utf8_unchecked(v: &[u8]) -> Self {
        Self::from_bytes(v)
    }

    #[cfg(pbrs_std)]
    pub(crate) fn into_vec(self) -> Vec<u8> {
        match self.0 {
            StrRepr::Owned(s) => s.into_vec(),
            _ => self.as_bytes().to_vec(),
        }
    }

    /// [`Self::from_bytes`] for setters. It writes a short value to its
    /// message in whole words. A parser that fills the message in place gains
    /// nothing from that.
    #[inline(always)]
    pub(crate) fn copied(s: &[u8]) -> Self {
        const { assert!(crate::string::INLINE_CAP <= 32) };
        if s.is_empty() {
            Self(StrRepr::Empty)
        } else if cfg!(target_pointer_width = "64") && s.len() <= crate::string::INLINE_CAP {
            Self::inline(s)
        } else {
            Self::from_bytes(s)
        }
    }

    #[cfg(target_pointer_width = "64")]
    #[inline(always)]
    fn inline(s: &[u8]) -> Self {
        // Word 0 is the tag of `StrRepr::Owned`. Byte 8 is that of
        // `Repr::Inline`, which is zero. The length and the bytes follow.
        let [a, b, c, d] = crate::string::load_words(s);
        let words = [
            2,
            ((s.len() as u64) << 8 | a << 16).to_le(),
            (a >> 48 | b << 16).to_le(),
            (b >> 48 | c << 16).to_le(),
            (c >> 48 | d << 16).to_le(),
            0,
        ];
        // SAFETY: `StrRepr` is `repr(usize)` and `Repr` is `repr(u8)`, so
        // their tags and fields have these offsets, and the wrappers between them are
        // transparent. The tags are valid, and so are any payload bytes.
        // The caller checked that the length fits.
        let value = unsafe { core::mem::transmute::<[u64; 6], Self>(words) };
        debug_assert_eq!(value.as_bytes(), s);
        value
    }

    #[cfg(not(target_pointer_width = "64"))]
    fn inline(s: &[u8]) -> Self {
        Self::from_bytes(s)
    }

    /// Append [`Self::copied`] to a list. Each form writes its own value.
    #[inline(always)]
    pub(crate) fn push_copied(values: &mut Vec<Self>, s: &[u8]) {
        crate::repeated::push_in_place(values, |slot| {
            if s.is_empty() {
                slot.write(Self(StrRepr::Empty))
            } else if s.len() <= crate::string::INLINE_CAP {
                slot.write(Self::inline(s))
            } else {
                slot.write(Self(StrRepr::Owned(OwnedStr::from_bytes(s))))
            }
        });
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn from_wire(w: Wire) -> Self {
        Self::from_span(&w, 0, w.as_slice().len())
    }

    #[inline]
    pub fn from_span(wire: &Wire, rel_start: usize, rel_end: usize) -> Self {
        let s = &wire.as_slice()[rel_start..rel_end];
        if s.is_empty() {
            Self(StrRepr::Empty)
        } else if s.len() <= Self::INLINE {
            Self(StrRepr::Owned(OwnedStr::from_bytes(s)))
        } else {
            Self(StrRepr::Wire(wire.window(rel_start, rel_end)))
        }
    }

    /// Parse a map string without constructing an intermediate entry window.
    ///
    /// The caller validates UTF-8 when the schema requires it. Inline strings
    /// copy directly; longer strings retain the map decoder's existing shared
    /// parent-window policy. Offsets refer to the complete parent frame.
    #[inline]
    pub fn from_map_parse_span(
        slot: &mut Option<Wire>,
        data: &[u8],
        rel_start: usize,
        rel_end: usize,
    ) -> Self {
        let bytes = &data[rel_start..rel_end];
        if bytes.len() <= Self::INLINE {
            return Self::from_bytes(bytes);
        }
        if slot
            .as_ref()
            .is_some_and(|w| w.is_shared() && !w.should_window_span(bytes.len()))
        {
            return Self::from_bytes(bytes);
        }
        Self::from_span(Wire::ensure(slot, data), rel_start, rel_end)
    }

    /// Parse a string span from the parent message bytes.
    ///
    /// Strings up to 23 bytes always fit in inline [`ProtoString`] storage.
    ///
    /// Reuse eligible shared input. Otherwise, near-whole fields and sparse
    /// fields in large frames copy just the payload. Up to 256 bytes use
    /// [`ProtoString`], larger values use a private [`Wire`]. Before making
    /// a private parent, a field can also stay inline if the field and the
    /// remaining suffix each fit in the inline string capacity.
    ///
    /// proto3 / `utf8_validation = VERIFY`. proto2 NONE uses
    /// [`Self::from_parse_span_unchecked`].
    #[inline]
    pub fn from_parse_span(
        slot: &mut Option<Wire>,
        data: &[u8],
        rel_start: usize,
        rel_end: usize,
    ) -> Result<Self, ParseError> {
        Self::checked_storage::<true>(slot, data, rel_start, rel_end)
    }

    /// Merge checked strings starting at the first length. Used by generated
    /// parsers for one-byte tags. Wider tags can start with continuation bytes.
    #[doc(hidden)]
    #[inline]
    pub fn merge_run(
        values: &mut crate::Repeated<Self>,
        slot: &mut Option<Wire>,
        data: &[u8],
        pos: &mut usize,
        tag: u8,
    ) -> Result<(), ParseError> {
        use crate::wire::read_len_span;
        if !tag.is_ascii() || tag < 10 || tag & 7 != 2 || *pos > data.len() {
            return Err(ParseError::new("invalid string run"));
        }
        let (mut start, mut end) = read_len_span(data, pos)?;
        let LenRun {
            count,
            long,
            long_bytes,
            limit,
            short_headers,
        } = LenRun::scan(data, start, end, tag, Self::INLINE);
        // A shared input normally points at the same bytes. A private
        // parent may be a copy, so compare only the span we will append.
        if slot.as_ref().is_some_and(|parent| {
            let bytes = parent.as_slice();
            !core::ptr::eq(bytes, data) && bytes.get(start..limit) != Some(&data[start..limit])
        }) {
            return Err(ParseError::new("inconsistent string run backing"));
        }
        if count == 1 {
            // Do not allocate for a lone invalid value.
            let value = Self::from_parse_span(slot, data, start, end)?;
            values.reserve_run(1).push(value);
            return Ok(());
        }

        let out = values.reserve_run(count);
        let verified = |end| {
            // Keep every intervening tag and length in the check. ASCII
            // separators prevent a character crossing fields.
            count >= 64 && short_headers && require_utf8(&data[start..end]).is_ok()
        };
        // Long strings that fill at least half of the frame share one
        // copy of it. A sparse run copies each string by itself.
        if long > 1
            && long_bytes.saturating_mul(2) >= data.len()
            && slot.as_ref().is_none_or(|parent| !parent.is_shared())
        {
            let verified = verified(limit);
            if let Some(windows) = Wire::ensure(slot, data).share_private(long) {
                return Self::merge_windows(out, windows, data, pos, start..end, limit, verified);
            }
        }
        // Retry individual fields on failure to retain the valid prefix and
        // the exact error cursor.
        if verified(limit) {
            loop {
                out.push(Self::checked_storage::<false>(slot, data, start, end)?);
                if end == limit {
                    *pos = end;
                    return Ok(());
                }
                start = end + 2;
                end = start + usize::from(data[end + 1]);
            }
        }
        loop {
            out.push(Self::from_parse_span(slot, data, start, end)?);
            if end == limit {
                return Ok(());
            }
            let first = data[end + 1];
            if first.is_ascii() {
                start = end + 2;
                end = start + usize::from(first);
                *pos = end;
            } else {
                *pos = end + 1;
                (start, end) = read_len_span(data, pos)?;
            }
        }
    }

    /// Store a run whose long strings share the parent. The scan has checked
    /// every tag, length and payload up to `limit`.
    #[inline(never)]
    fn merge_windows(
        out: &mut Vec<Self>,
        mut windows: RunWindows,
        data: &[u8],
        pos: &mut usize,
        first: core::ops::Range<usize>,
        limit: usize,
        verified: bool,
    ) -> Result<(), ParseError> {
        let (mut start, mut end) = (first.start, first.end);
        loop {
            let value = &data[start..end];
            if !verified {
                require_utf8(value)?;
            }
            out.push(if value.len() > Self::INLINE {
                Self(StrRepr::Wire(windows.window(start, end)))
            } else {
                Self::from_bytes(value)
            });
            if end == limit {
                return Ok(());
            }
            let first = data[end + 1];
            if first.is_ascii() {
                start = end + 2;
                end = start + usize::from(first);
                *pos = end;
            } else {
                *pos = end + 1;
                (start, end) = crate::wire::read_len_span(data, pos)?;
            }
        }
    }

    #[inline]
    fn checked_storage<const VERIFY: bool>(
        slot: &mut Option<Wire>,
        data: &[u8],
        rel_start: usize,
        rel_end: usize,
    ) -> Result<Self, ParseError> {
        let s = &data[rel_start..rel_end];
        if s.len() <= Self::INLINE {
            if VERIFY {
                require_utf8(s)?;
            }
            return Ok(Self::from_bytes(s));
        }
        if let Some(w) = slot
            .as_ref()
            .filter(|w| w.is_shared() && w.should_window_span(s.len()))
        {
            if VERIFY {
                require_utf8(s)?;
            }
            return Ok(Self(StrRepr::Wire(w.window(rel_start, rel_end))));
        }
        // Exact copy without pinning the parent: near-whole fields (the
        // parent copy would be pure overhead), sparse fields in large
        // frames (pinning would retain 4x or more of the field), or a final
        // field with no parent yet (no later field could share it).
        let copy_exact = s.len().saturating_add(8) >= data.len()
            || (rel_end == data.len() && slot.is_none())
            || (data.len() > Self::LARGE_FRAME && s.len().saturating_mul(4) < data.len());
        if s.len() <= Self::MEDIUM_OWNED_COPY && copy_exact {
            if VERIFY {
                require_utf8(s)?;
            }
            return Ok(Self(StrRepr::Owned(OwnedStr::from_bytes(s))));
        }
        if copy_exact {
            let _ = slot;
            return Ok(Self(StrRepr::Wire(Wire::from_utf8_payload(s)?)));
        }
        if let Some(parent) = slot.as_ref() {
            if VERIFY {
                require_utf8(s)?;
            }
            return Ok(Self::from_span(parent, rel_start, rel_end));
        }
        // Avoid copying an entire frame for a short string. Keep the
        // parent available to eager children if the remaining input
        // could still contain a string too large to inline.
        if s.len() <= crate::string::INLINE_CAP && data.len() - rel_end <= crate::string::INLINE_CAP
        {
            if VERIFY {
                require_utf8(s)?;
            }
            return Ok(Self::from_bytes(s));
        }
        if VERIFY {
            require_utf8(s)?;
        }
        Ok(Self(StrRepr::Wire(Wire::first_window(
            slot, data, rel_start, rel_end,
        ))))
    }

    /// Same copy strategy as [`Self::from_parse_span`], no UTF-8 check.
    ///
    /// proto2 `utf8_validation = NONE` (and editions NONE) must Parse
    /// `\x80`. Does not [`Wire::ensure`] the parent frame.
    #[inline]
    pub fn from_parse_span_unchecked(
        slot: &mut Option<Wire>,
        data: &[u8],
        rel_start: usize,
        rel_end: usize,
    ) -> Self {
        let s = &data[rel_start..rel_end];
        if s.len() <= Self::INLINE {
            return Self::from_bytes(s);
        }
        if let Some(w) = slot
            .as_ref()
            .filter(|w| w.is_shared() && w.should_window_span(s.len()))
        {
            return Self(StrRepr::Wire(w.window(rel_start, rel_end)));
        }
        let _ = slot;
        Self(StrRepr::Wire(Wire::from_slice(s)))
    }

    #[inline]
    pub fn from_bytes(s: &[u8]) -> Self {
        if s.is_empty() {
            Self(StrRepr::Empty)
        } else {
            Self(StrRepr::Owned(OwnedStr::from_bytes(s)))
        }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            StrRepr::Empty => b"",
            StrRepr::Wire(w) => w.as_slice(),
            StrRepr::Owned(s) => s.as_bytes(),
        }
    }

    pub fn as_view(&self) -> &ProtoStr {
        ProtoStr::from_bytes(self.as_bytes())
    }

    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }

    pub fn len(&self) -> usize {
        self.as_bytes().len()
    }
}

/// Owned protobuf `bytes`.
///
/// Values parsed from shared input at or above [`Self::SHARE_THRESHOLD`] keep
/// a window over it. Others own their payload in a [`Bytes`] buffer.
#[derive(Clone, Default)]
#[repr(transparent)]
pub struct ProtoBytes(BytesRepr);

/// Earlier name of [`ProtoBytes`] in generated code.
#[doc(hidden)]
pub type LazyBytes = ProtoBytes;

#[repr(usize)]
#[derive(Default)]
enum BytesRepr {
    #[default]
    Empty = 0,
    Wire(Wire),
    Owned(Bytes),
}

impl ProtoBytes {
    /// On `parse_bytes`, fields shorter than this are detached so that
    /// small values cannot keep a large shared frame alive. A one-byte
    /// value uses static storage. Larger values below the threshold are
    /// copied. Fields at or above the threshold share the parent frame.
    pub const SHARE_THRESHOLD: usize = 4096;

    /// An empty value.
    pub fn new() -> Self {
        Self::default()
    }

    /// Identity on the merged type. Generated setters written for earlier
    /// releases still call it.
    #[doc(hidden)]
    pub fn owned(s: Self) -> Self {
        s
    }

    /// Whether dropping this may run code of a buffer's owner.
    #[cfg(pbrs_std)]
    #[inline(always)]
    #[cfg_attr(
        feature = "fixed-kernel",
        allow(dead_code, reason = "only the default kernel asks")
    )]
    pub(crate) fn is_foreign(&self) -> bool {
        match &self.0 {
            BytesRepr::Empty => false,
            BytesRepr::Wire(wire) => wire.is_foreign(),
            BytesRepr::Owned(_) => true,
        }
    }

    pub(crate) fn from_shared(s: Bytes) -> Self {
        if s.is_empty() {
            Self(BytesRepr::Empty)
        } else {
            Self(BytesRepr::Owned(s))
        }
    }

    pub fn as_view(&self) -> &[u8] {
        self.as_bytes()
    }

    /// Owned copy of the contents. The escape hatch when a value must not
    /// retain a shared buffer (PK-09 `detach`).
    pub fn into_vec(self) -> Vec<u8> {
        // An external Bytes owner can panic in Drop. Keep the copy local
        // until the owner has retired so unwinding releases it too.
        let copy = self.as_bytes().to_vec();
        drop(self);
        copy
    }

    /// The contents in a buffer of their own. This is the present one, unless
    /// someone shares it.
    #[cfg(feature = "fixed-kernel")]
    pub(crate) fn into_buffer(self) -> Vec<u8> {
        match self.0 {
            BytesRepr::Owned(bytes) => bytes.into(),
            _ => self.into_vec(),
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Parse a bytes span from the parent message bytes.
    ///
    /// Spans below [`Self::SHARE_THRESHOLD`] are detached when the parent frame
    /// is shared, so a small field never pins the caller's buffer. Spans at
    /// or above the threshold window the parent. A private parent (the
    /// copying `parse` path) is windowed if already allocated. With no
    /// backing yet, a final field copies only its own payload when it fits
    /// within [`Self::SHARE_THRESHOLD`] or skips at least that many bytes.
    /// Generated `merge_inner` calls this with the message's wire slot.
    // Out of line: inlining splits the value into many small copies.
    #[inline(never)]
    pub fn from_parse_span(
        slot: &mut Option<Wire>,
        data: &[u8],
        rel_start: usize,
        rel_end: usize,
    ) -> Self {
        let len = rel_end.saturating_sub(rel_start);
        if len == 0 {
            return Self(BytesRepr::Empty);
        }
        if len <= Wire::INLINE && rel_end == data.len() && slot.is_none() {
            return Self(BytesRepr::Wire(Wire::detached(&data[rel_start..rel_end])));
        }
        Self::from_parent_span(slot, data, rel_start, rel_end)
    }

    #[inline(never)]
    fn from_parent_span(
        slot: &mut Option<Wire>,
        data: &[u8],
        rel_start: usize,
        rel_end: usize,
    ) -> Self {
        let len = rel_end - rel_start;
        if let Some(w) = slot.as_ref() {
            if !w.is_shared() || len >= Self::SHARE_THRESHOLD {
                return Self::from_wire(w.window(rel_start, rel_end));
            }
            return Self::detach_small(&data[rel_start..rel_end]);
        }
        if rel_end == data.len()
            && (len <= Self::SHARE_THRESHOLD
                || (rel_start >= Self::SHARE_THRESHOLD && data.len() <= u32::MAX as usize))
        {
            // No later field can use the parent. A large prefix may contain
            // many already decoded messages. Keep the original offset check
            // on the parent path for oversized frames.
            return Self(BytesRepr::Wire(Wire::detached(&data[rel_start..rel_end])));
        }
        Self::from_wire(Wire::ensure(slot, data).window(rel_start, rel_end))
    }

    /// Merge adjacent bytes fields starting at the first length. Used by
    /// generated parsers for one-byte tags.
    #[doc(hidden)]
    #[inline]
    pub fn merge_run(
        values: &mut crate::Repeated<Self>,
        slot: &mut Option<Wire>,
        data: &[u8],
        pos: &mut usize,
        tag: u8,
    ) -> Result<(), ParseError> {
        use crate::wire::read_len_span;
        if !tag.is_ascii() || tag < 10 || tag & 7 != 2 {
            return Err(ParseError::new("invalid bytes run"));
        }
        let (mut start, mut end) = read_len_span(data, pos)?;
        let run = LenRun::scan(data, start, end, tag, 0);
        if run.count == 1 {
            values.push(Self::from_parse_span(slot, data, start, end));
            return Ok(());
        }
        let out = values.reserve_run(run.count);
        let mut windows = None;
        if run.long > 1 && slot.as_ref().is_none_or(|parent| !parent.is_shared()) {
            windows = Wire::ensure(slot, data).share_private(run.long);
        }
        loop {
            out.push(match &mut windows {
                Some(windows) if start != end => Self(BytesRepr::Wire(windows.window(start, end))),
                _ => Self::from_parse_span(slot, data, start, end),
            });
            if end == run.limit {
                *pos = end;
                return Ok(());
            }
            // The scan has already checked this tag, length and payload.
            let first = data[end + 1];
            if first.is_ascii() {
                start = end + 2;
                end = start + usize::from(first);
            } else {
                *pos = end + 1;
                (start, end) = read_len_span(data, pos)?;
            }
        }
    }

    /// Same threshold policy as [`Self::from_parse_span`] for callers that
    /// already hold the parent [`Wire`] (map entry decode).
    #[inline]
    pub fn from_wire_span(wire: &Wire, rel_start: usize, rel_end: usize) -> Self {
        let len = rel_end.saturating_sub(rel_start);
        if len == 0 {
            return Self(BytesRepr::Empty);
        }
        if !wire.is_shared() || len >= Self::SHARE_THRESHOLD {
            return Self::from_wire(wire.window(rel_start, rel_end));
        }
        Self::detach_small(&wire.as_slice()[rel_start..rel_end])
    }

    // Out of line so that `from_parse_span` still inlines into parsers.
    #[inline(never)]
    fn detach_small(bytes: &[u8]) -> Self {
        let [byte] = bytes else {
            return Self::from_bytes(bytes);
        };
        // One immutable byte per possible value keeps clones shareable
        // without a heap allocation or a reference to the input frame.
        static OCTETS: [u8; 256] = {
            let mut table = [0; 256];
            let mut value = 0;
            loop {
                table[value as usize] = value;
                if value == u8::MAX {
                    break table;
                }
                value += 1;
            }
        };
        let value = core::slice::from_ref(&OCTETS[usize::from(*byte)]);
        Self(BytesRepr::Owned(Bytes::from_static(value)))
    }

    pub fn from_wire(w: Wire) -> Self {
        if w.as_slice().is_empty() {
            Self(BytesRepr::Empty)
        } else {
            Self(BytesRepr::Wire(w))
        }
    }

    /// Own a lone bytes field without retaining a copy of its wire header.
    #[doc(hidden)]
    #[inline(always)]
    pub fn from_borrowed(bytes: &[u8]) -> Self {
        // Keep the three forms apart here. Calling `from_bytes`, which picks
        // among them again, makes LLVM copy the value in small pieces.
        if !bytes.is_empty() && bytes.len() <= Wire::INLINE {
            Self(BytesRepr::Wire(Wire::detached(bytes)))
        } else if bytes.is_empty() {
            Self(BytesRepr::Empty)
        } else {
            Self(BytesRepr::Owned(Bytes::copy_from_slice(bytes)))
        }
    }

    pub fn from_bytes(s: &[u8]) -> Self {
        Self::copied(s)
    }

    /// [`Self::from_bytes`] for setters, which gain from inlining it. A parser
    /// that returns its message by value loses more to the larger body.
    #[inline(always)]
    pub(crate) fn copied(s: &[u8]) -> Self {
        if s.is_empty() {
            Self(BytesRepr::Empty)
        } else if s.len() <= Wire::INLINE {
            Self::inline(s)
        } else {
            Self(BytesRepr::Owned(Bytes::copy_from_slice(s)))
        }
    }

    /// Write a short value in whole words, as [`ProtoString::inline`] does.
    #[cfg(target_pointer_width = "64")]
    #[inline(always)]
    fn inline(s: &[u8]) -> Self {
        const { assert!(Wire::INLINE == 34) };
        // Word 0 is the tag of `BytesRepr::Wire`. The four bytes at 8 are the
        // tag of `WireInner::Inline`, which is zero. The buffer follows, then
        // the start of the window, also zero, and its end.
        let [a, b, c, d, e] = crate::string::load_words(s);
        let words = [
            1,
            (a << 32).to_le(),
            (a >> 32 | b << 32).to_le(),
            (b >> 32 | c << 32).to_le(),
            (c >> 32 | d << 32).to_le(),
            (d >> 32 | e << 32 | (s.len() as u64) << 56).to_le(),
        ];
        // SAFETY: `BytesRepr` is `repr(usize)` and `WireInner` is `repr(u32)`,
        // so their tags and fields have these offsets, and `Wire` between
        // them is transparent. The tags are valid, and so are any payload
        // bytes. The caller checked that the length fits.
        let value = unsafe { core::mem::transmute::<[u64; 6], Self>(words) };
        debug_assert_eq!(value.as_bytes(), s);
        value
    }

    #[cfg(not(target_pointer_width = "64"))]
    fn inline(s: &[u8]) -> Self {
        Self(BytesRepr::Wire(Wire::detached(s)))
    }

    /// Append [`Self::copied`] to a list. Each form writes its own value.
    #[inline(always)]
    pub(crate) fn push_copied(values: &mut Vec<Self>, s: &[u8]) {
        crate::repeated::push_in_place(values, |slot| {
            if s.is_empty() {
                slot.write(Self(BytesRepr::Empty))
            } else if s.len() <= Wire::INLINE {
                slot.write(Self::inline(s))
            } else {
                slot.write(Self(BytesRepr::Owned(Bytes::copy_from_slice(s))))
            }
        });
    }

    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            BytesRepr::Empty => b"",
            BytesRepr::Wire(w) => w.as_slice(),
            BytesRepr::Owned(s) => s,
        }
    }

    /// This field as a shareable buffer: a refcount clone for shared or
    /// owned backing, a copy for a privately-parsed wire window (PK-09; the
    /// one runtime method Phase 2 sends share).
    pub fn as_shared(&self) -> Bytes {
        match &self.0 {
            BytesRepr::Empty => Bytes::new(),
            BytesRepr::Wire(w) => w.as_bytes(),
            BytesRepr::Owned(s) => s.clone(),
        }
    }

    /// This field as a shareable buffer, when no copy is needed to obtain
    /// it (PK-11). `Some` for shared or owned backing (refcount clone);
    /// `None` for a privately-parsed wire window, where sharing would copy
    /// anyway and the caller should encode inline instead.
    pub fn shared_bytes(&self) -> Option<Bytes> {
        match &self.0 {
            BytesRepr::Empty => Some(Bytes::new()),
            BytesRepr::Wire(w) if w.is_shared() => Some(w.as_bytes()),
            BytesRepr::Wire(_) => None,
            BytesRepr::Owned(s) => Some(s.clone()),
        }
    }

    /// Whether [`Self::shared_bytes`] returns `Some`, without cloning or promoting storage.
    #[inline(always)]
    pub fn has_shared_bytes(&self) -> bool {
        match &self.0 {
            BytesRepr::Empty | BytesRepr::Owned(_) => true,
            BytesRepr::Wire(w) => w.is_shared(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }

    pub fn len(&self) -> usize {
        self.as_bytes().len()
    }
}

impl From<ProtoString> for ProtoBytes {
    fn from(s: ProtoString) -> Self {
        match s.0 {
            StrRepr::Empty => Self(BytesRepr::Empty),
            StrRepr::Wire(w) => Self(BytesRepr::Wire(w)),
            StrRepr::Owned(s) => Self::from_bytes(s.as_bytes()),
        }
    }
}

impl PartialEq for ProtoBytes {
    fn eq(&self, other: &Self) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}
impl Eq for ProtoBytes {}
impl core::hash::Hash for ProtoBytes {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.as_bytes().hash(state);
    }
}

/// Decode a selected eager Bytes-backed payload without retaining private wire.
///
/// Shared input is sliced without copying. Borrowed/private input copies only
/// this payload, so retaining the selected value does not retain a private
/// parent allocation. The span must already have been bounds-checked.
#[doc(hidden)]
#[inline]
pub fn parse_proto_bytes(wire: &Option<Wire>, data: &[u8], start: usize, end: usize) -> ProtoBytes {
    if start == end {
        return ProtoBytes::new();
    }
    match wire.as_ref().map(|wire| &wire.inner) {
        Some(WireInner::Shared { bytes, .. }) => ProtoBytes::from(bytes.slice(start..end)),
        _ => ProtoBytes::from(&data[start..end]),
    }
}

/// Windows of one private parent for a run of adjacent fields. Each takes a
/// reference that was counted in advance.
struct RunWindows {
    shares: Shares,
    start: u32,
    end: u32,
}

impl RunWindows {
    #[inline]
    fn window(&mut self, rel_start: usize, rel_end: usize) -> Wire {
        let base = self.start as usize;
        let (start, end) = (u32_offset(base, rel_start), u32_offset(base, rel_end));
        assert!(start <= end && end <= self.end);
        Wire::private(self.shares.take(), start, end)
    }
}

/// Adjacent length-delimited fields that share a one-byte tag.
struct LenRun {
    count: usize,
    /// How many payloads are too long to inline, and their total length.
    long: usize,
    long_bytes: usize,
    /// The end of the last complete payload.
    limit: usize,
    short_headers: bool,
}

impl LenRun {
    /// Look ahead from the end of the first payload, only through complete
    /// ones. The caller still sees a truncated suffix or a noncanonical tag
    /// in its normal parse loop.
    #[inline]
    fn scan(data: &[u8], start: usize, end: usize, tag: u8, inline: usize) -> Self {
        let mut run = Self {
            count: 0,
            long: 0,
            long_bytes: 0,
            limit: 0,
            short_headers: true,
        };
        let mut add = |len: usize| {
            run.count += 1;
            if len > inline {
                run.long += 1;
                run.long_bytes += len;
            }
        };
        add(end - start);
        let mut rest = &data[end..];
        while let [next, len, tail @ ..] = rest {
            if *next != tag {
                break;
            }
            if len.is_ascii() {
                let Some(next) = tail.get(usize::from(*len)..) else {
                    break;
                };
                add(usize::from(*len));
                rest = next;
            } else {
                let mut header = 1;
                let Ok((start, end)) = crate::wire::read_len_span(rest, &mut header) else {
                    break;
                };
                run.short_headers = false;
                add(end - start);
                rest = &rest[end..];
            }
        }
        run.limit = data.len() - rest.len();
        run
    }
}

/// Drop the elements of a repeated field. Strings and bytes from one parse
/// hold windows of the same buffer, so give those references back together.
pub(crate) fn drop_values<T>(values: Vec<T>) {
    if values.len() > 1 {
        if is_type::<T, LazyBytes>() {
            // SAFETY: T is LazyBytes.
            return release_run(
                unsafe { cast_vec::<T, LazyBytes>(values) },
                |value| match &value.0 {
                    BytesRepr::Empty => Held::Nothing,
                    BytesRepr::Wire(wire) => wire.held(),
                    BytesRepr::Owned(_) => Held::Other,
                },
            );
        }
        if is_type::<T, LazyStr>() {
            // SAFETY: T is LazyStr.
            return release_run(
                unsafe { cast_vec::<T, LazyStr>(values) },
                |value| match &value.0 {
                    StrRepr::Empty => Held::Nothing,
                    StrRepr::Wire(wire) => wire.held(),
                    StrRepr::Owned(_) => Held::Other,
                },
            );
        }
    }
    drop(values);
}

impl Clone for StrRepr {
    fn clone(&self) -> Self {
        match self {
            Self::Empty => Self::Empty,
            Self::Wire(wire) => Self::Wire(wire.clone_value()),
            Self::Owned(value) => Self::Owned(value.clone()),
        }
    }
}

impl Clone for BytesRepr {
    fn clone(&self) -> Self {
        match self {
            Self::Empty => Self::Empty,
            Self::Wire(wire) => Self::Wire(wire.clone_value()),
            Self::Owned(value) => Self::Owned(value.clone()),
        }
    }
}

/// Append clones of all the elements of a repeated field. Unlike a clone of
/// one element, these share the parent buffer that the source holds.
pub(crate) fn extend_values<T: Clone>(out: &mut Vec<T>, values: &[T]) {
    if is_type::<T, LazyBytes>() {
        // SAFETY: T is LazyBytes, so these are the same types.
        let (out, values) = unsafe {
            (
                &mut *core::ptr::from_mut(out).cast::<Vec<LazyBytes>>(),
                &*(core::ptr::from_ref(values) as *const [LazyBytes]),
            )
        };
        out.extend(values.iter().map(|value| match &value.0 {
            BytesRepr::Wire(wire) => ProtoBytes(BytesRepr::Wire(wire.clone())),
            _ => value.clone(),
        }));
    } else if is_type::<T, LazyStr>() {
        // SAFETY: T is LazyStr, so these are the same types.
        let (out, values) = unsafe {
            (
                &mut *core::ptr::from_mut(out).cast::<Vec<LazyStr>>(),
                &*(core::ptr::from_ref(values) as *const [LazyStr]),
            )
        };
        out.extend(values.iter().map(|value| match &value.0 {
            StrRepr::Wire(wire) => ProtoString(StrRepr::Wire(wire.clone())),
            _ => value.clone(),
        }));
    } else {
        out.extend_from_slice(values);
    }
}

/// Copy short values out of a large parent before the caller takes the
/// elements of a repeated field one by one.
pub(crate) fn detach_values<T>(values: &mut [T]) {
    if is_type::<T, LazyBytes>() {
        // SAFETY: T is LazyBytes, so this is the same type.
        let values = unsafe { &mut *(core::ptr::from_mut(values) as *mut [LazyBytes]) };
        for value in values {
            if let BytesRepr::Wire(wire) = &mut value.0 {
                if let Some(copy) = wire.own_copy() {
                    *wire = copy;
                }
            }
        }
    } else if is_type::<T, LazyStr>() {
        // SAFETY: T is LazyStr, so this is the same type.
        let values = unsafe { &mut *(core::ptr::from_mut(values) as *mut [LazyStr]) };
        for value in values {
            if let StrRepr::Wire(wire) = &mut value.0 {
                if let Some(copy) = wire.own_copy() {
                    *wire = copy;
                }
            }
        }
    }
}

/// Whether two types are the same, without requiring `T: 'static`.
#[inline(always)]
fn is_type<T, U: 'static>() -> bool {
    use core::any::TypeId;
    use core::marker::PhantomData;
    trait Id {
        fn id(&self) -> TypeId
        where
            Self: 'static;
    }
    impl<T> Id for PhantomData<T> {
        #[inline(always)]
        fn id(&self) -> TypeId
        where
            Self: 'static,
        {
            TypeId::of::<T>()
        }
    }
    let marker = PhantomData::<T>;
    let id: &dyn Id = &marker;
    // SAFETY: only the lifetime bound of the trait object changes. The
    // method reads no data. U has no lifetimes, so a T with an equal id
    // has none that this could hide.
    let id: &(dyn Id + 'static) = unsafe { core::mem::transmute(id) };
    id.id() == TypeId::of::<U>()
}

/// # Safety
///
/// `T` and `U` must be the same type.
unsafe fn cast_vec<T, U>(values: Vec<T>) -> Vec<U> {
    let mut values = core::mem::ManuallyDrop::new(values);
    // SAFETY: the parts come from a live vector of the same element type,
    // and ManuallyDrop leaves this as the only owner.
    unsafe { Vec::from_raw_parts(values.as_mut_ptr().cast(), values.len(), values.capacity()) }
}

/// The part of a value that needs a drop.
enum Held<'a> {
    Nothing,
    /// One reference to a private buffer, and nothing else.
    Buffer(&'a SharedBuf),
    Other,
}

#[inline]
fn release_run<T>(mut values: Vec<T>, held_by: impl Fn(&T) -> Held<'_>) {
    let len = values.len();
    let first = values.as_mut_ptr();
    // SAFETY: zero is in bounds. A panic below leaks the remaining values.
    unsafe { values.set_len(0) };
    let mut held: Option<(SharedBuf, usize)> = None;
    for index in 0..len {
        // SAFETY: the vector still owns its allocation, and each of the
        // first `len` slots holds a value that this loop visits once.
        let slot = unsafe { first.add(index) };
        // SAFETY: as above. The borrow ends before the slot is consumed.
        let buf = match held_by(unsafe { &*slot }) {
            Held::Nothing => continue,
            Held::Buffer(buf) if !buf.is_unique() => buf,
            _ => {
                // SAFETY: the value is live and nothing uses the slot again.
                unsafe { core::ptr::drop_in_place(slot) };
                continue;
            }
        };
        if let Some((first, others)) = &mut held {
            if first.same(buf) {
                // The slot's reference is counted here and not dropped.
                *others += 1;
                continue;
            }
        }
        // SAFETY: this takes the slot's only owned part. Nothing uses the
        // slot again.
        let buf = unsafe { core::ptr::read(buf) };
        if let Some((first, others)) = held.replace((buf, 0)) {
            // SAFETY: each counted value owned one reference to `first`.
            unsafe { first.release(others) };
        }
    }
    if let Some((first, others)) = held {
        // SAFETY: as above.
        unsafe { first.release(others) };
    }
}

/// Generated messages implement this so [`LazyMsg`] can validate without
/// constructing `T`, then materialize on first getter.
pub trait MergeBytes: Default + Sized {
    fn merge_inner(
        &mut self,
        wire: &Wire,
        pos: &mut usize,
        depth: u32,
        enforce: bool,
        until: Option<u32>,
    ) -> Result<(), crate::error::ParseError>;
    /// Materialize wire that the generated parser has already validated.
    ///
    /// The default keeps older and handwritten implementations on their
    /// checked merge path. New generated code skips redundant descendant
    /// validation while retaining checked decoding of the materialized fields.
    #[doc(hidden)]
    fn merge_prevalidated(
        &mut self,
        wire: &Wire,
        pos: &mut usize,
        depth: u32,
        enforce: bool,
        until: Option<u32>,
    ) -> Result<(), crate::error::ParseError> {
        self.merge_inner(wire, pos, depth, enforce, until)
    }

    fn validate_inner(
        wire: &Wire,
        pos: &mut usize,
        depth: u32,
    ) -> Result<(), crate::error::ParseError> {
        let mut tmp = Self::default();
        tmp.merge_inner(wire, pos, depth, true, None)
    }
}

struct LazyInner<T> {
    parsed: MemoCell<T>,
    wire: Option<Wire>,
    prevalidated: bool,
}

impl<T> Default for LazyInner<T> {
    fn default() -> Self {
        Self {
            parsed: MemoCell::new(),
            wire: None,
            prevalidated: false,
        }
    }
}

impl<T> LazyInner<T> {
    fn parsed(value: T, wire: Option<Wire>) -> Self {
        Self {
            parsed: MemoCell::from(value),
            wire,
            prevalidated: false,
        }
    }
}

impl<T> LazyInner<T> {
    /// A boxed child with a default value and no wire. The parts are written
    /// in place, because copying a fresh child costs more than filling it.
    #[cfg(pbrs_std)]
    #[inline(always)]
    fn boxed_default() -> Box<Self>
    where
        T: Default,
    {
        let mut inner = Box::<Self>::new_uninit();
        let at = inner.as_mut_ptr();
        // SAFETY: the box has room for every field, and each is written once.
        // T::default() runs before its slot is written, so a panic there
        // only frees the box.
        unsafe {
            (&raw mut (*at).wire).write(None);
            (&raw mut (*at).prevalidated).write(false);
            MemoCell::write_ready(&raw mut (*at).parsed, T::default());
            inner.assume_init()
        }
    }

    #[cfg(not(pbrs_std))]
    fn boxed_default() -> Box<Self>
    where
        T: Default,
    {
        Box::new(Self::parsed(T::default(), None))
    }
}

impl<T: MergeBytes> LazyInner<T> {
    #[inline(never)]
    fn first_read(&self) -> &T {
        self.parsed.get_or_init(|| self.materialize())
    }

    #[inline(always)]
    fn materialize(&self) -> T {
        let mut value = T::default();
        if let Some(wire) = &self.wire {
            let mut pos = 0;
            let _ = if self.prevalidated {
                value.merge_prevalidated(wire, &mut pos, 0, true, None)
            } else {
                value.merge_inner(wire, &mut pos, 0, true, None)
            };
        }
        value
    }
}

/// A length-delimited child. The absent state is a null pointer.
/// Parsing checks the child and retains its wire for forwarding. Small
/// private leaves may populate the same cache during validation. Other
/// children materialize on the first getter or edit.
pub struct LazyMsg<T> {
    inner: Option<Box<LazyInner<T>>>,
}

impl<T> Default for LazyMsg<T> {
    #[inline]
    fn default() -> Self {
        Self { inner: None }
    }
}

impl<T> LazyMsg<T> {
    pub fn from_wire(w: Wire) -> Self {
        Self::from_wire_state(w, false)
    }

    /// Store a child whose complete wire was checked by generated validation.
    ///
    /// Internal generated-code support, not an input-validation entry point.
    /// Raw or handwritten input should use `from_wire` and the ordinary checked
    /// parse API. The provenance flag does not make this a validation function.
    #[doc(hidden)]
    pub fn from_validated_wire(w: Wire) -> Self {
        Self::from_wire_state(w, true)
    }

    fn from_wire_state(w: Wire, prevalidated: bool) -> Self {
        let mut inner = Box::<LazyInner<T>>::default();
        inner.wire = Some(w);
        inner.prevalidated = prevalidated;
        Self { inner: Some(inner) }
    }

    /// Validate small private children directly in their final slot.
    /// Retain the exact original bytes for forwarding until the first edit.
    #[doc(hidden)]
    #[inline(always)]
    pub fn parse_child<const LEAF: bool>(
        parent: &mut Option<Wire>,
        data: &[u8],
        span: core::ops::Range<usize>,
        depth: u32,
        prevalidated: bool,
        validate: impl FnOnce(&Wire, &mut usize, u32) -> Result<(), ParseError>,
        merge: impl FnOnce(&mut T, &[u8], u32) -> Result<(), ParseError>,
    ) -> Result<Self, ParseError>
    where
        T: Default,
    {
        let payload = &data[span.clone()];
        // Every string in a small leaf fits inline after the shortest
        // possible tag and length. For recursive schemas, only accept a
        // terminal scalar here so reading one level never walks a tree.
        let small = if LEAF {
            payload.len() <= LazyStr::INLINE + 2
        } else {
            matches!(payload, [key, _] if key & 7 == 0)
        };
        // In alloc-only builds the cache boxes its value separately.
        // Keep that allocation deferred until the first read.
        if cfg!(pbrs_std)
            && small
            && payload.len() <= Wire::INLINE
            && data.len() <= u32::MAX as usize
            && core::mem::size_of::<T>() <= 128
            && matches!(
                parent,
                None | Some(Wire {
                    inner: WireInner::Inline { .. }
                })
            )
        {
            let mut inner = Box::<LazyInner<T>>::default();
            inner.parsed = MemoCell::from(T::default());
            merge(
                inner.parsed.get_mut().expect("initialized child"),
                payload,
                depth,
            )?;
            let stored = Wire::append_inline(&mut inner.wire, payload);
            debug_assert!(stored);
            return Ok(Self { inner: Some(inner) });
        }
        let wire = Wire::child_window(parent, data, span.start, span.end);
        if !prevalidated {
            validate(&wire, &mut 0, depth)?;
        }
        Ok(Self::from_validated_wire(wire))
    }

    /// Children up to this many bytes are read together with their parent.
    const READ_AHEAD: usize = 512;

    /// Store a child while its parent is read from checked wire.
    ///
    /// Reading a small tree in one pass needs no reference to the shared
    /// bytes and no cache publication for each level. A child read this way
    /// keeps no wire. The wire of an unedited ancestor covers it, and an edit
    /// has to go through that ancestor.
    #[doc(hidden)]
    #[inline(always)]
    pub fn read_child(
        parent: &mut Option<Wire>,
        data: &[u8],
        span: core::ops::Range<usize>,
        depth: u32,
        merge: impl FnOnce(
            &mut T,
            &[u8],
            &mut Option<Wire>,
            &mut usize,
            u32,
            bool,
            Option<u32>,
        ) -> Result<(), ParseError>,
    ) -> Result<Self, ParseError>
    where
        T: Default,
    {
        // In alloc-only builds the cache boxes its value separately.
        if cfg!(pbrs_std)
            && span.len() <= Self::READ_AHEAD
            && core::mem::size_of::<T>() <= 256
            && parent.as_ref().is_none_or(|parent| !parent.is_shared())
        {
            let mut inner = LazyInner::<T>::boxed_default();
            let Some(value) = inner.parsed.get_mut() else {
                return Err(ParseError::new("missing child"));
            };
            merge(value, &data[span], &mut None, &mut 0, depth, true, None)?;
            return Ok(Self { inner: Some(inner) });
        }
        let wire = Wire::child_window(parent, data, span.start, span.end);
        Ok(Self::from_validated_wire(wire))
    }

    pub fn from_parsed(msg: T, w: Wire) -> Self {
        Self {
            inner: Some(Box::new(LazyInner::parsed(msg, Some(w)))),
        }
    }

    /// Replace this field with an owned child and forget any cached wire.
    /// Generated setters use this after clearing conflicting oneof members.
    #[doc(hidden)]
    // Keep allocation and drop work off the stack of recursive builders,
    // including leaf calls that never set a child.
    #[inline(never)]
    pub fn set_owned(&mut self, msg: T) {
        let owned = LazyInner::parsed(msg, None);
        match &mut self.inner {
            Some(inner) => **inner = owned,
            None => self.inner = Some(Box::new(owned)),
        }
    }

    pub fn from_owned(msg: T) -> Self {
        Self {
            inner: Some(Box::new(LazyInner::parsed(msg, None))),
        }
    }

    #[inline]
    pub fn is_some(&self) -> bool {
        self.inner.is_some()
    }

    #[inline]
    pub fn is_none(&self) -> bool {
        self.inner.is_none()
    }

    #[inline]
    pub fn as_deref(&self) -> Option<&T>
    where
        T: MergeBytes,
    {
        let inner = self.inner.as_ref()?;
        Some(match inner.parsed.get() {
            Some(value) => value,
            None => inner.first_read(),
        })
    }

    /// Fill a field that the caller has seen to be absent.
    #[doc(hidden)]
    #[inline(always)]
    pub fn fill(&mut self, child: Self) {
        let absent = core::mem::replace(self, child);
        debug_assert!(absent.inner.is_none());
        // An absent field owns nothing. Leave out its drop code.
        core::mem::forget(absent);
    }

    pub fn wire_bytes(&self) -> Option<&[u8]> {
        self.inner
            .as_ref()
            .and_then(|i| i.wire.as_ref())
            .map(|w| w.as_slice())
    }

    /// Wire preserved from the parsed field, if it has not been mutated.
    #[doc(hidden)]
    #[inline]
    pub fn cached_wire(&self) -> Option<&Wire> {
        self.inner.as_ref().and_then(|i| i.wire.as_ref())
    }

    /// Offer cached, eligible child wire to a shared-capable sink.
    ///
    /// The length-delimited header has already been written by the caller.
    #[doc(hidden)]
    pub fn put_shared_cached_payload(&self, out: &mut impl crate::WireOut) -> bool {
        if let Some(bytes) = self.cached_wire().and_then(Wire::shared_for_encode) {
            out.put_shared(bytes);
            true
        } else {
            false
        }
    }

    pub fn get_or_insert(&mut self) -> &mut T
    where
        T: MergeBytes,
    {
        let inner = self.inner.get_or_insert_with(Box::default);
        if inner.parsed.get_mut().is_none() {
            inner.parsed = MemoCell::from(inner.materialize());
        }
        inner.wire = None;
        inner.parsed.get_mut().expect("lazy parsed")
    }

    pub fn clear(&mut self) {
        self.inner = None;
    }
}

impl<T: Clone> Clone for LazyMsg<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.as_ref().map(|i| {
                let parsed = i
                    .parsed
                    .get()
                    .cloned()
                    .map_or_else(MemoCell::new, MemoCell::from);
                Box::new(LazyInner {
                    parsed,
                    wire: i.wire.clone(),
                    prevalidated: i.prevalidated,
                })
            }),
        }
    }
}

impl<T> crate::rt::MergeStorage for LazyMsg<T>
where
    T: MergeBytes + Clone + crate::MergeFrom + crate::Proxied + crate::AsView<Proxied = T>,
{
    fn merge_storage(&mut self, from: &Self) {
        if self.is_none() {
            *self = from.clone();
        } else if let Some(from) = from.as_deref() {
            self.get_or_insert().merge_from(from.as_view());
        }
    }
}

impl<T: MergeBytes + PartialEq> PartialEq for LazyMsg<T> {
    fn eq(&self, other: &Self) -> bool {
        self.as_deref() == other.as_deref()
    }
}

impl<T: MergeBytes + core::fmt::Debug> core::fmt::Debug for LazyMsg<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&self.as_deref(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::{BytesRepr, StrRepr};
    use super::{LazyBytes, LazyStr, Wire};
    use crate::ProtoString;
    use bytes::Bytes;

    #[test]
    fn setters_and_lists_keep_short_values_of_every_length() {
        use crate::__internal::Private;
        use crate::proxied::IntoProxied;

        // Every byte is different, so a wrong shift or overlap shows.
        let input: String = (33..33 + 48u8).map(char::from).collect();
        let (mut strings, mut bytes) = (Vec::<ProtoString>::new(), Vec::<LazyBytes>::new());
        for len in 0..=input.len() {
            let text = &input[..len];
            let string: ProtoString = text.into_proxied(Private);
            assert_eq!(string.as_bytes(), text.as_bytes());
            assert_eq!(string, ProtoString::from_bytes(text.as_bytes()));
            assert_eq!(string.clone(), string);
            text.push_proxied(Private, &mut strings);

            let blob: LazyBytes = text.as_bytes().into_proxied(Private);
            assert_eq!(blob.as_bytes(), text.as_bytes());
            assert_eq!(blob.clone(), blob);
            text.as_bytes().push_proxied(Private, &mut bytes);
        }
        assert_eq!((strings.len(), bytes.len()), (49, 49));
        for (len, (string, blob)) in strings.iter().zip(&bytes).enumerate() {
            assert_eq!(string.as_bytes(), &input.as_bytes()[..len]);
            assert_eq!(blob.as_bytes(), &input.as_bytes()[..len]);
        }
        let high = [0xff; 34];
        for len in 0..=high.len() {
            assert_eq!(LazyBytes::copied(&high[..len]).as_bytes(), &high[..len]);
        }
    }

    #[test]
    fn inline_runs_preserve_all_splits_and_refuse_excess_bytes() {
        let input: Vec<u8> = (0..=Wire::INLINE as u8).collect();
        for len in 1..=Wire::INLINE {
            for split in 0..=len {
                let mut slot = None;
                assert!(Wire::append_inline(&mut slot, &input[..split]));
                assert!(Wire::append_inline(&mut slot, &input[split..len]));
                assert_eq!(slot.as_ref().map(Wire::as_slice), Some(&input[..len]));
                assert!(!Wire::append_inline(&mut slot, &input[len..]));
                assert_eq!(slot.as_ref().map(Wire::as_slice), Some(&input[..len]));
            }
        }
    }

    #[test]
    fn child_windows_preserve_ranges_and_existing_owners() {
        assert!(size_of::<Wire>() <= size_of::<bytes::Bytes>() + 8);
        assert_eq!(size_of::<Option<Wire>>(), size_of::<Wire>());
        for len in 1..=Wire::INLINE + 1 {
            let frame: Vec<u8> = (0..len + 3).map(|n| n as u8).collect();
            let mut slot = None;
            let child = Wire::child_window(&mut slot, &frame, 2, 2 + len);
            assert_eq!(slot.is_some(), len > Wire::INLINE);
            assert_eq!(child.as_slice(), &frame[2..2 + len]);
            let copy = child.clone().window(1, len);
            drop((slot, child));
            assert_eq!(copy.as_slice(), &frame[3..2 + len]);
            assert_eq!(copy.as_bytes(), &frame[3..2 + len]);

            let mut slot = None;
            let tail = Wire::child_window(&mut slot, &frame, 3, frame.len());
            assert!(slot.is_none());
            assert_eq!(tail.as_slice(), &frame[3..]);

            let shared = bytes::Bytes::from(frame);
            let mut slot = Some(Wire::from_bytes(shared.clone()));
            let child = Wire::child_window(&mut slot, &shared, 1, 1 + len);
            assert!(child.is_shared());
            assert_eq!(child.as_slice().as_ptr(), shared[1..].as_ptr());
        }
    }

    #[test]
    fn default_bytes_span_policy_matches_direct_and_map_paths() {
        for len in [1, 16, 23, 24, 4095, 4096, 4097] {
            for padding in [0, 1, 8192] {
                let frame = bytes::Bytes::from(vec![0x9b; len + padding]);
                let shared_wire = Wire::from_bytes(frame.clone());
                let mut slot = Some(shared_wire.clone());
                let direct = LazyBytes::from_parse_span(&mut slot, &frame, 0, len);
                let map = LazyBytes::from_wire_span(&shared_wire, 0, len);
                for value in [&direct, &map] {
                    assert_eq!(value.as_bytes(), &frame[..len]);
                    assert_eq!(
                        value.as_bytes().as_ptr() == frame.as_ptr(),
                        len >= LazyBytes::SHARE_THRESHOLD,
                        "shared parent: len={len}, padding={padding}"
                    );
                }

                let private_wire = Wire::from_slice(&frame);
                let private_ptr = private_wire.as_slice().as_ptr();
                let mut slot = Some(private_wire.clone());
                let direct = LazyBytes::from_parse_span(&mut slot, &frame, 0, len);
                let map = LazyBytes::from_wire_span(&private_wire, 0, len);
                for value in [&direct, &map] {
                    assert_eq!(value.as_bytes(), &frame[..len]);
                    assert_eq!(value.as_bytes().as_ptr(), private_ptr);
                }
            }
        }
    }

    #[test]
    fn final_bytes_field_does_not_need_a_parent_copy() {
        let data = [0x91; 36];
        let mut slot = None;
        let final_field = LazyBytes::from_parse_span(&mut slot, &data, 4, data.len());
        assert_eq!(final_field.as_bytes(), &data[4..]);
        assert!(final_field.shared_bytes().is_none());
        assert!(slot.is_none());

        let first = LazyBytes::from_parse_span(&mut slot, &data, 4, 20);
        let second = LazyBytes::from_parse_span(&mut slot, &data, 24, data.len());
        let parent = slot.as_ref().expect("earlier field created a parent wire");
        assert_eq!(first.as_bytes().as_ptr(), parent.as_slice()[4..].as_ptr());
        assert_eq!(second.as_bytes().as_ptr(), parent.as_slice()[24..].as_ptr());
    }

    #[test]
    fn final_bytes_field_copy_limit() {
        for len in [LazyBytes::SHARE_THRESHOLD, LazyBytes::SHARE_THRESHOLD + 1] {
            let data = alloc::vec![0x91; len + 4];
            let mut slot = None;
            let field = LazyBytes::from_parse_span(&mut slot, &data, 4, data.len());
            assert_eq!(field.as_bytes(), &data[4..]);
            assert_eq!(slot.is_none(), len == LazyBytes::SHARE_THRESHOLD);
        }
    }

    #[test]
    fn large_final_bytes_skip_an_unbacked_large_prefix() {
        let limit = LazyBytes::SHARE_THRESHOLD;
        for prefix in [limit - 1, limit, limit + 1, 98_370] {
            for len in [limit - 1, limit, limit + 1, 16_384] {
                let mut data = alloc::vec![0x6e; prefix + len];
                data[..prefix].fill(0x23);
                let mut slot = None;
                let value = LazyBytes::from_parse_span(&mut slot, &data, prefix, data.len());
                assert_eq!(value.as_bytes(), &data[prefix..]);
                assert_eq!(slot.is_none(), len <= limit || prefix >= limit);
                assert!(value.shared_bytes().is_none());

                let saved = value.clone();
                drop((value, slot, data));
                assert_eq!(saved.as_bytes().len(), len);
                assert!(saved.as_bytes().iter().all(|&b| b == 0x6e));
            }
        }
    }

    #[test]
    fn large_nonfinal_bytes_keep_the_parent_for_later_fields() {
        let n = LazyBytes::SHARE_THRESHOLD;
        let data = alloc::vec![0x61; 4 * n];
        let mut slot = None;
        let first = LazyBytes::from_parse_span(&mut slot, &data, n, 2 * n + 1);
        let second = LazyBytes::from_parse_span(&mut slot, &data, 2 * n + 1, data.len());
        let parent = slot.as_ref().unwrap().as_slice();
        assert_eq!(first.as_bytes().as_ptr(), parent[n..].as_ptr());
        assert_eq!(second.as_bytes().as_ptr(), parent[2 * n + 1..].as_ptr());

        let input = bytes::Bytes::copy_from_slice(&data);
        let mut slot = Some(Wire::from_bytes(input.clone()));
        let field = LazyBytes::from_parse_span(&mut slot, &input, n, input.len());
        assert_eq!(field.as_bytes().as_ptr(), input[n..].as_ptr());
    }

    #[test]
    fn bytes_from_vec_transfers_payload_with_exact_and_spare_capacity() {
        for len in [1, 16, 4096] {
            for capacity in [len, len * 2] {
                let mut payload = Vec::with_capacity(capacity);
                payload.resize(len, 0x9d);
                let ptr = payload.as_ptr();
                let bytes = LazyBytes::from(payload);
                assert_eq!(bytes.as_bytes().as_ptr(), ptr);
                assert_eq!(bytes.as_bytes(), vec![0x9d; len]);

                let cloned = bytes.clone();
                let shared = bytes.as_shared();
                assert_eq!(cloned.as_bytes().as_ptr(), ptr);
                assert_eq!(shared.as_ptr(), ptr);
                drop(bytes);
                drop(cloned);
                assert_eq!(shared.as_ptr(), ptr);
                assert_eq!(shared.as_ref(), vec![0x9d; len]);
            }
        }
    }

    #[test]
    fn bytes_from_empty_vec_releases_spare_capacity() {
        let bytes = LazyBytes::from(Vec::with_capacity(4096));
        assert!(matches!(bytes.0, BytesRepr::Empty));
        assert!(bytes.as_bytes().is_empty());
        assert!(bytes.as_shared().is_empty());
    }

    #[test]
    fn runs_share_a_parent_and_drop_next_to_other_values() {
        let field = |out: &mut Vec<u8>, value: &[u8]| {
            out.push(10);
            crate::wire::encode_varint(out, value.len() as u64);
            out.extend_from_slice(value);
        };
        // Cover the inline limit, two-byte lengths and empty values.
        let lengths = [0, 1, 23, 24, 34, 35, 127, 128, 300, 0, 40];
        for count in [1, 2, 3, 11, 70] {
            let values: Vec<Vec<u8>> = (0..count)
                .map(|i| vec![b'a' + (i % 26) as u8; lengths[i % lengths.len()]])
                .collect();
            let mut data = Vec::new();
            values.iter().for_each(|value| field(&mut data, value));
            let run_end = data.len();
            // An incomplete field stays for the caller to report.
            data.extend([10, 9, b'x']);
            for shared in [false, true] {
                let parent = || shared.then(|| Wire::from_bytes(Bytes::copy_from_slice(&data)));
                let mut pos = 1;
                let mut bytes = crate::Repeated::<LazyBytes>::default();
                LazyBytes::merge_run(&mut bytes, &mut parent(), &data, &mut pos, 10).unwrap();
                assert_eq!(pos, run_end);
                let mut pos = 1;
                let mut strings = crate::Repeated::<LazyStr>::default();
                LazyStr::merge_run(&mut strings, &mut parent(), &data, &mut pos, 10).unwrap();
                assert_eq!(pos, run_end);
                assert!(bytes.iter().map(LazyBytes::as_bytes).eq(&values));
                assert!(strings.iter().map(LazyStr::as_bytes).eq(&values));

                // Values that outlive the field keep the parent. Values from
                // elsewhere interrupt the group that drops together.
                let kept = bytes.get(count / 2).unwrap().clone();
                let other = Wire::from_slice(&[7; 100]);
                bytes.as_mut_slice()[0] = LazyBytes::from_wire(other.window(1, 90));
                bytes.push(LazyBytes::from_wire(other.window(0, 100)));
                bytes.push(LazyBytes::from(vec![1; 64]));
                bytes.push(LazyBytes::from_wire(other));
                drop(bytes);
                drop(strings);
                assert_eq!(kept.as_bytes(), values[count / 2]);
            }
        }
    }

    #[test]
    fn a_value_taken_from_a_list_does_not_hold_the_list() {
        let mut data = Vec::new();
        for _ in 0..64 {
            data.extend([10, 40]);
            data.extend([b'x'; 40]);
        }
        let parse = || {
            let mut strings = crate::Repeated::<LazyStr>::default();
            LazyStr::merge_run(&mut strings, &mut None, &data, &mut 1, 10).unwrap();
            strings
        };
        let parent = |value: &LazyStr| match &value.0 {
            StrRepr::Wire(Wire {
                inner: super::WireInner::Private { buf, .. },
            }) => buf.as_slice().len(),
            _ => panic!("expected a private window"),
        };
        let list = parse();
        assert_eq!(parent(list.get(3).unwrap()), data.len());
        // One element gets its own copy. A copy of the list still shares.
        assert_eq!(parent(&list.get(3).unwrap().clone()), 40);
        assert_eq!(parent(list.clone().get(3).unwrap()), data.len());
        for value in parse().into_vec() {
            assert_eq!(parent(&value), 40);
            assert_eq!(value.as_bytes(), [b'x'; 40]);
        }

        let mut bytes = crate::Repeated::<LazyBytes>::default();
        LazyBytes::merge_run(&mut bytes, &mut None, &data, &mut 1, 10).unwrap();
        let copy = bytes.get(9).unwrap().clone();
        let BytesRepr::Wire(wire) = &copy.0 else {
            panic!("expected a window");
        };
        assert_eq!(wire.own_copy().map(|_| ()), None);
        assert_eq!(copy.as_bytes(), [b'x'; 40]);
        assert!(
            bytes
                .clone()
                .into_vec()
                .iter()
                .all(|v| v.as_bytes() == [b'x'; 40])
        );
    }

    #[test]
    fn a_shared_string_run_keeps_the_prefix_before_invalid_utf8() {
        let mut data = Vec::new();
        for byte in [b'a', b'b', 0xff, b'c'] {
            data.extend([10, 40]);
            data.extend([byte; 40]);
        }
        let (mut slot, mut pos) = (None, 1);
        let mut strings = crate::Repeated::<LazyStr>::default();
        assert!(LazyStr::merge_run(&mut strings, &mut slot, &data, &mut pos, 10).is_err());
        assert_eq!(strings.len(), 2);
        assert_eq!(pos, 3 * 42);
        assert!(slot.is_some());
    }

    #[test]
    fn short_ascii_check_matches_the_standard_one() {
        for len in 0..64 {
            let mut bytes = vec![0x7f; len];
            assert!(super::is_short_ascii(&bytes));
            for index in 0..len {
                bytes[index] = 0x80;
                assert!(!super::is_short_ascii(&bytes), "{len} {index}");
                bytes[index] = 0x7f;
            }
        }
    }

    #[test]
    fn from_parse_span_skips_parent_arc_when_inline() {
        // hello name "ada" (3 ≤ 23): copy into ProtoString, no parent Arc.
        let data = b"ada";
        let mut slot = None;
        let s = LazyStr::from_parse_span(&mut slot, data, 0, data.len()).unwrap();
        assert_eq!(s.as_view(), "ada");
        assert!(
            slot.is_none(),
            "inline string must not Wire::ensure the parent frame"
        );
        assert!(matches!(s.0, StrRepr::Owned(_)));
    }

    #[test]
    fn from_parse_span_near_whole_medium_owns_payload() {
        let data = [b'x'; 24];
        let mut slot = None;
        let s = LazyStr::from_parse_span(&mut slot, &data, 0, data.len()).unwrap();
        assert_eq!(s.as_bytes(), &data);
        assert!(
            slot.is_none(),
            "near-whole medium string does not Wire::ensure the parent"
        );
        assert!(matches!(s.0, StrRepr::Owned(_)));
    }

    #[test]
    fn from_parse_span_large_near_whole_copies_payload_wire() {
        let data = [b'x'; 4096];
        let mut slot = None;
        let s = LazyStr::from_parse_span(&mut slot, &data, 0, data.len()).unwrap();
        assert_eq!(s.as_bytes(), &data);
        assert!(slot.is_none());
        assert!(matches!(s.0, StrRepr::Wire(_)));
    }

    #[test]
    fn checked_string_uses_inline_space_before_copying_a_parent() {
        for len in [23, 24, 25, 26, 27, 30, 31, 80] {
            let end = 10 + len;
            for remaining in [0, 26, 27, 30, 31, 80] {
                let mut data = vec![0u8; end + remaining];
                data[10..end].fill(b'x');
                for mut slot in [
                    None,
                    Some(Wire::from_slice(&data)),
                    Some(Wire::from_bytes(bytes::Bytes::copy_from_slice(&data))),
                ] {
                    let had_parent = slot.is_some();
                    let cap = crate::string::INLINE_CAP;
                    // Nothing after a final field can share a new parent.
                    let last = remaining == 0 && !had_parent;
                    let inline =
                        len <= 23 || (len <= cap && !had_parent && remaining <= cap) || last;
                    let field = LazyStr::from_parse_span(&mut slot, &data, 10, end).unwrap();
                    assert_eq!(slot.is_some(), had_parent || !inline);
                    if !inline {
                        let parent = slot.as_ref().unwrap().as_slice();
                        assert_eq!(parent, data.as_slice());
                        assert!(core::ptr::eq(field.as_bytes(), &parent[10..end]));
                    }
                    drop(slot);
                    assert_eq!(field.as_bytes(), &data[10..end]);
                    assert_eq!(matches!(field.0, StrRepr::Owned(_)), inline);
                    assert_eq!(matches!(field.0, StrRepr::Wire(_)), !inline);
                }
            }
        }
    }

    #[test]
    fn sparse_short_field_does_not_pin_large_parent_frame() {
        // PK-15 retained memory: a 24-200 byte field in a large frame copies
        // to exact owned storage. No parent Arc is created (slot stays None),
        // so the short field cannot pin the large frame.
        for (len, frame) in [(24usize, 2050usize), (80, 2050), (200, 2050), (24, 1025)] {
            let mut data = vec![0u8; frame];
            data[10..10 + len].fill(b'x');
            let mut slot = None;
            let s = LazyStr::from_parse_span(&mut slot, &data, 10, 10 + len).unwrap();
            assert_eq!(s.as_bytes(), &vec![b'x'; len]);
            assert!(
                slot.is_none(),
                "len {len} in {frame}B frame must not Wire::ensure the parent"
            );
            assert!(
                matches!(s.0, StrRepr::Owned(_)),
                "len {len} in {frame}B frame must copy to owned storage"
            );
        }
    }

    #[test]
    fn sparse_large_field_uses_payload_wire_not_parent() {
        // 300-byte field in a 2050-byte frame: payload-only Wire copy, no
        // parent Arc, so the large frame is not pinned either.
        let mut data = vec![0u8; 2050];
        data[10..310].fill(b'x');
        let mut slot = None;
        let s = LazyStr::from_parse_span(&mut slot, &data, 10, 310).unwrap();
        assert_eq!(s.as_bytes(), &vec![b'x'; 300]);
        assert!(slot.is_none());
        assert!(matches!(s.0, StrRepr::Wire(_)));
    }

    #[test]
    fn dense_medium_field_still_shares_parent_frame() {
        // 43-byte field in a 163-byte frame (kernel-strings-like): dense and
        // small, so historical parent windowing is preserved.
        let mut data = vec![0u8; 163];
        data[10..53].fill(b'x');
        let mut slot = None;
        let s = LazyStr::from_parse_span(&mut slot, &data, 10, 53).unwrap();
        assert_eq!(s.as_bytes(), &vec![b'x'; 43]);
        assert!(slot.is_some());
        assert!(matches!(s.0, StrRepr::Wire(_)));
    }

    #[test]
    fn dense_large_field_still_shares_parent_frame() {
        // 300-byte field filling over a quarter of an 1100-byte frame:
        // dense, so it windows the parent instead of copying.
        let mut data = vec![0u8; 1100];
        data[10..310].fill(b'x');
        let mut slot = None;
        let s = LazyStr::from_parse_span(&mut slot, &data, 10, 310).unwrap();
        assert_eq!(s.as_bytes(), &vec![b'x'; 300]);
        assert!(slot.is_some());
        assert!(matches!(s.0, StrRepr::Wire(_)));
    }

    #[test]
    fn from_parse_span_empty_skips_parent_arc() {
        let data = b"";
        let mut slot = None;
        let s = LazyStr::from_parse_span(&mut slot, data, 0, 0).unwrap();
        assert!(s.is_empty());
        assert!(slot.is_none());
        assert!(matches!(s.0, StrRepr::Empty));
    }

    #[test]
    fn require_utf8_accepts_ascii_and_multibyte_rejects_invalid() {
        super::require_utf8(b"ada").unwrap();
        super::require_utf8(&[b'x'; 4096]).unwrap();
        super::require_utf8("é".as_bytes()).unwrap();
        assert!(super::require_utf8(&[0xff, 0xfe, 0xfd]).is_err());
    }

    #[test]
    fn from_parse_span_rejects_invalid_utf8() {
        let data = [0xff, 0xfe, 0xfd];
        let mut slot = None;
        assert!(LazyStr::from_parse_span(&mut slot, &data, 0, 3).is_err());
        let long = vec![0xff; 24];
        let mut slot = None;
        assert!(LazyStr::from_parse_span(&mut slot, &long, 0, 24).is_err());
    }

    #[test]
    fn from_parse_span_unchecked_keeps_non_utf8() {
        let data = [0x80];
        let mut slot = None;
        let s = LazyStr::from_parse_span_unchecked(&mut slot, &data, 0, 1);
        assert_eq!(s.as_bytes(), &[0x80]);
        assert!(slot.is_none());
        let long = vec![0x80; 24];
        let mut slot = None;
        let s = LazyStr::from_parse_span_unchecked(&mut slot, &long, 0, 24);
        assert_eq!(s.as_bytes(), &long);
        assert!(slot.is_none());
        assert!(matches!(s.0, StrRepr::Wire(_)));
    }

    #[test]
    fn from_span_still_inlines_after_ensure() {
        let data = b"ada";
        let w = Wire::from_slice(data);
        let s = LazyStr::from_span(&w, 0, 3);
        assert!(matches!(s.0, StrRepr::Owned(_)));
        assert_eq!(s.as_view(), "ada");
    }

    #[test]
    fn u32_offset_boundary() {
        assert_eq!(super::u32_offset(0, 0), 0);
        assert_eq!(super::u32_offset(100, 23), 123);
        assert_eq!(super::u32_offset(u32::MAX as usize, 0), u32::MAX);
    }

    #[test]
    #[cfg_attr(
        target_pointer_width = "32",
        should_panic(expected = "Wire offset overflow")
    )]
    #[cfg_attr(
        target_pointer_width = "64",
        should_panic(expected = "Wire offset exceeds u32")
    )]
    fn u32_offset_over_u32_max_fails_closed() {
        // On 32-bit targets this sum exceeds usize first; wider targets
        // reach the separate u32 narrowing check. Both must fail closed.
        let _ = super::u32_offset(u32::MAX as usize, 1);
    }

    #[test]
    fn generated_zeroed_string_and_bytes_fields_are_empty() {
        // SAFETY: the explicit u8 representations make tag zero Empty for
        // lazy fields and Inline for ProtoString, whose zero length is valid.
        let (string, bytes, owned) = unsafe {
            (
                crate::rt::zeroed_message::<LazyStr>(),
                crate::rt::zeroed_message::<LazyBytes>(),
                crate::rt::zeroed_message::<ProtoString>(),
            )
        };
        assert!(matches!(string.0, StrRepr::Empty));
        assert!(matches!(bytes.0, BytesRepr::Empty));
        assert!(owned.is_empty());
        assert_eq!(owned.as_bytes(), b"");
    }

    #[test]
    #[should_panic(expected = "Wire offset overflow")]
    fn u32_offset_add_overflow_fails_closed() {
        let _ = super::u32_offset(usize::MAX, 1);
    }
}
