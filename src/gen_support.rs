//! Helpers for plugin-generated typed wrappers around dynamic messages.
#![allow(
    clippy::disallowed_types,
    clippy::unwrap_used,
    reason = "legacy default_instance_of uses a short std Mutex; generated code uses per-type OnceLock"
)]

use crate::rt::MemoCell;
#[cfg(pbrs_std)]
use std::any::TypeId;
#[cfg(pbrs_std)]
use std::collections::HashMap;
#[cfg(pbrs_std)]
use std::sync::Mutex;
#[cfg(pbrs_std)]
use std::sync::OnceLock;

#[cfg(pbrs_std)]
struct SyncPtr(*const ());
#[cfg(pbrs_std)]
unsafe impl Send for SyncPtr {}
#[cfg(pbrs_std)]
unsafe impl Sync for SyncPtr {}

/// Process-lifetime default instance (Google `View::default()`).
pub fn default_instance<T: Default>(slot: &'static MemoCell<T>) -> &'static T {
    slot.get_or_init(T::default)
}

/// Compatibility fallback for handwritten and previously generated code.
#[cfg(pbrs_std)]
pub fn default_instance_of<T: Default + Send + Sync + 'static>() -> &'static T {
    static MAP: OnceLock<Mutex<HashMap<TypeId, SyncPtr>>> = OnceLock::new();
    let map = MAP.get_or_init(|| Mutex::new(HashMap::new()));
    let id = TypeId::of::<T>();
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let ptr = guard
        .entry(id)
        .or_insert_with(|| {
            let leaked: &'static T = Box::leak(Box::new(T::default()));
            SyncPtr(leaked as *const T as *const ())
        })
        .0;
    // SAFETY: pointer was created from &'static T of this TypeId.
    unsafe { &*(ptr as *const T) }
}

#[cfg(feature = "reflect")]
mod dynamic_support {
    use crate::dynamic::{DynamicMessage, MapKeyValue, Value};
    use crate::map::{Map, MapKey, MapValue};
    use crate::repeated::Repeated;
    use crate::string::{ProtoBytes, ProtoString};

    pub trait IntoMapKey {
        fn into_map_key(self) -> MapKeyValue;
    }

    impl IntoMapKey for i32 {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::I32(self)
        }
    }
    impl IntoMapKey for i64 {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::I64(self)
        }
    }
    impl IntoMapKey for u32 {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::U32(self)
        }
    }
    impl IntoMapKey for u64 {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::U64(self)
        }
    }
    impl IntoMapKey for bool {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::Bool(self)
        }
    }
    impl IntoMapKey for ProtoString {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::String(self)
        }
    }
    impl IntoMapKey for &str {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::String(ProtoString::from(self))
        }
    }
    impl IntoMapKey for String {
        fn into_map_key(self) -> MapKeyValue {
            MapKeyValue::String(ProtoString::from(self.as_str()))
        }
    }

    pub trait IntoFieldValue {
        fn into_field_value(self) -> Value;
    }

    impl IntoFieldValue for i32 {
        fn into_field_value(self) -> Value {
            Value::Int32(self)
        }
    }
    impl IntoFieldValue for i64 {
        fn into_field_value(self) -> Value {
            Value::Int64(self)
        }
    }
    impl IntoFieldValue for u32 {
        fn into_field_value(self) -> Value {
            Value::Uint32(self)
        }
    }
    impl IntoFieldValue for u64 {
        fn into_field_value(self) -> Value {
            Value::Uint64(self)
        }
    }
    impl IntoFieldValue for bool {
        fn into_field_value(self) -> Value {
            Value::Bool(self)
        }
    }
    impl IntoFieldValue for f32 {
        fn into_field_value(self) -> Value {
            Value::Float(self)
        }
    }
    impl IntoFieldValue for f64 {
        fn into_field_value(self) -> Value {
            Value::Double(self)
        }
    }
    impl IntoFieldValue for ProtoString {
        fn into_field_value(self) -> Value {
            Value::String(self)
        }
    }
    impl IntoFieldValue for ProtoBytes {
        fn into_field_value(self) -> Value {
            Value::Bytes(self)
        }
    }
    impl IntoFieldValue for DynamicMessage {
        fn into_field_value(self) -> Value {
            Value::Message(self)
        }
    }
    impl IntoFieldValue for &str {
        fn into_field_value(self) -> Value {
            Value::String(ProtoString::from(self))
        }
    }

    pub struct DynMapMut<'a, K, V> {
        pub msg: &'a mut DynamicMessage,
        pub number: u32,
        pub _k: core::marker::PhantomData<K>,
        pub _v: core::marker::PhantomData<V>,
    }

    impl<K: IntoMapKey, V: IntoFieldValue> DynMapMut<'_, K, V> {
        pub fn insert(&mut self, k: K, v: V) {
            self.msg
                .insert_map(self.number, k.into_map_key(), v.into_field_value());
        }
    }

    pub struct DynRepeatedMut<'a, V> {
        pub msg: &'a mut DynamicMessage,
        pub number: u32,
        pub _v: core::marker::PhantomData<V>,
    }

    impl<V: IntoFieldValue> DynRepeatedMut<'_, V> {
        pub fn push(&mut self, v: V) {
            self.msg.push(self.number, v.into_field_value());
        }
    }

    pub fn i32_from(v: Option<&Value>) -> i32 {
        match v {
            Some(Value::Int32(n) | Value::Enum(n)) => *n,
            Some(Value::Int64(n)) => *n as i32,
            Some(Value::Uint32(n)) => *n as i32,
            _ => 0,
        }
    }

    pub fn i64_from(v: Option<&Value>) -> i64 {
        match v {
            Some(Value::Int64(n)) => *n,
            Some(Value::Int32(n) | Value::Enum(n)) => i64::from(*n),
            Some(Value::Uint64(n)) => *n as i64,
            _ => 0,
        }
    }

    pub fn u32_from(v: Option<&Value>) -> u32 {
        match v {
            Some(Value::Uint32(n)) => *n,
            Some(Value::Int32(n)) => *n as u32,
            _ => 0,
        }
    }

    pub fn u64_from(v: Option<&Value>) -> u64 {
        match v {
            Some(Value::Uint64(n)) => *n,
            Some(Value::Int64(n)) => *n as u64,
            Some(Value::Uint32(n)) => u64::from(*n),
            _ => 0,
        }
    }

    pub fn bool_from(v: Option<&Value>) -> bool {
        matches!(v, Some(Value::Bool(true)))
    }

    pub fn f32_from(v: Option<&Value>) -> f32 {
        match v {
            Some(Value::Float(n)) => *n,
            Some(Value::Double(n)) => *n as f32,
            _ => 0.0,
        }
    }

    pub fn f64_from(v: Option<&Value>) -> f64 {
        match v {
            Some(Value::Double(n)) => *n,
            Some(Value::Float(n)) => f64::from(*n),
            _ => 0.0,
        }
    }

    pub fn empty_str() -> &'static crate::ProtoStr {
        crate::ProtoStr::from_bytes(b"")
    }

    pub fn str_from(v: Option<&Value>) -> &crate::ProtoStr {
        match v {
            Some(Value::String(s)) => s.as_view(),
            _ => empty_str(),
        }
    }

    pub fn bytes_from(v: Option<&Value>) -> &[u8] {
        match v {
            Some(Value::Bytes(b)) => b.as_bytes(),
            Some(Value::String(s)) => s.as_bytes(),
            _ => b"",
        }
    }

    pub trait FromFieldValue: Sized {
        fn from_field_value(v: &Value) -> Option<Self>;
    }

    pub trait FromMapKey: Sized {
        fn from_map_key(k: &MapKeyValue) -> Option<Self>;
    }

    impl FromFieldValue for i32 {
        fn from_field_value(v: &Value) -> Option<Self> {
            Some(i32_from(Some(v)))
        }
    }
    impl FromFieldValue for i64 {
        fn from_field_value(v: &Value) -> Option<Self> {
            Some(i64_from(Some(v)))
        }
    }
    impl FromFieldValue for u32 {
        fn from_field_value(v: &Value) -> Option<Self> {
            Some(u32_from(Some(v)))
        }
    }
    impl FromFieldValue for u64 {
        fn from_field_value(v: &Value) -> Option<Self> {
            Some(u64_from(Some(v)))
        }
    }
    impl FromFieldValue for bool {
        fn from_field_value(v: &Value) -> Option<Self> {
            Some(bool_from(Some(v)))
        }
    }
    impl FromFieldValue for f32 {
        fn from_field_value(v: &Value) -> Option<Self> {
            Some(f32_from(Some(v)))
        }
    }
    impl FromFieldValue for f64 {
        fn from_field_value(v: &Value) -> Option<Self> {
            Some(f64_from(Some(v)))
        }
    }
    impl FromFieldValue for ProtoString {
        fn from_field_value(v: &Value) -> Option<Self> {
            match v {
                Value::String(s) => Some(s.clone()),
                _ => None,
            }
        }
    }
    impl FromFieldValue for ProtoBytes {
        fn from_field_value(v: &Value) -> Option<Self> {
            match v {
                Value::Bytes(b) => Some(b.clone()),
                Value::String(s) => Some(ProtoBytes::from(s.as_bytes())),
                _ => None,
            }
        }
    }

    impl FromMapKey for i32 {
        fn from_map_key(k: &MapKeyValue) -> Option<Self> {
            match k {
                MapKeyValue::I32(n) => Some(*n),
                _ => None,
            }
        }
    }
    impl FromMapKey for i64 {
        fn from_map_key(k: &MapKeyValue) -> Option<Self> {
            match k {
                MapKeyValue::I64(n) => Some(*n),
                MapKeyValue::I32(n) => Some(i64::from(*n)),
                _ => None,
            }
        }
    }
    impl FromMapKey for u32 {
        fn from_map_key(k: &MapKeyValue) -> Option<Self> {
            match k {
                MapKeyValue::U32(n) => Some(*n),
                _ => None,
            }
        }
    }
    impl FromMapKey for u64 {
        fn from_map_key(k: &MapKeyValue) -> Option<Self> {
            match k {
                MapKeyValue::U64(n) => Some(*n),
                MapKeyValue::U32(n) => Some(u64::from(*n)),
                _ => None,
            }
        }
    }
    impl FromMapKey for bool {
        fn from_map_key(k: &MapKeyValue) -> Option<Self> {
            match k {
                MapKeyValue::Bool(b) => Some(*b),
                _ => None,
            }
        }
    }
    impl FromMapKey for ProtoString {
        fn from_map_key(k: &MapKeyValue) -> Option<Self> {
            match k {
                MapKeyValue::String(s) => Some(s.clone()),
                _ => None,
            }
        }
    }

    pub fn map_from<K, V>(src: Option<&std::collections::BTreeMap<MapKeyValue, Value>>) -> Map<K, V>
    where
        K: FromMapKey + MapKey,
        V: FromFieldValue + MapValue,
    {
        let mut m = Map::new();
        if let Some(src) = src {
            for (k, v) in src {
                if let (Some(k), Some(v)) = (K::from_map_key(k), V::from_field_value(v)) {
                    m.insert(k, v);
                }
            }
        }
        m
    }

    pub fn repeated_from<T: FromFieldValue>(src: Option<&[Value]>) -> Repeated<T> {
        let mut r = Repeated::new();
        if let Some(items) = src {
            for v in items {
                if let Some(t) = T::from_field_value(v) {
                    r.push(t);
                }
            }
        }
        r
    }

    pub fn map_string_i32(
        src: Option<&std::collections::BTreeMap<MapKeyValue, Value>>,
    ) -> Map<ProtoString, i32> {
        map_from(src)
    }

    /// Typed message wrapping a `DynamicMessage`. Used by plugin gencode and
    /// the TestAllTypes wrappers the conformance program drives.
    ///
    /// The five-argument form leaves the view's `Default` implementation to
    /// the caller. Append `default_view` to emit a shared default view instead.
    #[macro_export]
    macro_rules! impl_generated_message {
        ($Owned:ident, $View:ident, $Mut:ident, $full:expr_2021, $pool:expr_2021, default_view) => {
            $crate::impl_generated_message!($Owned, $View, $Mut, $full, $pool);
            impl ::core::default::Default for $View<'_> {
                fn default() -> Self {
                    static DEFAULT: $crate::rt::MemoCell<$Owned> = $crate::rt::MemoCell::new();
                    $View($crate::gen_support::default_instance(&DEFAULT))
                }
            }
        };
        ($Owned:ident, $View:ident, $Mut:ident, $full:expr_2021, $pool:expr_2021) => {
            #[derive(::core::clone::Clone, ::core::fmt::Debug, ::core::cmp::PartialEq)]
            pub struct $Owned {
                inner: $crate::DynamicMessage,
            }
            #[derive(::core::clone::Clone, ::core::marker::Copy, ::core::fmt::Debug)]
            pub struct $View<'msg>(pub &'msg $Owned);
            pub struct $Mut<'msg>(pub &'msg mut $Owned);
            impl ::core::ops::Deref for $View<'_> {
                type Target = $Owned;
                fn deref(&self) -> &Self::Target {
                    self.0
                }
            }
            impl ::core::ops::Deref for $Mut<'_> {
                type Target = $Owned;
                fn deref(&self) -> &Self::Target {
                    self.0
                }
            }
            impl ::core::ops::DerefMut for $Mut<'_> {
                fn deref_mut(&mut self) -> &mut Self::Target {
                    self.0
                }
            }

            impl $Owned {
                pub const FULL_NAME: &'static str = $full;
                pub fn new() -> Self {
                    <Self as ::core::default::Default>::default()
                }
                pub fn from_dynamic(inner: $crate::DynamicMessage) -> Self {
                    Self { inner }
                }
                pub fn as_dynamic(&self) -> &$crate::DynamicMessage {
                    &self.inner
                }
                pub fn as_dynamic_mut(&mut self) -> &mut $crate::DynamicMessage {
                    &mut self.inner
                }
                pub fn into_dynamic(self) -> $crate::DynamicMessage {
                    self.inner
                }
                pub fn to_json(
                    &self,
                ) -> ::core::result::Result<$crate::__alloc::string::String, $crate::SerializeError>
                {
                    self.inner.to_json()
                }
                pub fn from_json(json: &str) -> ::core::result::Result<Self, $crate::ParseError> {
                    Self::from_json_ignore(json, false)
                }
                pub fn from_json_ignore(
                    json: &str,
                    ignore_unknown: bool,
                ) -> ::core::result::Result<Self, $crate::ParseError> {
                    let pool = $pool;
                    let desc = pool.get_message($full).ok_or_else(|| {
                        $crate::ParseError::owned(format!("missing descriptor {}", $full))
                    })?;
                    ::core::result::Result::Ok(Self {
                        inner: $crate::DynamicMessage::from_json_with_pool(
                            desc,
                            ::core::option::Option::Some(pool),
                            json,
                            ignore_unknown,
                        )?,
                    })
                }
                pub fn to_text(
                    &self,
                ) -> ::core::result::Result<$crate::__alloc::string::String, $crate::SerializeError>
                {
                    self.inner.to_text()
                }
                pub fn to_text_with_unknown(
                    &self,
                ) -> ::core::result::Result<$crate::__alloc::string::String, $crate::SerializeError>
                {
                    self.inner.to_text_with_unknown()
                }
                pub fn from_text(text: &str) -> ::core::result::Result<Self, $crate::ParseError> {
                    let pool = $pool;
                    let desc = pool.get_message($full).ok_or_else(|| {
                        $crate::ParseError::owned(format!("missing descriptor {}", $full))
                    })?;
                    ::core::result::Result::Ok(Self {
                        inner: $crate::DynamicMessage::from_text_with_pool(
                            desc,
                            ::core::option::Option::Some(pool),
                            text,
                        )?,
                    })
                }
            }

            impl ::core::default::Default for $Owned {
                fn default() -> Self {
                    let pool = $pool;
                    let desc = pool
                        .get_message($full)
                        .unwrap_or_else(|| panic!("missing descriptor {}", $full));
                    let mut inner = $crate::DynamicMessage::new(desc);
                    inner.set_pool(pool);
                    Self { inner }
                }
            }

            impl $crate::__internal::SealedInternal for $Owned {}
            impl $crate::__internal::EntityType for $Owned {
                type Tag = $crate::__internal::entity_tag::MessageTag;
            }
            impl $crate::__internal::EntityType for $View<'_> {
                type Tag = $crate::__internal::entity_tag::ViewProxyTag;
            }
            impl $crate::__internal::EntityType for $Mut<'_> {
                type Tag = $crate::__internal::entity_tag::MutProxyTag;
            }
            impl $crate::IntoProxied<$Owned> for $View<'_> {
                fn into_proxied(self, _: $crate::__internal::Private) -> $Owned {
                    self.0.clone()
                }
            }
            impl $crate::IntoProxied<$Owned> for $Mut<'_> {
                fn into_proxied(self, _: $crate::__internal::Private) -> $Owned {
                    self.0.clone()
                }
            }
            impl $crate::MessageName for $Owned {
                const FULL_NAME: &'static str = $Owned::FULL_NAME;
            }
            impl $crate::Proxied for $Owned {
                type View<'msg> = $View<'msg>;
            }
            impl $crate::MutProxied for $Owned {
                type Mut<'msg> = $Mut<'msg>;
            }
            impl $crate::AsView for $Owned {
                type Proxied = Self;
                fn as_view(&self) -> $View<'_> {
                    $View(self)
                }
            }
            impl $crate::AsMut for $Owned {
                type MutProxied = Self;
                fn as_mut(&mut self) -> $Mut<'_> {
                    $Mut(self)
                }
            }
            impl $crate::__internal::SealedInternal for $View<'_> {}
            impl $crate::AsView for $View<'_> {
                type Proxied = $Owned;
                fn as_view(&self) -> $View<'_> {
                    *self
                }
            }
            impl<'msg> $crate::IntoView<'msg> for $View<'msg> {
                fn into_view<'s>(self) -> $View<'s>
                where
                    'msg: 's,
                {
                    $View(self.0)
                }
            }
            impl $crate::__internal::SealedInternal for $Mut<'_> {}
            impl $crate::AsView for $Mut<'_> {
                type Proxied = $Owned;
                fn as_view(&self) -> $View<'_> {
                    $View(self.0)
                }
            }
            impl $crate::AsMut for $Mut<'_> {
                type MutProxied = $Owned;
                fn as_mut(&mut self) -> $Mut<'_> {
                    $Mut(self.0)
                }
            }
            impl<'msg> $crate::IntoView<'msg> for $Mut<'msg> {
                fn into_view<'s>(self) -> $View<'s>
                where
                    'msg: 's,
                {
                    $View(self.0)
                }
            }
            impl<'msg> $crate::IntoMut<'msg> for $Mut<'msg> {
                fn into_mut<'s>(self) -> $Mut<'s>
                where
                    'msg: 's,
                {
                    $Mut(self.0)
                }
            }
            impl $crate::Serialize for $Owned {
                fn serialize(
                    &self,
                ) -> ::core::result::Result<$crate::__alloc::vec::Vec<u8>, $crate::SerializeError>
                {
                    $crate::Serialize::serialize(&self.inner)
                }
                fn serialized_len(&self) -> usize {
                    $crate::Serialize::serialized_len(&self.inner)
                }
                fn shared_bytes_len(&self) -> usize {
                    $crate::Serialize::shared_bytes_len(&self.inner)
                }
                fn encode(
                    &self,
                    out: &mut impl $crate::rt::WireOut,
                ) -> ::core::result::Result<(), $crate::SerializeError> {
                    $crate::Serialize::encode(&self.inner, out)
                }
            }
            impl $crate::Serialize for $View<'_> {
                fn serialize(
                    &self,
                ) -> ::core::result::Result<$crate::__alloc::vec::Vec<u8>, $crate::SerializeError>
                {
                    $crate::Serialize::serialize(self.0)
                }
                fn serialized_len(&self) -> usize {
                    $crate::Serialize::serialized_len(self.0)
                }
                fn shared_bytes_len(&self) -> usize {
                    $crate::Serialize::shared_bytes_len(self.0)
                }
                fn encode(
                    &self,
                    out: &mut impl $crate::rt::WireOut,
                ) -> ::core::result::Result<(), $crate::SerializeError> {
                    $crate::Serialize::encode(self.0, out)
                }
            }
            impl $crate::Serialize for $Mut<'_> {
                fn serialize(
                    &self,
                ) -> ::core::result::Result<$crate::__alloc::vec::Vec<u8>, $crate::SerializeError>
                {
                    $crate::Serialize::serialize(self.0)
                }
                fn serialized_len(&self) -> usize {
                    $crate::Serialize::serialized_len(self.0)
                }
                fn shared_bytes_len(&self) -> usize {
                    $crate::Serialize::shared_bytes_len(self.0)
                }
                fn encode(
                    &self,
                    out: &mut impl $crate::rt::WireOut,
                ) -> ::core::result::Result<(), $crate::SerializeError> {
                    $crate::Serialize::encode(self.0, out)
                }
            }
            impl $crate::Clear for $Owned {
                fn clear(&mut self) {
                    $crate::Clear::clear(&mut self.inner);
                }
            }
            impl $crate::Clear for $Mut<'_> {
                fn clear(&mut self) {
                    $crate::Clear::clear(&mut self.0.inner);
                }
            }
            impl $crate::ClearAndParse for $Owned {
                fn clear_and_parse(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::clear_and_parse(&mut self.inner, data)
                }
                fn clear_and_parse_dont_enforce_required(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::clear_and_parse_dont_enforce_required(
                        &mut self.inner,
                        data,
                    )
                }
                fn merge_from_bytes(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::merge_from_bytes(&mut self.inner, data)
                }
                fn merge_from_bytes_shared(
                    &mut self,
                    data: $crate::rt::Bytes,
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::merge_from_bytes_shared(&mut self.inner, data)
                }
                fn merge_from_bytes_dont_enforce_required(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::merge_from_bytes_dont_enforce_required(
                        &mut self.inner,
                        data,
                    )
                }
            }
            impl $crate::ClearAndParse for $Mut<'_> {
                fn clear_and_parse(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::clear_and_parse(self.0, data)
                }
                fn clear_and_parse_dont_enforce_required(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::clear_and_parse_dont_enforce_required(self.0, data)
                }
                fn merge_from_bytes(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::merge_from_bytes(self.0, data)
                }
                fn merge_from_bytes_shared(
                    &mut self,
                    data: $crate::rt::Bytes,
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::merge_from_bytes_shared(self.0, data)
                }
                fn merge_from_bytes_dont_enforce_required(
                    &mut self,
                    data: &[u8],
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    $crate::ClearAndParse::merge_from_bytes_dont_enforce_required(self.0, data)
                }
            }
            impl $crate::CopyFrom for $Owned {
                fn copy_from(&mut self, src: impl $crate::AsView<Proxied = Self>) {
                    self.inner = src.as_view().0.inner.clone();
                }
            }
            impl $crate::CopyFrom for $Mut<'_> {
                fn copy_from(&mut self, src: impl $crate::AsView<Proxied = $Owned>) {
                    self.0.inner = src.as_view().0.inner.clone();
                }
            }
            impl $crate::TakeFrom for $Owned {
                fn take_from(&mut self, mut src: impl $crate::AsMut<MutProxied = Self>) {
                    self.inner = ::core::mem::take(&mut src.as_mut().0.inner);
                }
            }
            impl $crate::TakeFrom for $Mut<'_> {
                fn take_from(&mut self, mut src: impl $crate::AsMut<MutProxied = $Owned>) {
                    self.0.inner = ::core::mem::take(&mut src.as_mut().0.inner);
                }
            }
            impl $crate::MergeFrom for $Owned {
                fn merge_from(&mut self, src: impl $crate::AsView<Proxied = Self>) {
                    $crate::MergeFrom::merge_from(&mut self.inner, src.as_view().0.inner.clone());
                }
            }
            impl $crate::MergeFrom for $Mut<'_> {
                fn merge_from(&mut self, src: impl $crate::AsView<Proxied = $Owned>) {
                    $crate::MergeFrom::merge_from(self.0, src);
                }
            }
            impl $crate::Message for $Owned {
                type MessageView<'msg> = $View<'msg>;
                type MessageMut<'msg> = $Mut<'msg>;
            }
            impl<'msg> $crate::MessageView<'msg> for $View<'msg> {
                type Message = $Owned;
            }
            impl<'msg> $crate::MessageMut<'msg> for $Mut<'msg> {
                type Message = $Owned;
            }
            impl ::core::fmt::Debug for $Mut<'_> {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    ::core::fmt::Debug::fmt(self.0, f)
                }
            }
            impl $crate::gen_support::IntoFieldValue for $Owned {
                fn into_field_value(self) -> $crate::Value {
                    $crate::Value::Message(self.inner)
                }
            }
            impl $crate::gen_support::FromFieldValue for $Owned {
                fn from_field_value(v: &$crate::Value) -> ::core::option::Option<Self> {
                    match v {
                        $crate::Value::Message(m) => {
                            ::core::option::Option::Some(Self::from_dynamic(m.clone()))
                        }
                        _ => ::core::option::Option::None,
                    }
                }
            }
        };
    }
}

#[cfg(feature = "reflect")]
pub use dynamic_support::*;

// A generated owned encode can append directly to its private vector.
// Keep caller-provided BufMut and shared sinks on their existing paths.
#[doc(hidden)]
pub struct OwnedOutput(crate::__alloc::vec::Vec<u8>);

impl crate::WireOut for OwnedOutput {
    #[inline]
    fn put_u8(&mut self, byte: u8) {
        self.0.push(byte);
    }

    #[inline]
    fn put_slice(&mut self, data: &[u8]) {
        // Generated sizes normally cover every append. Keep reallocation
        // out of that path, but still grow for a writer that underestimates.
        #[cold]
        #[inline(never)]
        fn grow(out: &mut crate::__alloc::vec::Vec<u8>, data: &[u8]) {
            out.extend_from_slice(data);
        }
        crate::copy_counts::note_emit(data.len());
        if data.len() <= self.0.capacity() - self.0.len() {
            self.0.extend_from_slice(data);
        } else {
            grow(&mut self.0, data);
        }
    }
}

// Keep allocation and writing out of the zero-size return path.
#[doc(hidden)]
pub fn serialize_nonempty(
    size: u64,
    write: impl FnOnce(&mut OwnedOutput),
) -> Result<crate::__alloc::vec::Vec<u8>, crate::SerializeError> {
    let len = crate::rt::check_size(size)?;
    let mut out = OwnedOutput(crate::__alloc::vec::Vec::with_capacity(len as usize));
    write(&mut out);
    crate::rt::check_size(out.0.len() as u64)?;
    Ok(out.0)
}

/// Equal encodings are equal messages. Maps keep insertion order, so two
/// equal maps can encode differently and need the field-wise comparison.
#[doc(hidden)]
pub fn message_eq<T: crate::Serialize + PartialEq>(a: &T, b: &T) -> bool {
    match (a.serialize(), b.serialize()) {
        (Ok(x), Ok(y)) => x == y || (x.len() == y.len() && a == b),
        _ => false,
    }
}

/// Trait impls for field-wise generated messages (`merge_bytes` / `write_to` / `compute_size`).
#[macro_export]
macro_rules! impl_typed_message {
    ($Owned:ident, $View:ident, $Mut:ident $(, $prevalidated:ident)? $(; $shared_len:ident)?
        $(=> $from:ident { $($field:ident: $present:expr,)+ })?
        $(@single($slot:ident, $tag:literal, $parse:path, $verify:literal))?
        $(~ $merge:ident)?) => {
        #[derive(::core::clone::Clone, ::core::marker::Copy)]
        pub struct $View<'msg>(pub &'msg $Owned);
        pub struct $Mut<'msg>(pub &'msg mut $Owned);
        impl ::core::fmt::Debug for $View<'_> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::core::fmt::Debug::fmt(self.0, f)
            }
        }
        impl ::core::fmt::Debug for $Mut<'_> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::core::fmt::Debug::fmt(&*self.0, f)
            }
        }
        impl ::core::ops::Deref for $View<'_> {
            type Target = $Owned;
            fn deref(&self) -> &Self::Target {
                self.0
            }
        }
        impl ::core::ops::Deref for $Mut<'_> {
            type Target = $Owned;
            fn deref(&self) -> &Self::Target {
                self.0
            }
        }
        impl ::core::ops::DerefMut for $Mut<'_> {
            fn deref_mut(&mut self) -> &mut Self::Target {
                self.0
            }
        }
        impl $Owned {
            /// Borrows this message as a view.
            pub fn as_view(&self) -> $View<'_> {
                $View(self)
            }
            /// Borrows this message mutably.
            pub fn as_mut(&mut self) -> $Mut<'_> {
                $Mut(self)
            }
        }
        impl<'msg> $View<'msg> {
            /// Returns this view.
            pub fn as_view(&self) -> $View<'msg> {
                *self
            }
            /// Copies the message.
            pub fn to_owned(&self) -> $Owned {
                ::core::clone::Clone::clone(self.0)
            }
        }
        impl $Mut<'_> {
            /// Borrows this message as a view.
            pub fn as_view(&self) -> $View<'_> {
                $View(self.0)
            }
            /// Reborrows this message mutably.
            pub fn as_mut(&mut self) -> $Mut<'_> {
                $Mut(self.0)
            }
            /// Copies the message.
            pub fn to_owned(&self) -> $Owned {
                ::core::clone::Clone::clone(&*self.0)
            }
        }
        impl $crate::__internal::SealedInternal for $Owned {}
        impl $crate::__internal::EntityType for $Owned {
            type Tag = $crate::__internal::entity_tag::MessageTag;
        }
        impl $crate::__internal::EntityType for $View<'_> {
            type Tag = $crate::__internal::entity_tag::ViewProxyTag;
        }
        impl $crate::__internal::EntityType for $Mut<'_> {
            type Tag = $crate::__internal::entity_tag::MutProxyTag;
        }
        impl ::core::cmp::PartialEq for $View<'_> {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }
        impl ::core::cmp::PartialEq<$Owned> for $View<'_> {
            fn eq(&self, other: &$Owned) -> bool {
                self.0 == other
            }
        }
        impl ::core::cmp::PartialEq<$View<'_>> for $Owned {
            fn eq(&self, other: &$View<'_>) -> bool {
                self == other.0
            }
        }
        impl $crate::IntoProxied<$Owned> for $View<'_> {
            fn into_proxied(self, _: $crate::__internal::Private) -> $Owned {
                ::core::clone::Clone::clone(self.0)
            }
        }
        impl $crate::IntoProxied<$Owned> for $Mut<'_> {
            fn into_proxied(self, _: $crate::__internal::Private) -> $Owned {
                ::core::clone::Clone::clone(&*self.0)
            }
        }
        impl $crate::__internal::MatcherEq for $Owned {
            fn matches(&self, other: &Self) -> bool {
                $crate::message_eq(self, other)
            }
        }
        impl $crate::__internal::MatcherEq for $View<'_> {
            fn matches(&self, other: &Self) -> bool {
                $crate::message_eq(self.0, other.0)
            }
        }
        impl $crate::__internal::MatcherEq for $Mut<'_> {
            fn matches(&self, other: &Self) -> bool {
                $crate::message_eq(&*self.0, &*other.0)
            }
        }
        impl $crate::MessageName for $Owned {
            const FULL_NAME: &'static str = $Owned::FULL_NAME;
        }
        impl $crate::Proxied for $Owned {
            type View<'msg> = $View<'msg>;
        }
        impl $crate::MutProxied for $Owned {
            type Mut<'msg> = $Mut<'msg>;
        }
        impl $crate::AsView for $Owned {
            type Proxied = Self;
            fn as_view(&self) -> $View<'_> {
                $View(self)
            }
        }
        impl ::core::default::Default for $View<'_> {
            fn default() -> Self {
                static DEFAULT: $crate::rt::MemoCell<$Owned> = $crate::rt::MemoCell::new();
                $View($crate::gen_support::default_instance(&DEFAULT))
            }
        }
        impl $crate::rt::MergeBytes for $Owned {
            #[inline]
            fn merge_inner(
                &mut self,
                wire: &$crate::rt::Wire,
                pos: &mut usize,
                depth: u32,
                enforce: bool,
                until: ::core::option::Option<u32>,
            ) -> ::core::result::Result<(), $crate::ParseError> {
                let data = wire.as_slice();
                let mut w = ::core::option::Option::Some(wire.clone());
                $Owned::merge_inner(self, data, &mut w, pos, depth, enforce, until)
            }
            $(
                fn merge_prevalidated(
                    &mut self,
                    wire: &$crate::rt::Wire,
                    pos: &mut usize,
                    depth: u32,
                    enforce: bool,
                    until: ::core::option::Option<u32>,
                ) -> ::core::result::Result<(), $crate::ParseError> {
                    let data = wire.as_slice();
                    // SAFETY: the generated parser fills its parent slot
                    // only when the slot is empty.
                    unsafe {
                        wire.lend(|w| {
                            $Owned::$prevalidated(self, data, w, pos, depth, enforce, until)
                        })
                    }
                }
            )?
        }
        impl $crate::AsMut for $Owned {
            type MutProxied = Self;
            fn as_mut(&mut self) -> $Mut<'_> {
                $Mut(self)
            }
        }
        impl $crate::__internal::SealedInternal for $View<'_> {}
        impl $crate::AsView for $View<'_> {
            type Proxied = $Owned;
            fn as_view(&self) -> $View<'_> {
                *self
            }
        }
        impl<'msg> $crate::IntoView<'msg> for $View<'msg> {
            fn into_view<'s>(self) -> $View<'s>
            where
                'msg: 's,
            {
                $View(self.0)
            }
        }
        impl $crate::__internal::SealedInternal for $Mut<'_> {}
        impl $crate::AsView for $Mut<'_> {
            type Proxied = $Owned;
            fn as_view(&self) -> $View<'_> {
                $View(self.0)
            }
        }
        impl $crate::AsMut for $Mut<'_> {
            type MutProxied = $Owned;
            fn as_mut(&mut self) -> $Mut<'_> {
                $Mut(self.0)
            }
        }
        impl<'msg> $crate::IntoView<'msg> for $Mut<'msg> {
            fn into_view<'s>(self) -> $View<'s>
            where
                'msg: 's,
            {
                $View(self.0)
            }
        }
        impl<'msg> $crate::IntoMut<'msg> for $Mut<'msg> {
            fn into_mut<'s>(self) -> $Mut<'s>
            where
                'msg: 's,
            {
                $Mut(self.0)
            }
        }
        impl $crate::Serialize for $Owned {
            const ENCODE_APPEND_ONLY: bool = true;

            fn __message_eq(&self, other: &Self) -> bool {
                $crate::gen_support::message_eq(self, other)
            }

            #[inline]
            fn serialize(&self) -> ::core::result::Result<$crate::__alloc::vec::Vec<u8>, $crate::SerializeError> {
                let size = self.compute_size();
                if size == 0 {
                    return ::core::result::Result::Ok($crate::__alloc::vec::Vec::new());
                }
                $crate::gen_support::serialize_nonempty(size, |out| self.write_to(out))
            }
            fn serialized_len(&self) -> usize {
                self.compute_size() as usize
            }
            $(
                #[inline]
                fn shared_bytes_len(&self) -> usize {
                    $Owned::$shared_len(self)
                }
            )?
            #[inline(always)]
            fn encode(
                &self,
                out: &mut impl $crate::rt::WireOut,
            ) -> ::core::result::Result<(), $crate::SerializeError> {
                $crate::rt::check_size(self.compute_size())?;
                self.write_to(out);
                ::core::result::Result::Ok(())
            }
        }
        impl $crate::Serialize for $View<'_> {
            const ENCODE_APPEND_ONLY: bool = <$Owned as $crate::Serialize>::ENCODE_APPEND_ONLY;

            fn __message_eq(&self, other: &Self) -> bool {
                $crate::gen_support::message_eq::<$Owned>(self.0, other.0)
            }

            fn serialize(&self) -> ::core::result::Result<$crate::__alloc::vec::Vec<u8>, $crate::SerializeError> {
                $crate::Serialize::serialize(self.0)
            }
            fn serialized_len(&self) -> usize {
                $crate::Serialize::serialized_len(self.0)
            }
            #[inline]
            fn shared_bytes_len(&self) -> usize {
                $crate::Serialize::shared_bytes_len(self.0)
            }
            fn encode(
                &self,
                out: &mut impl $crate::rt::WireOut,
            ) -> ::core::result::Result<(), $crate::SerializeError> {
                $crate::Serialize::encode(self.0, out)
            }
        }
        impl $crate::Serialize for $Mut<'_> {
            const ENCODE_APPEND_ONLY: bool = <$Owned as $crate::Serialize>::ENCODE_APPEND_ONLY;

            fn __message_eq(&self, other: &Self) -> bool {
                $crate::gen_support::message_eq::<$Owned>(self.0, other.0)
            }

            fn serialize(&self) -> ::core::result::Result<$crate::__alloc::vec::Vec<u8>, $crate::SerializeError> {
                $crate::Serialize::serialize(self.0)
            }
            fn serialized_len(&self) -> usize {
                $crate::Serialize::serialized_len(self.0)
            }
            #[inline]
            fn shared_bytes_len(&self) -> usize {
                $crate::Serialize::shared_bytes_len(self.0)
            }
            fn encode(
                &self,
                out: &mut impl $crate::rt::WireOut,
            ) -> ::core::result::Result<(), $crate::SerializeError> {
                $crate::Serialize::encode(self.0, out)
            }
        }
        impl $crate::Clear for $Owned {
            fn clear(&mut self) {
                *self = <Self as ::core::default::Default>::default();
            }
        }
        impl $crate::Clear for $Mut<'_> {
            fn clear(&mut self) {
                *self.0 = <$Owned as ::core::default::Default>::default();
            }
        }
        impl $crate::ClearAndParse for $Owned {
            const EMPTY_PARSE_OK: bool = $Owned::EMPTY_PARSE_OK;
            $(
                // A complete, one-field message can be constructed in place.
                // Duplicate tags, other wire forms and unknowns use normal merge.
                #[inline(always)]
                fn __parse_fresh(data: &[u8]) -> ::core::result::Result<Self, $crate::ParseError> {
                    if let [$tag, len, body @ ..] = data {
                        if *len < 128 && usize::from(*len) == body.len() {
                            if $verify && !body.is_ascii() {
                                $crate::rt::require_utf8(body)?;
                            }
                            let value = Self {
                                $slot: $parse(body),
                                unknown: ::core::default::Default::default(),
                                cached_size: ::core::default::Default::default(),
                            };
                            if !body.is_empty() {
                                value.cached_size.set(data.len() as u64);
                            }
                            return ::core::result::Result::Ok(value);
                        }
                    }
                    let mut value = Self::new();
                    value.merge_bytes(data, 0)?;
                    ::core::result::Result::Ok(value)
                }
            )?

            fn clear_and_parse(&mut self, data: &[u8]) -> ::core::result::Result<(), $crate::ParseError> {
                $crate::Clear::clear(self);
                self.merge_bytes(data, 0)
            }
            fn clear_and_parse_dont_enforce_required(
                &mut self,
                data: &[u8],
            ) -> ::core::result::Result<(), $crate::ParseError> {
                $crate::Clear::clear(self);
                self.merge_bytes_dont_enforce(data, 0)
            }
            #[inline(always)]
            fn merge_from_bytes(&mut self, data: &[u8]) -> ::core::result::Result<(), $crate::ParseError> {
                if data.is_empty() {
                    return self.check_required();
                }
                self.merge_bytes(data, 0)
            }
            #[inline]
            fn merge_from_bytes_shared(
                &mut self,
                data: $crate::rt::Bytes,
            ) -> ::core::result::Result<(), $crate::ParseError> {
                if data.is_empty() {
                    return self.check_required();
                }
                // Preserve shared backing; generated fields apply their
                // selected or default byte-ownership policy.
                let wire = $crate::rt::Wire::from_bytes(data);
                let mut pos = 0;
                $crate::rt::MergeBytes::merge_inner(self, &wire, &mut pos, 0, true, ::core::option::Option::None)
            }
            fn merge_from_bytes_dont_enforce_required(
                &mut self,
                data: &[u8],
            ) -> ::core::result::Result<(), $crate::ParseError> {
                if data.is_empty() {
                    return ::core::result::Result::Ok(());
                }
                self.merge_bytes_dont_enforce(data, 0)
            }
        }
        impl $crate::ClearAndParse for $Mut<'_> {
            fn clear_and_parse(&mut self, data: &[u8]) -> ::core::result::Result<(), $crate::ParseError> {
                $crate::ClearAndParse::clear_and_parse(self.0, data)
            }
            fn clear_and_parse_dont_enforce_required(
                &mut self,
                data: &[u8],
            ) -> ::core::result::Result<(), $crate::ParseError> {
                $crate::ClearAndParse::clear_and_parse_dont_enforce_required(self.0, data)
            }
            fn merge_from_bytes(&mut self, data: &[u8]) -> ::core::result::Result<(), $crate::ParseError> {
                $crate::ClearAndParse::merge_from_bytes(self.0, data)
            }
            fn merge_from_bytes_shared(
                &mut self,
                data: $crate::rt::Bytes,
            ) -> ::core::result::Result<(), $crate::ParseError> {
                $crate::ClearAndParse::merge_from_bytes_shared(self.0, data)
            }
            fn merge_from_bytes_dont_enforce_required(
                &mut self,
                data: &[u8],
            ) -> ::core::result::Result<(), $crate::ParseError> {
                $crate::ClearAndParse::merge_from_bytes_dont_enforce_required(self.0, data)
            }
        }
        impl $crate::CopyFrom for $Owned {
            fn copy_from(&mut self, src: impl $crate::AsView<Proxied = Self>) {
                *self = ::core::clone::Clone::clone(src.as_view().0);
            }
        }
        impl $crate::CopyFrom for $Mut<'_> {
            fn copy_from(&mut self, src: impl $crate::AsView<Proxied = $Owned>) {
                *self.0 = ::core::clone::Clone::clone(src.as_view().0);
            }
        }
        impl $crate::TakeFrom for $Owned {
            fn take_from(&mut self, mut src: impl $crate::AsMut<MutProxied = Self>) {
                *self = ::core::mem::take(src.as_mut().0);
            }
        }
        impl $crate::TakeFrom for $Mut<'_> {
            fn take_from(&mut self, mut src: impl $crate::AsMut<MutProxied = $Owned>) {
                *self.0 = ::core::mem::take(src.as_mut().0);
            }
        }
        impl $crate::MergeFrom for $Owned {
            fn merge_from(&mut self, src: impl $crate::AsView<Proxied = Self>) {
                let source = src.as_view().0;
                $(
                    return self.$merge(source);
                )?
                // Bindings generated before pbrs 0.3 merge through the wire.
                #[allow(
                    unreachable_code,
                    reason = "current bindings return from their merge method"
                )]
                {
                $(
                    // Keep the wire merge for unknown fields, including tags
                    // whose numbers also occur in the destination schema.
                    if source.unknown.fields.is_empty() {
                        let $from = source;
                        self.cached_size.dirty();
                        $(if $present { self.$field = $from.$field; })+
                        return;
                    }
                )?
                // A copy is cheaper than the wire round trip and, unlike it,
                // keeps trees nested deeper than the parse limit.
                if self.compute_size() == 0 {
                    *self = ::core::clone::Clone::clone(source);
                    return;
                }
                let b = $crate::Serialize::serialize(source).unwrap_or_default();
                let _ = self.merge_bytes(&b, 0);
                }
            }
        }
        impl $crate::MergeFrom for $Mut<'_> {
            fn merge_from(&mut self, src: impl $crate::AsView<Proxied = $Owned>) {
                $crate::MergeFrom::merge_from(self.0, src);
            }
        }
        impl $crate::Message for $Owned {
            type MessageView<'msg> = $View<'msg>;
            type MessageMut<'msg> = $Mut<'msg>;
        }
        impl<'msg> $crate::MessageView<'msg> for $View<'msg> {
            type Message = $Owned;
        }
        impl<'msg> $crate::MessageMut<'msg> for $Mut<'msg> {
            type Message = $Owned;
        }
    };
}
