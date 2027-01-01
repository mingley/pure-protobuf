//! Owned and borrowed protobuf string/bytes types (`ProtoStr` may be invalid UTF-8).
use crate::internal::SealedInternal;
pub use crate::lazy::{ProtoBytes, ProtoString};
use crate::proxied::{AsView, IntoProxied, IntoView, Proxied};
#[cfg(not(pbrs_std))]
use alloc::{boxed::Box, string::String, vec::Vec};
use core::fmt;
use core::ops::Deref;

/// The bytes were not valid UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utf8Error {
    inner: core::str::Utf8Error,
}

impl fmt::Display for Utf8Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.inner, f)
    }
}

impl From<core::str::Utf8Error> for Utf8Error {
    fn from(inner: core::str::Utf8Error) -> Self {
        Self { inner }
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
    pub const fn from_bytes(bytes: &[u8]) -> &Self {
        // SAFETY: transparent over [u8]
        unsafe { &*(bytes as *const [u8] as *const ProtoStr) }
    }

    pub const fn from_str(s: &str) -> &Self {
        Self::from_bytes(s.as_bytes())
    }

    /// View over bytes that may not be UTF-8 (C++ interop / proto2).
    pub const fn from_utf8_unchecked(bytes: &[u8]) -> &Self {
        Self::from_bytes(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub const fn to_str(&self) -> Result<&str, Utf8Error> {
        match core::str::from_utf8(&self.0) {
            Ok(s) => Ok(s),
            Err(inner) => Err(Utf8Error { inner }),
        }
    }

    /// Borrows valid UTF-8. For invalid UTF-8, returns an owned string with
    /// each invalid sequence replaced by U+FFFD.
    pub fn to_cow_lossy(&self) -> alloc::borrow::Cow<'_, str> {
        String::from_utf8_lossy(self.as_bytes())
    }

    /// Whether the string has no bytes.
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Length in bytes.
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether every byte is ASCII.
    pub const fn is_ascii(&self) -> bool {
        self.0.is_ascii()
    }

    /// Whether `other` occurs in this string. An empty needle always matches.
    pub fn contains<T: AsRef<[u8]> + ?Sized>(&self, other: &T) -> bool {
        self.find(other).is_some()
    }

    /// Whether this string begins with `other`.
    pub fn starts_with<T: AsRef<[u8]> + ?Sized>(&self, other: &T) -> bool {
        self.0.starts_with(other.as_ref())
    }

    /// Whether this string ends with `other`.
    pub fn ends_with<T: AsRef<[u8]> + ?Sized>(&self, other: &T) -> bool {
        self.0.ends_with(other.as_ref())
    }

    /// Byte offset of the first occurrence of `other`.
    pub fn find<T: AsRef<[u8]> + ?Sized>(&self, other: &T) -> Option<usize> {
        let other = other.as_ref();
        if other.is_empty() {
            return Some(0);
        }
        self.0.windows(other.len()).position(|w| w == other)
    }

    /// Without leading and trailing ASCII whitespace.
    pub const fn trim_ascii(&self) -> &Self {
        Self::from_bytes(self.0.trim_ascii())
    }

    /// Without leading ASCII whitespace.
    pub const fn trim_ascii_start(&self) -> &Self {
        Self::from_bytes(self.0.trim_ascii_start())
    }

    /// Without trailing ASCII whitespace.
    pub const fn trim_ascii_end(&self) -> &Self {
        Self::from_bytes(self.0.trim_ascii_end())
    }
}

impl AsRef<[u8]> for ProtoStr {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl<'msg> From<&'msg ProtoStr> for &'msg [u8] {
    fn from(s: &'msg ProtoStr) -> &'msg [u8] {
        s.as_bytes()
    }
}

impl<'msg> TryFrom<&'msg ProtoStr> for &'msg str {
    type Error = Utf8Error;
    fn try_from(s: &'msg ProtoStr) -> Result<&'msg str, Utf8Error> {
        s.to_str()
    }
}

impl<'msg> TryFrom<&'msg [u8]> for &'msg ProtoStr {
    type Error = Utf8Error;
    fn try_from(bytes: &'msg [u8]) -> Result<&'msg ProtoStr, Utf8Error> {
        Ok(ProtoStr::from_str(core::str::from_utf8(bytes)?))
    }
}

/// Quoted and escaped like `str`, with invalid bytes written as `\xNN`.
impl fmt::Debug for ProtoStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use fmt::Write as _;
        f.write_char('"')?;
        for chunk in self.0.utf8_chunks() {
            for c in chunk.valid().chars() {
                fmt::Display::fmt(&c.escape_debug(), f)?;
            }
            for byte in chunk.invalid() {
                write!(f, "\\x{byte:02X}")?;
            }
        }
        f.write_char('"')
    }
}

impl Eq for ProtoStr {}
impl PartialEq for ProtoStr {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl PartialOrd for ProtoStr {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ProtoStr {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.0.cmp(&other.0)
    }
}
impl core::hash::Hash for ProtoStr {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

macro_rules! impl_bytes_cmp {
    ($($lhs:ty => $rhs:ty),+ $(,)?) => {
        $(
            impl PartialEq<$rhs> for $lhs {
                fn eq(&self, other: &$rhs) -> bool {
                    let (a, b): (&[u8], &[u8]) = (self.as_ref(), other.as_ref());
                    a == b
                }
            }
            impl PartialOrd<$rhs> for $lhs {
                fn partial_cmp(&self, other: &$rhs) -> Option<core::cmp::Ordering> {
                    let (a, b): (&[u8], &[u8]) = (self.as_ref(), other.as_ref());
                    a.partial_cmp(b)
                }
            }
        )+
    };
}

impl_bytes_cmp!(
    ProtoStr => str,
    str => ProtoStr,
    ProtoStr => &str,
    ProtoStr => ProtoString,
);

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

/// Read a payload of at most `8 * N` bytes as little-endian words, with zeros
/// after the last byte. `N` is at most 5.
///
/// Setters build a short value from these words in registers. Copying the
/// payload into a buffer takes two overlapping stores, and moving the value
/// from there into its message has to wait until both reach the cache.
#[cfg(target_pointer_width = "64")]
#[inline(always)]
pub(crate) fn load_words<const N: usize>(s: &[u8]) -> [u64; N] {
    const { assert!(N == 4 || N == 5) };
    let n = s.len();
    assert!(n <= 8 * N);
    let mut words = [0; N];
    // Give the words after `skip` bytes that an earlier load has. The shift
    // is less than 128 because the last load covers at least one new byte.
    let tail = |last: &[u8; 16], skip: usize| u128::from_le_bytes(*last) >> (8 * skip);
    let mut put = |at: usize, value: u128| {
        words[at] = value as u64;
        if let Some(next) = words.get_mut(at + 1) {
            *next = (value >> 64) as u64;
        }
    };
    if let (Some(first), Some(last)) = (s.first_chunk::<16>(), s.last_chunk::<16>()) {
        put(0, u128::from_le_bytes(*first));
        if N == 5 && n > 32 {
            put(
                2,
                u128::from_le_bytes(*s[16..].first_chunk().unwrap_or(last)),
            );
            put(4, tail(last, 48 - n));
        } else if n > 16 {
            put(2, tail(last, 32 - n));
        }
    } else if let (Some(first), Some(last)) = (s.first_chunk::<8>(), s.last_chunk::<8>()) {
        // Bytes in both loads are equal, so the overlap can be combined.
        let (first, last) = (u64::from_le_bytes(*first), u64::from_le_bytes(*last));
        put(0, u128::from(first) | u128::from(last) << (8 * (n - 8)));
    } else if let (Some(first), Some(last)) = (s.first_chunk::<4>(), s.last_chunk::<4>()) {
        let (first, last) = (u32::from_le_bytes(*first), u32::from_le_bytes(*last));
        words[0] = u64::from(first) | u64::from(last) << (8 * (n - 4));
    } else if let [first, .., last] = s {
        words[0] = u64::from(*first)
            | u64::from(s[n / 2]) << (8 * (n / 2))
            | u64::from(*last) << (8 * (n - 1));
    } else if let [byte] = s {
        words[0] = u64::from(*byte);
    }
    words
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

/// Inline or heap storage for an owned string.
#[derive(Clone)]
#[repr(transparent)]
pub(crate) struct OwnedStr(Repr);

impl OwnedStr {
    pub(crate) fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }

    #[inline(always)]
    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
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

    pub(crate) fn as_bytes(&self) -> &[u8] {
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

    pub(crate) fn from_string(s: String) -> Self {
        if s.len() <= INLINE_CAP {
            Self::from_bytes(s.as_bytes())
        } else {
            Self(Repr::Heap(s.into_bytes()))
        }
    }

    pub(crate) fn from_cow(s: alloc::borrow::Cow<'_, str>) -> Self {
        if s.len() <= INLINE_CAP {
            return Self::from_bytes(s.as_bytes());
        }
        match s {
            alloc::borrow::Cow::Owned(s) if s.len() == s.capacity() => {
                Self(Repr::Heap(s.into_bytes()))
            }
            s => Self::heap_copy(s.as_bytes()),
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
    #[inline]
    fn from(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }
}

impl From<String> for ProtoString {
    fn from(s: String) -> Self {
        Self::owned_storage(OwnedStr::from_string(s))
    }
}

impl From<&ProtoStr> for ProtoString {
    #[inline]
    fn from(s: &ProtoStr) -> Self {
        Self::from_bytes(s.as_bytes())
    }
}

impl TryFrom<&[u8]> for ProtoString {
    type Error = Utf8Error;
    fn try_from(bytes: &[u8]) -> Result<Self, Utf8Error> {
        Ok(Self::from(core::str::from_utf8(bytes)?))
    }
}

impl AsRef<[u8]> for ProtoString {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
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
impl SealedInternal for &str {}
impl AsView for &ProtoStr {
    type Proxied = ProtoString;
    fn as_view(&self) -> &ProtoStr {
        self
    }
}

impl IntoProxied<ProtoString> for &str {
    #[inline(always)]
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::copied(self.as_bytes())
    }

    #[inline(always)]
    fn push_proxied(self, _private: crate::internal::Private, values: &mut Vec<ProtoString>) {
        ProtoString::push_copied(values, self.as_bytes());
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
    }
}
impl IntoProxied<ProtoString> for String {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self)
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
    }
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        true
    }
}
impl IntoProxied<ProtoString> for &String {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.as_str())
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
    }
}
impl IntoProxied<ProtoString> for &ProtoStr {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self)
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
    }
}
impl IntoProxied<ProtoString> for alloc::borrow::Cow<'_, str> {
    #[inline]
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::owned_storage(OwnedStr::from_cow(self))
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
    }
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        matches!(self, alloc::borrow::Cow::Owned(_))
    }
}
impl IntoProxied<ProtoString> for Box<str> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(String::from(self))
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
    }
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        true
    }
}
impl IntoProxied<ProtoString> for alloc::rc::Rc<str> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.as_ref())
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
    }
}
impl IntoProxied<ProtoString> for alloc::sync::Arc<str> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoString {
        ProtoString::from(self.as_ref())
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_bytes())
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

impl fmt::Debug for ProtoBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_bytes(), f)
    }
}

impl AsRef<[u8]> for ProtoBytes {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl From<&[u8]> for ProtoBytes {
    #[inline]
    fn from(v: &[u8]) -> Self {
        Self::from_borrowed(v)
    }
}
impl From<Vec<u8>> for ProtoBytes {
    fn from(v: Vec<u8>) -> Self {
        if v.is_empty() {
            Self::new()
        } else {
            Self::from_shared(bytes::Bytes::from(v))
        }
    }
}
impl From<bytes::Bytes> for ProtoBytes {
    fn from(v: bytes::Bytes) -> Self {
        Self::from_shared(v)
    }
}
impl<const N: usize> From<&[u8; N]> for ProtoBytes {
    #[inline]
    fn from(v: &[u8; N]) -> Self {
        Self::from_borrowed(v)
    }
}

impl SealedInternal for ProtoBytes {}
impl Proxied for ProtoBytes {
    type View<'msg> = &'msg [u8];
}
impl AsView for ProtoBytes {
    type Proxied = Self;
    fn as_view(&self) -> &[u8] {
        self.as_bytes()
    }
}
impl IntoProxied<ProtoBytes> for &[u8] {
    #[inline(always)]
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::copied(self)
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
    }

    #[inline(always)]
    fn push_proxied(self, _private: crate::internal::Private, values: &mut Vec<ProtoBytes>) {
        ProtoBytes::push_copied(values, self);
    }
}
impl IntoProxied<ProtoBytes> for Vec<u8> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self)
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
    }
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        true
    }
}
impl IntoProxied<ProtoBytes> for bytes::Bytes {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self)
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
    }
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        true
    }
}
impl IntoProxied<ProtoBytes> for &Vec<u8> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_slice())
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
    }
}
impl<const N: usize> IntoProxied<ProtoBytes> for &[u8; N] {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_slice())
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self.as_slice())
    }
}
impl IntoProxied<ProtoBytes> for alloc::borrow::Cow<'_, [u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        match self {
            alloc::borrow::Cow::Borrowed(bytes) => ProtoBytes::from(bytes),
            alloc::borrow::Cow::Owned(bytes) => ProtoBytes::from(bytes),
        }
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
    }
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        matches!(self, alloc::borrow::Cow::Owned(_))
    }
}
impl IntoProxied<ProtoBytes> for Box<[u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(bytes::Bytes::from(self))
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
    }
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        true
    }
}
impl IntoProxied<ProtoBytes> for alloc::rc::Rc<[u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_ref())
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
    }
}
impl IntoProxied<ProtoBytes> for alloc::sync::Arc<[u8]> {
    fn into_proxied(self, _private: crate::internal::Private) -> ProtoBytes {
        ProtoBytes::from(self.as_ref())
    }
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        Some(self)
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
    use super::{OwnedStr, ProtoString, Repr};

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
                OwnedStr::from_string(text.clone()),
                OwnedStr::from_bytes(text.as_bytes()),
            ] {
                assert_eq!(
                    matches!(original.0, Repr::Inline { .. }),
                    len <= super::INLINE_CAP
                );
                assert_eq!(original.as_bytes(), text.as_bytes());
            }
            let original = ProtoString::from(text.clone());
            let mut copy = original.clone();
            copy.clear();
            assert!(copy.is_empty());
            assert_eq!(original.as_bytes(), text.as_bytes());
        }
    }
}
