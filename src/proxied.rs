use crate::internal::SealedInternal;
#[cfg(not(pbrs_std))]
use alloc::vec::Vec;

/// A type that can be accessed through a reference-like proxy.
pub trait Proxied: SealedInternal + AsView<Proxied = Self> + Sized + 'static {
    type View<'msg>: AsView<Proxied = Self> + IntoView<'msg>;
}

/// A type that can be accessed through a mutable proxy.
pub trait MutProxied: SealedInternal + Proxied + AsMut<MutProxied = Self> + 'static {
    type Mut<'msg>: AsMut<MutProxied = Self> + IntoMut<'msg> + IntoView<'msg>;
}

pub type View<'msg, T> = <T as Proxied>::View<'msg>;
pub type Mut<'msg, T> = <T as MutProxied>::Mut<'msg>;

pub trait AsView: SealedInternal {
    type Proxied: Proxied;
    fn as_view(&self) -> View<'_, Self::Proxied>;
}

pub trait IntoView<'msg>: SealedInternal + AsView {
    fn into_view<'shorter>(self) -> View<'shorter, Self::Proxied>
    where
        'msg: 'shorter;
}

pub trait AsMut: SealedInternal + AsView<Proxied = Self::MutProxied> {
    type MutProxied: MutProxied;
    fn as_mut(&mut self) -> Mut<'_, Self::MutProxied>;
}

pub trait IntoMut<'msg>: SealedInternal + AsMut {
    fn into_mut<'shorter>(self) -> Mut<'shorter, Self::MutProxied>
    where
        'msg: 'shorter;
}

/// A value-to-`Proxied` conversion that consumes the input.
pub trait IntoProxied<T> {
    fn into_proxied(self, _private: crate::internal::Private) -> T;
    /// The bytes of a string or of bytes that are there without a conversion.
    /// A setter can then copy them without making an owned value first.
    #[doc(hidden)]
    #[inline(always)]
    fn borrowed_bytes(&self, _private: crate::internal::Private) -> Option<&[u8]> {
        None
    }
    /// Whether the conversion gives away a buffer instead of making one. A
    /// setter can then keep a large value.
    #[doc(hidden)]
    #[inline(always)]
    fn owns_bytes(&self, _private: crate::internal::Private) -> bool {
        false
    }

    /// Append the converted value to a list. String and bytes slices build
    /// it in place.
    #[doc(hidden)]
    #[inline(always)]
    fn push_proxied(self, private: crate::internal::Private, values: &mut Vec<T>)
    where
        Self: Sized,
    {
        crate::repeated::push_value(values, self.into_proxied(private));
    }
}

impl<T> IntoProxied<T> for T {
    fn into_proxied(self, _private: crate::internal::Private) -> T {
        self
    }
}

macro_rules! impl_copy_proxied {
    ($($t:ty),* $(,)?) => {
        $(
            impl SealedInternal for $t {
                const COPY_REPEATED_SLICE: Option<crate::internal::RepeatedSliceCopy<Self>> =
                    Some(alloc::vec::Vec::extend_from_slice);
            }
            impl Proxied for $t {
                type View<'msg> = $t;
            }
            impl AsView for $t {
                type Proxied = Self;
                fn as_view(&self) -> $t {
                    *self
                }
            }
            impl<'msg> IntoView<'msg> for $t {
                fn into_view<'shorter>(self) -> $t
                where
                    'msg: 'shorter,
                {
                    self
                }
            }
        )*
    };
}

impl_copy_proxied!(i32, i64, u32, u64, f32, f64, bool);

impl<T: Proxied> SealedInternal for &T {}
impl<T: Proxied> AsView for &T {
    type Proxied = T::Proxied;
    fn as_view(&self) -> View<'_, Self::Proxied> {
        (**self).as_view()
    }
}

impl<T: Proxied> SealedInternal for &mut T {}
impl<T: Proxied> AsView for &mut T {
    type Proxied = T::Proxied;
    fn as_view(&self) -> View<'_, Self::Proxied> {
        (**self).as_view()
    }
}

impl<'msg, T: Proxied> IntoView<'msg> for &'msg T {
    fn into_view<'shorter>(self) -> View<'shorter, T>
    where
        'msg: 'shorter,
    {
        (*self).as_view()
    }
}

impl<'msg, T: Proxied> IntoView<'msg> for &'msg mut T {
    fn into_view<'shorter>(self) -> View<'shorter, T>
    where
        'msg: 'shorter,
    {
        (*self).as_view()
    }
}

impl<T: MutProxied> AsMut for &mut T {
    type MutProxied = T::MutProxied;
    fn as_mut(&mut self) -> Mut<'_, Self::MutProxied> {
        (*self).as_mut()
    }
}

impl<'msg, T: MutProxied> IntoMut<'msg> for &'msg mut T {
    fn into_mut<'shorter>(self) -> Mut<'shorter, T>
    where
        'msg: 'shorter,
    {
        (*self).as_mut()
    }
}
