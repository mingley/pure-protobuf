//! Owned and borrowed protobuf string/bytes types (`ProtoStr` may be invalid UTF-8).
use crate::internal::SealedInternal;
use crate::proxied::{AsView, IntoProxied, IntoView, Proxied};
#[cfg(not(pbrs_std))]
use alloc::{boxed::Box, string::String, vec::Vec};
use core::fmt;
use core::ops::Deref;

/// The bytes were not valid UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utf8Error;

impl fmt::Display for Utf8Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid utf-8")
    }
}

impl core::error::Error for Utf8Error {}

/// Shared immutable view of a protobuf `string` field. May contain invalid UTF-8.
#[repr(transparent)]
pub struct ProtoStr([u8]);

impl<'msg> From<&'msg str> for &'msg ProtoStr {
    fn from(s: &'msg str) -> &'msg ProtoStr {
        ProtoStr::from_str(s)
    }
}

impl ProtoStr {
    pub fn from_bytes(bytes: &[u8]) -> &Self {
        // SAFETY: transparent over [u8]
        unsafe { &*(bytes as *const [u8] as *const ProtoStr) }
    }

    #[expect(
        clippy::should_implement_trait,
        reason = "from_str is a ProtoStr constructor, not the std FromStr trait"
    )]
    pub fn from_str(s: &str) -> &Self {
        Self::from_bytes(s.as_bytes())
    }

    /// View over bytes that may not be UTF-8 (C++ interop / proto2).
    pub fn from_utf8_unchecked(bytes: &[u8]) -> &Self {
        Self::from_bytes(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn to_str(&self) -> Result<&str, Utf8Error> {
        core::str::from_utf8(&self.0).map_err(|_| Utf8Error)
    }

    /// Borrows valid UTF-8. For invalid UTF-8, returns an owned string with
    /// each invalid sequence replaced by U+FFFD.
    pub fn to_cow_lossy(&self) -> alloc::borrow::Cow<'_, str> {
        String::from_utf8_lossy(self.as_bytes())
    }
}

impl fmt::Debug for ProtoStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.to_str() {
            Ok(s) => fmt::Debug::fmt(s, f),
            Err(_) => f.debug_tuple("ProtoStr").field(&&self.0).finish(),
        }
    }
}

impl PartialEq for ProtoStr {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl Eq for ProtoStr {}

impl PartialEq<str> for ProtoStr {
    fn eq(&self, other: &str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<&str> for ProtoStr {
    fn eq(&self, other: &&str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<ProtoString> for ProtoStr {
    fn eq(&self, other: &ProtoString) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl fmt::Display for ProtoStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.to_cow_lossy(), f)
    }
}

// Use the padding after the tag and length without growing the enum.
// The Vec variant sets the alignment on either pointer width.
pub(crate) const INLINE_CAP: usize = if cfg!(target_pointer_width = "64") {
    30
} else {
    26
};

// A short payload fits into two fixed-width copies, possibly overlapping.
// Keep the unused tail zeroed for both string and byte storage.
#[inline(always)]
pub(crate) fn copy_inline<const N: usize>(s: &[u8]) -> [u8; N] {
    let mut buf = [0; N];
    copy_inline_into(&mut buf[..s.len()], s);
    buf
}

#[inline(always)]
pub(crate) fn copy_inline_into(dst: &mut [u8], s: &[u8]) {
    let n = s.len();
    debug_assert_eq!(dst.len(), n);
    match n {
        0 => {}
        1 => dst[0] = s[0],
        2..=3 => {
            dst[..2].copy_from_slice(&s[..2]);
            dst[n - 2..].copy_from_slice(&s[n - 2..]);
        }
        4..=7 => {
            dst[..4].copy_from_slice(&s[..4]);
            dst[n - 4..].copy_from_slice(&s[n - 4..]);
        }
        8..=15 => {
            dst[..8].copy_from_slice(&s[..8]);
            dst[n - 8..].copy_from_slice(&s[n - 8..]);
        }
        16..=32 => {
            dst[..16].copy_from_slice(&s[..16]);
            dst[n - 16..].copy_from_slice(&s[n - 16..]);
        }
        33..=40 => {
            dst[..32].copy_from_slice(&s[..32]);
            dst[n - 8..].copy_from_slice(&s[n - 8..]);
        }
        _ => dst.copy_from_slice(s),
    }
}

#[derive(Clone)]
#[repr(u8)]
enum Repr {
    // Owned generated messages also use zeroed defaults. Keep their empty
    // inline string representation explicit rather than relying on niches.
    Inline { len: u8, data: [u8; INLINE_CAP] } = 0,
    Heap(Vec<u8>),
}

/// Owned protobuf `string`. May contain invalid UTF-8 (C++ interop).
#[derive(Clone)]
pub struct ProtoString(Repr);

impl Default for ProtoString {
    fn default() -> Self {
        Self::new()
    }
}

impl ProtoString {
    pub fn new() -> Self {
        Self(Repr::Inline {
            len: 0,
            data: [0; INLINE_CAP],
        })
    }

    #[inline(always)]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.len() <= INLINE_CAP {
            let data = copy_inline(bytes);
            Self(Repr::Inline {
                len: bytes.len() as u8,
                data,
            })
        } else {
            Self::heap_copy(bytes)
        }
    }

    #[inline]
    fn heap_copy(bytes: &[u8]) -> Self {
        Self(Repr::Heap(bytes.to_vec()))
    }

    pub fn as_view(&self) -> &ProtoStr {
        ProtoStr::from_bytes(self.as_bytes())
    }

    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            Repr::Inline { len, data } => &data[..*len as usize],
            Repr::Heap(v) => v,
        }
    }

    #[cfg(pbrs_std)]
    pub(crate) fn into_vec(self) -> Vec<u8> {
        match self.0 {
            Repr::Inline { len, data } => data[..len as usize].to_vec(),
            Repr::Heap(v) => v,
        }
    }

    pub fn to_str(&self) -> Result<&str, Utf8Error> {
        self.as_view().to_str()
    }

    pub fn clear(&mut self) {
        self.0 = Repr::Inline {
            len: 0,
            data: [0; INLINE_CAP],
        };
    }

    pub fn is_empty(&self) -> bool {
        match &self.0 {
            Repr::Inline { len, .. } => *len == 0,
            Repr::Heap(v) => v.is_empty(),
        }
    }
}

impl PartialEq for ProtoString {
    fn eq(&self, other: &Self) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}
impl PartialEq<str> for ProtoString {
    fn eq(&self, other: &str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}
impl PartialEq<&str> for ProtoString {
    fn eq(&self, other: &&str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}
impl Eq for ProtoString {}
impl PartialOrd for ProtoString {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ProtoString {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.as_bytes().cmp(other.as_bytes())
    }
}
impl core::hash::Hash for ProtoString {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.as_bytes().hash(state);
    }
}

impl fmt::Debug for ProtoString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_view(), f)
    }
}

impl From<&str> for ProtoString {
    fn from(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }
}

impl From<String> for ProtoString {
    fn from(s: String) -> Self {
        if s.len() <= INLINE_CAP {
            Self::from_bytes(s.as_bytes())
        } else {
            Self(Repr::Heap(s.into_bytes()))
        }
    }
}

impl From<&ProtoStr> for ProtoString {
    fn from(s: &ProtoStr) -> Self {
        Self::from_bytes(s.as_bytes())
    }
}

impl Deref for ProtoString {
    type Target = ProtoStr;
    fn deref(&self) -> &ProtoStr {
        self.as_view()
    }
}

impl SealedInternal for ProtoString {}
impl Proxied for ProtoString {
    type View<'msg> = &'msg ProtoStr;
}
impl AsView for ProtoString {
    type Proxied = Self;
    fn as_view(&self) -> &ProtoStr {
        ProtoString::as_view(self)
    }
}
impl<'msg> IntoView<'msg> for &'msg ProtoStr {
    fn into_view<'shorter>(self) -> &'shorter ProtoStr
    where
        'msg: 'shorter,
    {
        self
    }
}
impl SealedInternal for &ProtoStr {}
impl AsView for &ProtoStr {
    type Proxied = ProtoString;
    fn as_view(&self) -> &ProtoStr {
        self
    }
}

impl IntoProxied<ProtoString> for &str {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self)
    }
}
impl IntoProxied<ProtoString> for String {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self)
    }
}
impl IntoProxied<ProtoString> for &String {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.as_str())
    }
}
impl IntoProxied<ProtoString> for &ProtoStr {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self)
    }
}
impl IntoProxied<ProtoString> for alloc::borrow::Cow<'_, str> {
    #[inline]
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        if self.len() <= INLINE_CAP {
            return ProtoString::from_bytes(self.as_bytes());
        }
        match self {
            alloc::borrow::Cow::Owned(s) if s.len() == s.capacity() => {
                ProtoString(Repr::Heap(s.into_bytes()))
            }
            s => ProtoString::heap_copy(s.as_bytes()),
        }
    }
}
impl IntoProxied<ProtoString> for Box<str> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(String::from(self))
    }
}
impl IntoProxied<ProtoString> for alloc::rc::Rc<str> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.as_ref())
    }
}
impl IntoProxied<ProtoString> for alloc::sync::Arc<str> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.as_ref())
    }
}
#[cfg(pbrs_std)]
impl IntoProxied<ProtoString> for std::ffi::OsString {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.to_string_lossy().as_ref())
    }
}
#[cfg(pbrs_std)]
impl IntoProxied<ProtoString> for &std::ffi::OsStr {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.to_string_lossy().as_ref())
    }
}

/// Owned protobuf `bytes`.
///
/// Backed by [`Bytes`](bytes::Bytes) (PK-09): cheap to clone, and convertible
/// to/from shared buffers without copying. The `&[u8]` accessors are
/// unchanged.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct ProtoBytes(bytes::Bytes);

impl ProtoBytes {
    pub fn new() -> Self {
        Self(bytes::Bytes::new())
    }

    pub fn as_view(&self) -> &[u8] {
        &self.0
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// This value as a shareable buffer: a refcount clone, never a copy.
    pub fn as_shared(&self) -> bytes::Bytes {
        self.0.clone()
    }

    /// Owned copy of the contents. The escape hatch when a value must not
    /// retain a shared buffer (PK-09 `detach`).
    pub fn into_vec(self) -> Vec<u8> {
        // An external Bytes owner can panic in Drop. Keep the copy local
        // until the owner has retired so unwinding releases it too.
        let copy = self.0.to_vec();
        drop(self);
        copy
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn clear(&mut self) {
        self.0 = bytes::Bytes::new();
    }
}

impl fmt::Debug for ProtoBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ProtoBytes").field(&self.as_bytes()).finish()
    }
}

impl From<&[u8]> for ProtoBytes {
    #[inline]
    fn from(v: &[u8]) -> Self {
        Self(bytes::Bytes::copy_from_slice(v))
    }
}
impl From<Vec<u8>> for ProtoBytes {
    fn from(v: Vec<u8>) -> Self {
        if v.is_empty() {
            Self::new()
        } else {
            Self(bytes::Bytes::from(v))
        }
    }
}
impl From<bytes::Bytes> for ProtoBytes {
    fn from(v: bytes::Bytes) -> Self {
        Self(v)
    }
}
impl<const N: usize> From<&[u8; N]> for ProtoBytes {
    fn from(v: &[u8; N]) -> Self {
        Self(bytes::Bytes::copy_from_slice(v))
    }
}

impl SealedInternal for ProtoBytes {}
impl Proxied for ProtoBytes {
    type View<'msg> = &'msg [u8];
}
impl AsView for ProtoBytes {
    type Proxied = Self;
    fn as_view(&self) -> &[u8] {
        &self.0
    }
}
impl IntoProxied<ProtoBytes> for &[u8] {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self)
    }
}
impl IntoProxied<ProtoBytes> for Vec<u8> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self)
    }
}
impl IntoProxied<ProtoBytes> for bytes::Bytes {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self)
    }
}
impl IntoProxied<ProtoBytes> for &Vec<u8> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_slice())
    }
}
impl<const N: usize> IntoProxied<ProtoBytes> for &[u8; N] {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_slice())
    }
}
impl IntoProxied<ProtoBytes> for alloc::borrow::Cow<'_, [u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        match self {
            alloc::borrow::Cow::Borrowed(bytes) => ProtoBytes::from(bytes),
            alloc::borrow::Cow::Owned(bytes) => ProtoBytes::from(bytes),
        }
    }
}
impl IntoProxied<ProtoBytes> for Box<[u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(bytes::Bytes::from(self))
    }
}
impl IntoProxied<ProtoBytes> for alloc::rc::Rc<[u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_ref())
    }
}
impl IntoProxied<ProtoBytes> for alloc::sync::Arc<[u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_ref())
    }
}

impl SealedInternal for &[u8] {}
impl AsView for &[u8] {
    type Proxied = ProtoBytes;
    fn as_view(&self) -> &[u8] {
        self
    }
}
impl<'msg> IntoView<'msg> for &'msg [u8] {
    fn into_view<'shorter>(self) -> &'shorter [u8]
    where
        'msg: 'shorter,
    {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{ProtoString, Repr};

    #[cfg(pbrs_std)]
    #[test]
    fn into_vec_reclaims_the_copy_if_the_last_owner_panics() {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        struct Owner([u8; 37]);
        impl AsRef<[u8]> for Owner {
            fn as_ref(&self) -> &[u8] {
                &self.0
            }
        }
        impl Drop for Owner {
            fn drop(&mut self) {
                panic!("owner cleanup");
            }
        }

        let original = super::ProtoBytes::from(bytes::Bytes::from_owner(Owner([0x42; 37])));
        let first = original.clone().into_vec();
        // Miri's leak check covers the second allocation during unwind.
        assert!(catch_unwind(AssertUnwindSafe(|| original.into_vec())).is_err());
        assert_eq!(first, [0x42; 37]);
    }

    #[test]
    fn owned_string_storage_and_clear_at_inline_capacity() {
        for len in [23, 24, 25, 26, 27, 30, 31, 80] {
            let text = "x".repeat(len);
            for original in [
                ProtoString::from(text.clone()),
                ProtoString::from_bytes(text.as_bytes()),
            ] {
                assert_eq!(
                    matches!(original.0, Repr::Inline { .. }),
                    len <= super::INLINE_CAP
                );
                let mut copy = original.clone();
                copy.clear();
                assert!(copy.is_empty());
                assert_eq!(original.as_bytes(), text.as_bytes());
            }
        }
    }
}
