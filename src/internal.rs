//! Encapsulation break for generated/typed messages. Not for application code.

use core::fmt::Debug;

pub(crate) type RepeatedSliceCopy<T> = fn(&mut alloc::vec::Vec<T>, &[T]);

pub trait SealedInternal: Sized {
    // Only types whose view-to-owned conversion is the identity can opt in.
    // Keeping this on the internal trait lets generated types use the default.
    const COPY_REPEATED_SLICE: Option<RepeatedSliceCopy<Self>> = None;
}

#[derive(Clone, Copy, Debug)]
pub struct Private;

pub trait EntityType {
    type Tag;
}

pub mod entity_tag {
    pub struct MessageTag;
    pub struct EnumTag;
    pub struct PrimitiveTag;
    pub struct ViewProxyTag;
    pub struct MutProxyTag;
    pub struct RepeatedTag;
}

impl EntityType for f32 {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for f64 {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for i32 {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for u32 {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for i64 {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for u64 {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for bool {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for crate::string::ProtoBytes {
    type Tag = entity_tag::PrimitiveTag;
}
impl EntityType for crate::string::ProtoString {
    type Tag = entity_tag::PrimitiveTag;
}

/// `proto!` builds repeated message literals in place. This names their type.
pub fn get_repeated_default_value<T: Default>(_: Private, _: crate::RepeatedView<'_, T>) -> T {
    T::default()
}

/// Like [`get_repeated_default_value`], for map values.
pub fn get_map_default_value<K: crate::MapKey, V: crate::MapValue + Default>(
    _: Private,
    _: crate::MapView<'_, K, V>,
) -> V {
    V::default()
}

pub trait MatcherEq: SealedInternal + Debug {
    fn matches(&self, o: &Self) -> bool;
}

/// Official rust_out emits `unsafe impl ::protobuf::__internal::Enum`.
///
/// # Safety
/// Implement only for generated protobuf enums. `is_known` must match the
/// schema; closed enums must reject unnamed values.
pub unsafe trait Enum: Into<i32> + Copy + SealedInternal + 'static {
    const NAME: &'static str;
    fn is_known(value: i32) -> bool;
}

/// Official rust_out calls this with `"4.35.1-release"`. This kernel is not
/// crates.io `protobuf` 4.x; accept any gencode version.
pub const fn assert_compatible_gencode_version(_gencode_version: &'static str) {}

pub(crate) const MAX_MESSAGE_BYTES: u64 = (1 << 31) - 1;
