//! Repeated field storage and views.
#![allow(
    clippy::expect_used,
    reason = "get_mut after push is an internal invariant"
)]
use crate::deferred::{ColdSlot, Deferred};
use crate::internal::SealedInternal;
use crate::proxied::{AsMut, AsView, IntoMut, IntoProxied, IntoView, MutProxied, Proxied};
#[cfg(not(pbrs_std))]
use alloc::vec::Vec;
use core::fmt;
use core::mem::size_of;
use core::ops::{Deref, DerefMut};

/// A repeated field.
pub struct Repeated<T>(Slot<T>);

/// The vector sits in the message, so a list costs one allocation. An empty
/// field has a zero tag, because generated defaults are zeroed. A tag of a
/// whole word lets a new field move without a partial-word stall.
#[repr(usize)]
enum Slot<T> {
    Empty = 0,
    Values(Vec<T>),
}

impl<T: Clone> Clone for Repeated<T> {
    fn clone(&self) -> Self {
        let mut copy = Self::default();
        crate::rt::MergeStorage::merge_storage(&mut copy, self);
        copy
    }
}

impl<T: Clone> crate::rt::MergeStorage for Repeated<T> {
    fn merge_storage(&mut self, from: &Self) {
        if !from.is_empty() {
            let values = self.ensure();
            // Match the exact capacity of Vec::clone for a first copy.
            if values.capacity() == 0 {
                values.reserve_exact(from.len());
            }
            crate::lazy::extend_values(values, from.as_slice());
        }
    }
}

impl<T> Default for Repeated<T> {
    #[inline]
    fn default() -> Self {
        Self(Slot::Empty)
    }
}

impl<T: PartialEq> PartialEq for Repeated<T> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}
impl<T: Eq> Eq for Repeated<T> {}

impl<T> Repeated<T> {
    #[inline]
    pub fn new() -> Self {
        Self(Slot::Empty)
    }

    pub fn as_view(&self) -> RepeatedView<'_, T> {
        RepeatedView::from_slice(self.as_slice())
    }

    pub fn as_mut(&mut self) -> RepeatedMut<'_, T> {
        RepeatedMut {
            inner: Some(self.ensure()),
            deferred: None,
            #[cfg(pbrs_std)]
            raw: None,
            #[cfg(pbrs_std)]
            kernel_codec: None,
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    /// The vector behind [`Self::as_mut`], for generated accessors.
    #[doc(hidden)]
    #[inline]
    pub fn as_mut_vec(&mut self) -> &mut Vec<T> {
        self.ensure()
    }

    pub fn from_vec(values: Vec<T>) -> Self {
        if values.is_empty() {
            Self(Slot::Empty)
        } else {
            Self(Slot::Values(values))
        }
    }

    #[inline]
    #[expect(clippy::unreachable, reason = "the line above filled the slot")]
    fn ensure(&mut self) -> &mut Vec<T> {
        if let Slot::Empty = self.0 {
            self.0 = Slot::Values(Vec::new());
        }
        match &mut self.0 {
            Slot::Values(values) => values,
            Slot::Empty => unreachable!("just filled"),
        }
    }

    #[inline]
    fn values(&self) -> Option<&Vec<T>> {
        match &self.0 {
            Slot::Values(values) => Some(values),
            Slot::Empty => None,
        }
    }

    /// A parser with a known run length can build the first buffer at its
    /// final capacity and hold one borrow for the entire append.
    #[inline]
    pub(crate) fn reserve_run(&mut self, count: usize) -> &mut Vec<T> {
        // Preserve the four initial slots of the scalar path for small runs.
        let empty = matches!(self.0, Slot::Empty);
        let values = self.ensure();
        if empty {
            *values = Vec::with_capacity(count.max(4));
        } else {
            values.reserve(count);
        }
        values
    }

    pub fn push(&mut self, value: T) {
        push_value(self.ensure(), value);
    }

    pub fn reserve(&mut self, additional: usize) {
        if additional == 0 {
            return;
        }
        self.ensure().reserve(additional);
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.values().map_or(0, Vec::len)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.values().is_none_or(Vec::is_empty)
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.as_slice().get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.as_mut_slice().get_mut(index)
    }

    pub fn clear(&mut self) {
        drop(core::mem::take(self));
    }

    pub fn iter(&self) -> core::slice::Iter<'_, T> {
        self.as_slice().iter()
    }

    #[inline]
    pub fn as_slice(&self) -> &[T] {
        self.values().map_or(&[], Vec::as_slice)
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        match &mut self.0 {
            Slot::Values(values) => values.as_mut_slice(),
            Slot::Empty => &mut [],
        }
    }

    pub fn into_vec(mut self) -> Vec<T> {
        let Slot::Values(mut values) = core::mem::replace(&mut self.0, Slot::Empty) else {
            return Vec::new();
        };
        crate::lazy::detach_values(&mut values);
        values
    }
}

impl<T> Drop for Repeated<T> {
    #[inline]
    fn drop(&mut self) {
        if let Slot::Values(values) = core::mem::replace(&mut self.0, Slot::Empty) {
            crate::lazy::drop_values(values);
        }
    }
}

impl<T> Deref for Repeated<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> DerefMut for Repeated<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

impl<T: fmt::Debug> fmt::Debug for Repeated<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_slice(), f)
    }
}

impl<T> From<Vec<T>> for Repeated<T> {
    fn from(v: Vec<T>) -> Self {
        Self::from_vec(v)
    }
}

impl<T: 'static, U: IntoProxied<T>> FromIterator<U> for Repeated<T> {
    fn from_iter<I: IntoIterator<Item = U>>(iter: I) -> Self {
        Self::from_vec(
            iter.into_iter()
                .map(|v| v.into_proxied(crate::internal::Private))
                .collect(),
        )
    }
}

/// `Vec::push`, with a plain allocation for the first buffer. Growing an
/// empty vector goes through the general path for a reallocation.
#[inline(always)]
pub(crate) fn push_value<T>(values: &mut Vec<T>, value: T) {
    first_buffer(values);
    values.push(value);
}

#[inline(always)]
fn first_buffer<T>(values: &mut Vec<T>) {
    if values.capacity() == 0 {
        // The capacity that `Vec` starts with.
        *values = Vec::with_capacity(match size_of::<T>() {
            0..=1 => 8,
            2..=1024 => 4,
            _ => 1,
        });
    }
}

/// Push a value that `write` builds in place. A value that passes through
/// the stack is written in parts and read back whole, which stalls.
#[inline(always)]
pub(crate) fn push_in_place<T>(
    values: &mut Vec<T>,
    write: impl FnOnce(&mut core::mem::MaybeUninit<T>) -> &mut T,
) {
    first_buffer(values);
    if values.len() == values.capacity() {
        values.reserve(1);
    }
    if let Some(slot) = values.spare_capacity_mut().first_mut() {
        write(slot);
        let len = values.len() + 1;
        // SAFETY: the slot after the last value exists, and `write` returned
        // a reference to the value that it initialized there.
        unsafe { values.set_len(len) };
    }
}

/// View of a repeated field.
pub struct RepeatedView<'msg, T>(Source<'msg, T>);

enum Source<'a, T> {
    Slice(&'a [T]),
    #[cfg(pbrs_std)]
    Kernel(
        crate::runtime::RawRepeatedField,
        Option<crate::runtime::KernelCodec<'a, T>>,
    ),
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    Bytes(&'a crate::runtime::ByteRun),
}

impl<T> Clone for Source<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Source<'_, T> {}

impl<T> Clone for RepeatedView<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for RepeatedView<'_, T> {}

impl<'msg, T> RepeatedView<'msg, T> {
    pub fn from_slice(inner: &'msg [T]) -> Self {
        Self(Source::Slice(inner))
    }

    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    pub(crate) fn run(run: &'msg crate::runtime::ByteRun) -> Self {
        Self(Source::Bytes(run))
    }

    #[doc(hidden)]
    /// # Safety
    /// `raw` must contain values of `T` in an arena that outlives `'msg`.
    /// No mutation may invalidate data borrowed by this view or its derived views.
    #[cfg(pbrs_std)]
    pub unsafe fn from_raw_ptr(raw: *const crate::runtime::RawArrayInner) -> Self
    where
        T: crate::internal::EntityType,
        T::Tag: crate::runtime::KernelCollectionValue<T>,
    {
        let codec = <T::Tag as crate::runtime::KernelCollectionValue<T>>::codec();
        // SAFETY: by the contract.
        unsafe { Self::from_kernel(raw, codec) }
    }

    /// # Safety
    /// As for [`Self::from_raw_ptr`], and `codec` is that of `T`.
    #[cfg(pbrs_std)]
    #[inline(always)]
    unsafe fn from_kernel(
        raw: crate::runtime::RawRepeatedField,
        codec: Option<crate::runtime::KernelCodec<'msg, T>>,
    ) -> Self {
        #[cfg(feature = "fixed-kernel")]
        // SAFETY: by the contract.
        if let Some(numbers) = unsafe { crate::runtime::kernel_numbers(raw, codec) } {
            return Self::from_slice(numbers);
        }
        Self(Source::Kernel(raw, codec))
    }

    #[doc(hidden)]
    /// # Safety
    /// The same typed storage and lifetime requirements as [`Self::from_raw_ptr`]
    /// apply.
    #[cfg(pbrs_std)]
    pub unsafe fn from_raw(
        _private: crate::internal::Private,
        raw: crate::runtime::RawRepeatedField,
    ) -> Self
    where
        T: crate::internal::EntityType,
        T::Tag: crate::runtime::KernelCollectionValue<T>,
    {
        // SAFETY: caller provides exactly the from_raw_ptr contract.
        unsafe { Self::from_raw_ptr(raw) }
    }

    /// The value at `index`.
    ///
    /// # Safety
    /// `index` must be less than [`len`](Self::len).
    #[inline]
    pub unsafe fn get_unchecked(self, index: usize) -> crate::proxied::View<'msg, T>
    where
        T: crate::proxied::Proxied + 'static,
    {
        // SAFETY: the caller guarantees that the index is in bounds.
        unsafe { self.get(index).unwrap_unchecked() }
    }

    /// The first value.
    #[inline]
    pub fn first(self) -> Option<crate::proxied::View<'msg, T>>
    where
        T: crate::proxied::Proxied + 'static,
    {
        self.get(0)
    }

    /// The last value.
    #[inline]
    pub fn last(self) -> Option<crate::proxied::View<'msg, T>>
    where
        T: crate::proxied::Proxied + 'static,
    {
        self.get(self.len().checked_sub(1)?)
    }

    pub fn len(self) -> usize {
        match self.0 {
            Source::Slice(v) => v.len(),
            #[cfg(pbrs_std)]
            Source::Kernel(raw, _) => {
                // SAFETY: construction ties the array to this view.
                unsafe { (*raw).items.len() }
            }
            #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
            Source::Bytes(run) => run.len(),
        }
    }

    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn get(self, index: usize) -> Option<crate::proxied::View<'msg, T>>
    where
        T: crate::proxied::Proxied + 'static,
    {
        match self.0 {
            Source::Slice(v) => v.get(index).map(crate::proxied::AsView::as_view),
            #[cfg(pbrs_std)]
            Source::Kernel(raw, codec) => {
                // SAFETY: construction ties the typed array to this view.
                unsafe { crate::runtime::kernel_repeated_get::<T>(raw, index, codec) }
            }
            #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
            Source::Bytes(run) => crate::runtime::bytes_to_view::<T>(run.get(index)?),
        }
    }

    #[inline]
    pub fn iter(self) -> RepeatedIter<'msg, T> {
        #[cfg(not(pbrs_std))]
        {
            let Source::Slice(values) = self.0;
            RepeatedIter(IterSource::Values(Values::Slice(values.iter())))
        }
        #[cfg(pbrs_std)]
        {
            #[cfg(feature = "fixed-kernel")]
            if let Source::Slice(v) = self.0 {
                return RepeatedIter(IterSource::Values(Values::Slice(v.iter())));
            }
            #[cfg(not(feature = "fixed-kernel"))]
            let records = match self.0 {
                Source::Slice(v) => {
                    return RepeatedIter(IterSource::Values(Values::Slice(v.iter())));
                }
                Source::Bytes(run) => Some(run),
                Source::Kernel(raw, _) => {
                    // SAFETY: this view keeps the array and all its payloads live.
                    unsafe { &(*raw).items }.untouched()
                }
            };
            #[cfg(not(feature = "fixed-kernel"))]
            if let Some(run) = records {
                if let Some((wire, width, prefix)) = run.fixed_records() {
                    return RepeatedIter(IterSource::FixedBytes {
                        wire,
                        width: usize::from(width),
                        prefix: usize::from(prefix),
                    });
                }
                if let Some((wire, ranges)) = run.ranges() {
                    return RepeatedIter(IterSource::Ranges {
                        wire,
                        ranges: ranges.iter(),
                    });
                }
            }
            // The ordinary indexed getter also covers short runs and edited slots.
            RepeatedIter(IterSource::Values(Values::Indexed {
                view: self,
                index: 0,
                end: self.len(),
            }))
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for RepeatedView<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Source::Slice(v) => fmt::Debug::fmt(v, f),
            #[cfg(pbrs_std)]
            _ => f.debug_list().finish(),
        }
    }
}

/// Mutable proxy of a repeated field.
pub struct RepeatedMut<'msg, T> {
    inner: Option<&'msg mut Vec<T>>,
    /// An absent field that the first write will create.
    deferred: Option<Deferred<'msg, Vec<T>>>,
    #[cfg(pbrs_std)]
    raw: Option<*const crate::runtime::RawArrayInner>,
    #[cfg(pbrs_std)]
    kernel_codec: Option<crate::runtime::KernelCodec<'msg, T>>,
    #[cfg(pbrs_std)]
    arena: Option<&'msg crate::runtime::Arena>,
}

impl<'msg, T> RepeatedMut<'msg, T> {
    /// Edit an absent field. `open` runs before the first write.
    #[doc(hidden)]
    #[inline(always)]
    pub fn deferred(slot: &'msg mut ColdSlot, open: fn(&mut ColdSlot) -> &mut Vec<T>) -> Self {
        Self {
            inner: None,
            deferred: Some(Deferred::new(slot, open)),
            #[cfg(pbrs_std)]
            raw: None,
            #[cfg(pbrs_std)]
            kernel_codec: None,
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    /// The vector to write to, unless the kernel stores this field.
    #[inline(always)]
    fn vec(&mut self) -> Option<&mut Vec<T>> {
        self.open();
        self.inner.as_deref_mut()
    }

    /// Create a deferred field before writing to it.
    #[inline(always)]
    fn open(&mut self) {
        if let Some(field) = self.deferred.take() {
            self.inner = Some(field.open());
        }
    }

    pub fn from_vec(inner: &'msg mut Vec<T>) -> Self {
        Self {
            inner: Some(inner),
            deferred: None,
            #[cfg(pbrs_std)]
            raw: None,
            #[cfg(pbrs_std)]
            kernel_codec: None,
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    #[doc(hidden)]
    /// # Safety
    /// `raw` must contain `T` values in an arena that outlives `'msg` and be
    /// exclusively borrowed by this mutator, just as for [`Self::from_inner`].
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    pub unsafe fn from_raw_inner(raw: *const crate::runtime::RawArrayInner) -> Self
    where
        T: crate::internal::EntityType,
        T::Tag: crate::runtime::KernelCollectionValue<T>,
    {
        Self {
            inner: None,
            deferred: None,
            #[cfg(pbrs_std)]
            raw: Some(raw),
            #[cfg(pbrs_std)]
            kernel_codec: <T::Tag as crate::runtime::KernelCollectionValue<T>>::codec(),
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    #[doc(hidden)]
    /// # Safety
    /// `inner.raw` must contain `T` values owned by `inner.arena` for `'msg` and
    /// be exclusively borrowed by this mutator.
    #[cfg(pbrs_std)]
    pub unsafe fn from_inner(
        _private: crate::internal::Private,
        inner: crate::runtime::InnerRepeatedMut<'msg>,
    ) -> Self
    where
        T: crate::internal::EntityType,
        T::Tag: crate::runtime::KernelCollectionValue<T>,
    {
        Self {
            inner: None,
            deferred: None,
            #[cfg(pbrs_std)]
            raw: Some(inner.raw),
            #[cfg(pbrs_std)]
            kernel_codec: <T::Tag as crate::runtime::KernelCollectionValue<T>>::codec(),
            #[cfg(pbrs_std)]
            arena: Some(inner.arena),
        }
    }

    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    #[inline(always)]
    fn push_raw(&mut self, raw: *const crate::runtime::RawArrayInner, value: T)
    where
        T: 'static,
    {
        crate::runtime::kernel_array_push(raw, value, self.arena, self.kernel_codec);
    }
    #[cfg(feature = "fixed-kernel")]
    #[inline(always)]
    fn push_raw(&mut self, raw: *const crate::runtime::RawArrayInner, value: T)
    where
        T: 'static,
    {
        if let Some(arena) = self.arena {
            // SAFETY: this has the only access to the list and its arena.
            unsafe { crate::runtime::kernel_array_push(raw, value, arena, self.kernel_codec) };
        }
    }

    #[cfg(pbrs_std)]
    #[inline]
    pub fn push(&mut self, value: impl crate::proxied::IntoProxied<T>)
    where
        T: 'static,
    {
        #[cfg(feature = "fixed-kernel")]
        if let (Some(raw), Some(arena)) = (self.raw, self.arena) {
            let private = crate::internal::Private;
            if let Some(bytes) = value.borrowed_bytes(private) {
                // The message keeps a large buffer instead of copying it.
                let small = bytes.len() < crate::kernel::node::KEEP_FROM;
                if small || !value.owns_bytes(private) {
                    // SAFETY: as in `push_raw`. False if `T` is not a string.
                    if unsafe { crate::runtime::kernel_array_push_bytes::<T>(raw, bytes, arena) } {
                        return;
                    }
                }
            }
        }
        if let Some(v) = self.vec() {
            value.push_proxied(crate::internal::Private, v);
        } else {
            self.push_kernel(value.into_proxied(crate::internal::Private));
        }
    }

    // Keep the kernel out of the loop that fills a native field.
    #[cfg(pbrs_std)]
    #[inline(never)]
    fn push_kernel(&mut self, value: T)
    where
        T: 'static,
    {
        if let Some(raw) = self.raw {
            self.push_raw(raw, value);
        }
    }

    #[cfg(not(pbrs_std))]
    pub fn push(&mut self, value: impl crate::proxied::IntoProxied<T>)
    where
        T: 'static,
    {
        if let Some(values) = self.vec() {
            value.push_proxied(crate::internal::Private, values);
        }
    }

    #[cfg(pbrs_std)]
    pub fn len(&self) -> usize {
        if let Some(v) = self.inner.as_ref() {
            v.len()
        } else if let Some(raw) = self.raw {
            unsafe { (*raw).items.len() }
        } else {
            0
        }
    }

    #[cfg(not(pbrs_std))]
    pub fn len(&self) -> usize {
        self.inner.as_ref().map_or(0, |values| values.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, index: usize) -> Option<crate::proxied::View<'_, T>>
    where
        T: crate::proxied::Proxied + 'static,
    {
        self.as_view().get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<crate::proxied::Mut<'_, T>>
    where
        T: crate::proxied::MutProxied + 'static,
    {
        if let Some(v) = self.inner.as_deref_mut() {
            return v.get_mut(index).map(crate::proxied::AsMut::as_mut);
        }
        #[cfg(pbrs_std)]
        if let (Some(raw), Some(arena)) = (self.raw, self.arena) {
            return unsafe {
                crate::runtime::kernel_repeated_get_mut::<T>(raw, index, arena, self.kernel_codec)
            };
        }
        None
    }

    /// The value at `index`.
    ///
    /// # Safety
    /// `index` must be less than [`len`](Self::len).
    pub unsafe fn get_unchecked(&self, index: usize) -> crate::proxied::View<'_, T>
    where
        T: crate::proxied::Proxied + 'static,
    {
        // SAFETY: the caller guarantees that the index is in bounds.
        unsafe { self.as_view().get_unchecked(index) }
    }

    /// Mutable access to the value at `index`.
    ///
    /// # Safety
    /// `index` must be less than [`len`](Self::len).
    pub unsafe fn get_mut_unchecked(&mut self, index: usize) -> crate::proxied::Mut<'_, T>
    where
        T: crate::proxied::MutProxied + 'static,
    {
        // SAFETY: the caller guarantees that the index is in bounds.
        unsafe { self.get_mut(index).unwrap_unchecked() }
    }

    /// The first value.
    pub fn first(&self) -> Option<crate::proxied::View<'_, T>>
    where
        T: crate::proxied::Proxied + 'static,
    {
        self.as_view().first()
    }

    /// The last value.
    pub fn last(&self) -> Option<crate::proxied::View<'_, T>>
    where
        T: crate::proxied::Proxied + 'static,
    {
        self.as_view().last()
    }

    /// Mutable access to the first value.
    pub fn first_mut(&mut self) -> Option<crate::proxied::Mut<'_, T>>
    where
        T: crate::proxied::MutProxied + 'static,
    {
        self.get_mut(0)
    }

    /// Mutable access to the last value.
    pub fn last_mut(&mut self) -> Option<crate::proxied::Mut<'_, T>>
    where
        T: crate::proxied::MutProxied + 'static,
    {
        self.get_mut(self.len().checked_sub(1)?)
    }

    /// Replace the value at `index`.
    ///
    /// # Safety
    /// `index` must be less than [`len`](Self::len).
    pub unsafe fn set_unchecked(&mut self, index: usize, value: impl IntoProxied<T>)
    where
        T: 'static,
    {
        self.set(index, value);
    }

    pub fn push_default(&mut self) -> crate::proxied::Mut<'_, T>
    where
        T: Default + crate::proxied::MutProxied + 'static,
    {
        #[cfg(feature = "fixed-kernel")]
        let in_place = match (self.raw, self.arena) {
            // SAFETY: this has the only access to the list and its arena.
            (Some(raw), Some(arena)) => unsafe {
                crate::runtime::kernel_array_push_default(raw, arena, self.kernel_codec)
            },
            _ => false,
        };
        #[cfg(not(feature = "fixed-kernel"))]
        let in_place = false;
        if !in_place {
            self.push(T::default());
        }
        let i = self.len() - 1;
        self.get_mut(i).expect("just pushed")
    }

    #[cfg(pbrs_std)]
    pub fn set(&mut self, index: usize, value: impl crate::proxied::IntoProxied<T>)
    where
        T: 'static,
    {
        let value = crate::proxied::IntoProxied::into_proxied(value, crate::internal::Private);
        if let Some(v) = self.vec() {
            v[index] = value;
        } else if let Some(raw) = self.raw {
            #[cfg(not(feature = "fixed-kernel"))]
            // SAFETY: this has the only access to the list.
            unsafe {
                crate::runtime::kernel_repeated_set(raw, index, value, self.kernel_codec);
            }
            #[cfg(feature = "fixed-kernel")]
            if let Some(arena) = self.arena {
                // SAFETY: as above, and to its arena.
                unsafe {
                    crate::runtime::kernel_repeated_set(
                        raw,
                        index,
                        value,
                        arena,
                        self.kernel_codec,
                    );
                }
            }
        }
    }

    #[cfg(not(pbrs_std))]
    pub fn set(&mut self, index: usize, value: impl crate::proxied::IntoProxied<T>)
    where
        T: 'static,
    {
        let value = crate::proxied::IntoProxied::into_proxied(value, crate::internal::Private);
        if let Some(values) = self.vec() {
            values[index] = value;
        }
    }

    /// Append every value of `iter`.
    pub fn extend<U: IntoProxied<T>>(&mut self, iter: impl IntoIterator<Item = U>)
    where
        T: 'static,
    {
        let private = crate::internal::Private;
        let mut iter = iter.into_iter();
        if self.deferred.is_some() {
            // Extending by nothing leaves the field absent.
            let Some(first) = iter.next() else { return };
            if let Some(values) = self.vec() {
                values.reserve(iter.size_hint().0.saturating_add(1));
                values.push(first.into_proxied(private));
            }
        }
        if let Some(values) = self.inner.as_deref_mut() {
            if values.capacity() == 0 {
                *values = Vec::with_capacity(iter.size_hint().0);
            }
            if core::mem::needs_drop::<T>() {
                values.reserve(iter.size_hint().0);
                iter.for_each(|value| value.push_proxied(private, values));
            } else {
                values.extend(iter.map(|v| v.into_proxied(private)));
            }
            return;
        }
        #[cfg(feature = "fixed-kernel")]
        if !core::mem::needs_drop::<T>() {
            if let (Some(raw), Some(arena)) = (self.raw, self.arena) {
                let values = iter.map(|v| v.into_proxied(private));
                // SAFETY: this has the only access to the list and its arena.
                unsafe {
                    crate::runtime::kernel_array_extend(raw, values, arena, self.kernel_codec);
                }
                return;
            }
        }
        for item in iter {
            self.push(item);
        }
    }

    /// Replace this field's values with copies of the source values, in order.
    /// The destination reuses its vector capacity when possible. Copying an
    /// empty view clears the field. Use [`Self::extend`] to keep existing values.
    ///
    /// ```
    /// use pbrs::Repeated;
    ///
    /// let source = Repeated::from_vec(vec![4_i64, 8]);
    /// let mut dest = Repeated::from_vec(vec![1_i64]);
    /// dest.as_mut().copy_from(source.as_view());
    /// assert_eq!(dest.as_slice(), &[4, 8]);
    /// ```
    #[inline(always)]
    pub fn copy_from(&mut self, src: RepeatedView<'_, T>)
    where
        T: crate::proxied::Proxied + 'static,
        for<'a> crate::proxied::View<'a, T>: crate::proxied::IntoProxied<T>,
    {
        let source = match src.0 {
            #[cfg(pbrs_std)]
            _ if self.raw.is_some() => return self.copy_from_indexed(src),
            Source::Slice(v) => v,
            #[cfg(pbrs_std)]
            _ => return self.copy_from_indexed(src),
        };
        if self.deferred.is_some() && source.is_empty() {
            return;
        }
        if let Some(values) = self.vec() {
            values.clear();
            let owned = |v: &T| -> T { AsView::as_view(v).into_proxied(crate::internal::Private) };
            match source {
                [] => {}
                [one] => values.push(owned(one)),
                batch => match T::COPY_REPEATED_SLICE {
                    Some(copy) => copy(values, batch),
                    None => values.extend(batch.iter().map(owned)),
                },
            }
        }
    }

    // An arena can contain an unknown closed-enum value. A missing
    // view at one index must not hide later values.
    #[cfg(pbrs_std)]
    fn copy_from_indexed(&mut self, src: RepeatedView<'_, T>)
    where
        T: crate::proxied::Proxied + 'static,
        for<'a> crate::proxied::View<'a, T>: crate::proxied::IntoProxied<T>,
    {
        self.clear();
        #[cfg(feature = "fixed-kernel")]
        if let (Source::Slice(values), Some(raw), Some(arena)) = (&src.0, self.raw, self.arena) {
            let codec = self.kernel_codec;
            // SAFETY: this has the only access to the list and its arena.
            if unsafe { crate::runtime::kernel_array_extend_numbers(raw, values, arena, codec) } {
                return;
            }
        }
        for i in 0..src.len() {
            if let Some(v) = src.get(i) {
                self.push(v);
            }
        }
    }

    #[cfg(pbrs_std)]
    pub fn clear(&mut self) {
        if let Some(v) = self.inner.as_mut() {
            v.clear();
        } else if let Some(raw) = self.raw {
            #[cfg(not(feature = "fixed-kernel"))]
            // SAFETY: this has the only access to the list.
            unsafe {
                (*raw).items.clear();
                (*raw).strs.borrow_mut().clear();
            }
            #[cfg(feature = "fixed-kernel")]
            if let Some(arena) = self.arena {
                // SAFETY: as above, and to its arena.
                unsafe { crate::runtime::kernel_array_clear::<T>(raw, arena, self.kernel_codec) };
            }
        }
    }

    #[cfg(not(pbrs_std))]
    pub fn clear(&mut self) {
        if let Some(values) = self.inner.as_mut() {
            values.clear();
        }
    }

    pub fn iter(&self) -> RepeatedIter<'_, T> {
        self.as_view().iter()
    }

    pub fn as_view(&self) -> RepeatedView<'_, T> {
        #[cfg(pbrs_std)]
        if let Some(raw) = self.raw {
            // SAFETY: the view borrows this mutator, or its whole lifetime.
            return unsafe { RepeatedView::from_kernel(raw, self.kernel_codec) };
        }
        RepeatedView::from_slice(self.inner.as_ref().map(|v| v.as_slice()).unwrap_or(&[]))
    }
}

impl<'msg, T: crate::Message> RepeatedMut<'msg, T> {
    /// Edit repeated messages in place, one child at a time.
    ///
    /// The cursor takes ownership of the field proxy. Its `next()` and
    /// `next_back()` methods borrow the cursor until the returned child is
    /// last used. Use a `while let` loop so each edit finishes before the
    /// next step. Both directions share the same remaining `len()`.
    ///
    /// ```
    /// use pbrs::{Clear, Message, RepeatedMut};
    ///
    /// fn clear_children<T: Message>(children: RepeatedMut<'_, T>) {
    ///     let mut cursor = children.iter_mut();
    ///     while let Some(mut child) = cursor.next() {
    ///         child.clear();
    ///     }
    /// }
    /// ```
    ///
    /// Two children cannot be borrowed at the same time.
    ///
    /// ```compile_fail,E0499
    /// use pbrs::{Message, RepeatedMut};
    ///
    /// fn overlap<T: Message>(children: RepeatedMut<'_, T>) {
    ///     let mut cursor = children.iter_mut();
    ///     let first = cursor.next();
    ///     let last = cursor.next_back();
    ///     drop((first, last));
    /// }
    /// ```
    pub fn iter_mut(self) -> RepeatedMutIter<'msg, T> {
        RepeatedMutIter {
            remaining: 0..self.len(),
            field: self,
        }
    }
}

/// A lending cursor over repeated messages. Each step reborrows the field.
pub struct RepeatedMutIter<'msg, T> {
    field: RepeatedMut<'msg, T>,
    remaining: core::ops::Range<usize>,
}

impl<T: crate::Message> RepeatedMutIter<'_, T> {
    /// Number of children still available from either end.
    pub fn len(&self) -> usize {
        self.remaining.len()
    }

    /// Borrow the next child from the front.
    pub fn next(&mut self) -> Option<crate::Mut<'_, T>> {
        self.field.get_mut(self.remaining.next()?)
    }

    /// Borrow the next child from the back.
    pub fn next_back(&mut self) -> Option<crate::Mut<'_, T>> {
        self.field.get_mut(self.remaining.next_back()?)
    }
}

impl<T: fmt::Debug> fmt::Debug for RepeatedMut<'_, T> {
    #[cfg(pbrs_std)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.inner.as_ref() {
            Some(v) => fmt::Debug::fmt(*v, f),
            None if self.raw.is_none() => f.debug_list().finish(),
            None => f
                .debug_struct("RepeatedMut")
                .field("raw", &self.raw)
                .finish(),
        }
    }

    #[cfg(not(pbrs_std))]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.inner.as_ref() {
            Some(values) => fmt::Debug::fmt(*values, f),
            None => f.debug_list().finish(),
        }
    }
}

pub struct RepeatedIter<'msg, T>(IterSource<'msg, T>);

// A fixed byte run needs only the remaining wire, stride and payload offset.
// Keep it separate so the record layout is chosen once for a whole scan.
#[cfg_attr(
    feature = "fixed-kernel",
    allow(dead_code, reason = "only the default kernel has lists in wire form")
)]
enum IterSource<'a, T> {
    #[cfg(pbrs_std)]
    FixedBytes {
        wire: &'a [u8],
        width: usize,
        prefix: usize,
    },
    #[cfg(pbrs_std)]
    Ranges {
        wire: &'a [u8],
        ranges: core::slice::Iter<'a, core::ops::Range<u32>>,
    },
    Values(Values<'a, T>),
}

enum Values<'a, T> {
    Slice(core::slice::Iter<'a, T>),
    #[cfg(pbrs_std)]
    Indexed {
        view: RepeatedView<'a, T>,
        index: usize,
        end: usize,
    },
}

impl<'msg, T: crate::proxied::Proxied + 'static> Iterator for RepeatedIter<'msg, T> {
    type Item = crate::proxied::View<'msg, T>;

    // Keep the source choice outside a native slice traversal.
    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.0 {
            IterSource::Values(Values::Slice(values)) => {
                values.next().map(crate::proxied::AsView::as_view)
            }
            #[cfg(pbrs_std)]
            IterSource::FixedBytes {
                wire,
                width,
                prefix,
            } => {
                let (record, rest) = wire.split_at_checked(*width)?;
                *wire = rest;
                crate::runtime::bytes_to_view::<T>(record.get(*prefix..)?)
            }
            #[cfg(pbrs_std)]
            IterSource::Ranges { wire, ranges } => {
                let r = ranges.next()?;
                crate::runtime::bytes_to_view::<T>(wire.get(r.start as usize..r.end as usize)?)
            }
            #[cfg(pbrs_std)]
            IterSource::Values(Values::Indexed { view, index, end }) => {
                if *index >= *end {
                    return None;
                }
                let item = view.get(*index)?;
                *index += 1;
                Some(item)
            }
        }
    }

    // The source already knows the number of entries and the location of
    // each payload. Skipping does not need to construct the discarded views.
    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        if n != 0 {
            match &mut self.0 {
                IterSource::Values(Values::Slice(values)) => {
                    values.nth(n - 1)?;
                }
                #[cfg(pbrs_std)]
                IterSource::FixedBytes { wire, width, .. } => {
                    let start = n.saturating_mul(*width);
                    *wire = wire.get(start..).unwrap_or_default();
                }
                #[cfg(pbrs_std)]
                IterSource::Ranges { ranges, .. } => {
                    ranges.nth(n - 1)?;
                }
                #[cfg(pbrs_std)]
                IterSource::Values(Values::Indexed { index, .. }) => {
                    *index = index.saturating_add(n)
                }
            }
        }
        self.next()
    }

    fn count(self) -> usize {
        self.len()
    }

    fn last(mut self) -> Option<Self::Item> {
        let index = self.len().checked_sub(1)?;
        self.nth(index)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = match &self.0 {
            IterSource::Values(Values::Slice(values)) => values.len(),
            #[cfg(pbrs_std)]
            IterSource::FixedBytes { wire, width, .. } => wire.len() / *width,
            #[cfg(pbrs_std)]
            IterSource::Ranges { ranges, .. } => ranges.len(),
            #[cfg(pbrs_std)]
            IterSource::Values(Values::Indexed { index, end, .. }) => end.saturating_sub(*index),
        };
        (n, Some(n))
    }
}

impl<T: crate::proxied::Proxied + 'static> ExactSizeIterator for RepeatedIter<'_, T> {
    fn len(&self) -> usize {
        self.size_hint().0
    }
}

impl<T: crate::proxied::Proxied + 'static> core::iter::FusedIterator for RepeatedIter<'_, T> {}

impl<T: crate::proxied::Proxied + 'static> DoubleEndedIterator for RepeatedIter<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match &mut self.0 {
            IterSource::Values(Values::Slice(values)) => {
                values.next_back().map(crate::proxied::AsView::as_view)
            }
            #[cfg(pbrs_std)]
            IterSource::FixedBytes {
                wire,
                width,
                prefix,
            } => {
                let (rest, record) = wire.split_at_checked(wire.len().checked_sub(*width)?)?;
                *wire = rest;
                crate::runtime::bytes_to_view::<T>(record.get(*prefix..)?)
            }
            #[cfg(pbrs_std)]
            IterSource::Ranges { wire, ranges } => {
                let r = ranges.next_back()?;
                crate::runtime::bytes_to_view::<T>(wire.get(r.start as usize..r.end as usize)?)
            }
            #[cfg(pbrs_std)]
            IterSource::Values(Values::Indexed { view, index, end }) => {
                if *index >= *end {
                    return None;
                }
                let item = view.get(*end - 1)?;
                *end -= 1;
                Some(item)
            }
        }
    }
}

impl<T> Clone for RepeatedIter<'_, T> {
    fn clone(&self) -> Self {
        Self(match &self.0 {
            #[cfg(pbrs_std)]
            IterSource::FixedBytes {
                wire,
                width,
                prefix,
            } => IterSource::FixedBytes {
                wire,
                width: *width,
                prefix: *prefix,
            },
            #[cfg(pbrs_std)]
            IterSource::Ranges { wire, ranges } => IterSource::Ranges {
                wire,
                ranges: ranges.clone(),
            },
            IterSource::Values(Values::Slice(values)) => {
                IterSource::Values(Values::Slice(values.clone()))
            }
            #[cfg(pbrs_std)]
            IterSource::Values(Values::Indexed { view, index, end }) => {
                IterSource::Values(Values::Indexed {
                    view: *view,
                    index: *index,
                    end: *end,
                })
            }
        })
    }
}

impl<T: crate::proxied::Proxied + 'static> fmt::Debug for RepeatedIter<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RepeatedIter")
            .field("remaining", &self.len())
            .finish()
    }
}

impl<'a, T: crate::proxied::Proxied + 'static> IntoIterator for RepeatedView<'a, T> {
    type Item = crate::proxied::View<'a, T>;
    type IntoIter = RepeatedIter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T: crate::proxied::Proxied + 'static> IntoIterator for &RepeatedView<'a, T> {
    type Item = crate::proxied::View<'a, T>;
    type IntoIter = RepeatedIter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T: crate::proxied::Proxied + 'static> IntoIterator for RepeatedMut<'a, T> {
    type Item = crate::proxied::View<'a, T>;
    type IntoIter = RepeatedIter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_view().iter()
    }
}

impl<'a, 'b, T: crate::proxied::Proxied + 'static> IntoIterator for &'b RepeatedMut<'a, T>
where
    'a: 'b,
{
    type Item = crate::proxied::View<'b, T>;
    type IntoIter = RepeatedIter<'b, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_view().iter()
    }
}

impl<T: 'static> SealedInternal for Repeated<T> {}
impl<T: 'static> Proxied for Repeated<T> {
    type View<'msg> = RepeatedView<'msg, T>;
}
impl<T: 'static> MutProxied for Repeated<T> {
    type Mut<'msg> = RepeatedMut<'msg, T>;
}
impl<T: 'static> AsView for Repeated<T> {
    type Proxied = Self;
    fn as_view(&self) -> RepeatedView<'_, T> {
        Repeated::as_view(self)
    }
}
impl<T: 'static> AsMut for Repeated<T> {
    type MutProxied = Self;
    fn as_mut(&mut self) -> RepeatedMut<'_, T> {
        Repeated::as_mut(self)
    }
}

impl<T> SealedInternal for RepeatedView<'_, T> {}
impl<T: 'static> AsView for RepeatedView<'_, T> {
    type Proxied = Repeated<T>;
    fn as_view(&self) -> RepeatedView<'_, T> {
        *self
    }
}
impl<'msg, T: 'static> IntoView<'msg> for RepeatedView<'msg, T> {
    fn into_view<'shorter>(self) -> RepeatedView<'shorter, T>
    where
        'msg: 'shorter,
    {
        self
    }
}

impl<T> SealedInternal for RepeatedMut<'_, T> {}
impl<T: 'static> AsView for RepeatedMut<'_, T> {
    type Proxied = Repeated<T>;
    fn as_view(&self) -> RepeatedView<'_, T> {
        self.as_view()
    }
}
impl<T: 'static> AsMut for RepeatedMut<'_, T> {
    type MutProxied = Repeated<T>;
    fn as_mut(&mut self) -> RepeatedMut<'_, T> {
        self.open();
        RepeatedMut {
            inner: self.inner.as_deref_mut(),
            deferred: None,
            #[cfg(pbrs_std)]
            raw: self.raw,
            #[cfg(pbrs_std)]
            kernel_codec: self.kernel_codec,
            #[cfg(pbrs_std)]
            arena: self.arena,
        }
    }
}
impl<'msg, T: 'static> IntoView<'msg> for RepeatedMut<'msg, T> {
    fn into_view<'shorter>(self) -> RepeatedView<'shorter, T>
    where
        'msg: 'shorter,
    {
        #[cfg(pbrs_std)]
        if let Some(raw) = self.raw {
            // SAFETY: the view borrows this mutator, or its whole lifetime.
            return unsafe { RepeatedView::from_kernel(raw, self.kernel_codec) };
        }
        RepeatedView::from_slice(self.inner.map(|v| v.as_slice()).unwrap_or(&[]))
    }
}
impl<'msg, T: 'static> IntoMut<'msg> for RepeatedMut<'msg, T> {
    fn into_mut<'shorter>(self) -> RepeatedMut<'shorter, T>
    where
        'msg: 'shorter,
    {
        RepeatedMut {
            inner: self.inner,
            deferred: self.deferred,
            #[cfg(pbrs_std)]
            raw: self.raw,
            #[cfg(pbrs_std)]
            kernel_codec: self.kernel_codec,
            #[cfg(pbrs_std)]
            arena: self.arena,
        }
    }
}

/// Any sequence of convertible values. This covers iterators, as Google's
/// crate does, and also vectors, arrays, views and mutators.
impl<T: 'static, I, U> IntoProxied<Repeated<T>> for I
where
    I: IntoIterator<Item = U>,
    U: IntoProxied<T>,
{
    fn into_proxied(self, _private: crate::internal::Private) -> Repeated<T> {
        self.into_iter().collect()
    }
}

impl<T: 'static, U: IntoProxied<T>> Extend<U> for RepeatedMut<'_, T> {
    fn extend<I: IntoIterator<Item = U>>(&mut self, iter: I) {
        RepeatedMut::extend(self, iter);
    }
}

/// Used by `proto!` list/map literals so a field mutator can take either a
/// repeated element or a map key/value pair.
pub trait ProtoPut<T> {
    fn proto_put(&mut self, v: T);
}

impl<'msg, T> RepeatedMut<'msg, T> {
    pub fn proto_put(&mut self, v: T)
    where
        T: 'static,
    {
        self.push(v);
    }
}

impl<T: 'static> ProtoPut<T> for RepeatedMut<'_, T> {
    fn proto_put(&mut self, v: T) {
        RepeatedMut::proto_put(self, v);
    }
}

/// Types allowed as a simple field, repeated element, or map value.
///
/// Code that is generic over field values can turn a view back into an owned
/// value through the `IntoProxied` bound on [`Proxied::View`].
pub trait Singular:
    Proxied + SealedInternal + Clone + for<'a> Proxied<View<'a>: IntoProxied<Self>>
{
}

impl<T> Singular for T where
    T: Proxied + SealedInternal + Clone + for<'a> Proxied<View<'a>: IntoProxied<T>>
{
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_eq_and_zeroed() {
        let z: Repeated<i32> = unsafe { core::mem::zeroed() };
        assert!(z.is_empty());
        assert_eq!(z, Repeated::new());
        assert_eq!(z, Repeated::from_vec(Vec::new()));
        drop(z);
    }

    #[test]
    fn jumping_through_a_repeated_slice_updates_its_remaining_len() {
        let values = Repeated::from_vec(Vec::from([1i32, 2, 3, 4]));
        let mut iter = values.as_view().iter();
        assert_eq!(iter.nth(1), Some(2));
        assert_eq!(iter.len(), 2);
        assert_eq!(iter.last(), Some(4));

        let mut iter = values.as_view().iter();
        assert_eq!(iter.nth(usize::MAX), None);
        assert_eq!(iter.next(), None);
        assert_eq!(iter.len(), 0);
    }

    #[test]
    fn push_then_clear() {
        let mut r = Repeated::new();
        r.push(1);
        r.push(2);
        assert_eq!(r.as_slice(), &[1, 2]);
        r.clear();
        assert!(r.is_empty());
        assert_eq!(r, Repeated::new());
    }

    /// A list field of a message.
    #[cfg(feature = "fixed-kernel")]
    type ListField = crate::runtime::tests::Message;
    /// A list in an arena.
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    struct ListField(crate::runtime::Arena, crate::runtime::RawRepeatedField);
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    impl Default for ListField {
        fn default() -> Self {
            let arena = crate::runtime::Arena::new();
            let list = arena.alloc_array();
            Self(arena, list)
        }
    }
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    impl ListField {
        fn texts<T>(&mut self) -> RepeatedMut<'_, T>
        where
            T: crate::internal::EntityType<Tag = crate::internal::entity_tag::PrimitiveTag>,
        {
            let inner = crate::runtime::InnerRepeatedMut::new(self.1, &self.0);
            // SAFETY: a test uses one type of text, and `self` is borrowed.
            unsafe { RepeatedMut::from_inner(crate::internal::Private, inner) }
        }
    }

    #[test]
    #[cfg(pbrs_std)]
    fn arena_backed_repeated_strings_are_reclaimed() {
        let mut field = ListField::default();
        let mut values = field.texts::<crate::string::ProtoString>();
        values.push("alpha");
        values.extend(["beta", "delta"].map(crate::string::ProtoString::from));
        assert_eq!(values.len(), 3);
        assert_eq!(
            values.get(2).map(|value| value.as_bytes()),
            Some(b"delta".as_slice())
        );
        values.set(0, "gamma");
        assert_eq!(
            values.get(0).map(|value| value.as_bytes()),
            Some(b"gamma".as_slice())
        );
        values.clear();
        assert!(values.is_empty());
    }

    #[test]
    #[cfg(pbrs_std)]
    fn arena_backed_set_preserves_other_slots_and_survives_panics() {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        struct Owner;
        impl AsRef<[u8]> for Owner {
            fn as_ref(&self) -> &[u8] {
                b"new"
            }
        }
        impl Drop for Owner {
            fn drop(&mut self) {
                panic!("owner cleanup");
            }
        }

        let mut field = ListField::default();
        let mut values = field.texts::<crate::string::ProtoBytes>();
        assert!(catch_unwind(AssertUnwindSafe(|| values.set(0, b"empty"))).is_err());
        for bytes in [b"one", b"two", b"end"] {
            values.push(bytes);
        }
        assert!(catch_unwind(AssertUnwindSafe(|| values.set(3, b"past"))).is_err());
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                values.set(1, bytes::Bytes::from_owner(Owner));
            }))
            .is_err()
        );
        // The fixed-offset kernel copies the bytes before their owner goes.
        let second = if cfg!(feature = "fixed-kernel") {
            b"new"
        } else {
            b"two"
        };
        assert!(
            values
                .iter()
                .eq([b"one", second, b"end"].map(|s| s.as_slice()))
        );
        values.set(1, b"new");
        assert!(
            values
                .iter()
                .eq([b"one", b"new", b"end"].map(|s| s.as_slice()))
        );
    }
}
