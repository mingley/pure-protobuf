//! Google's `ExtensionId`: typed access to a field declared outside its message.

use crate::extension::ExtensionHost;
use crate::internal::entity_tag::{EnumTag, MessageTag, PrimitiveTag};
use crate::internal::{EntityType, Private};
use crate::rt::MemoCell;
use crate::wire::{self, UnknownField, UnknownFields};
use crate::{
    AsMut, AsView, Enum, IntoMut, IntoProxied, IntoView, Message, Mut, MutProxied, ProtoBytes,
    ProtoStr, ProtoString, Proxied, Repeated, RepeatedView, View,
};
#[cfg(not(pbrs_std))]
use alloc::{borrow::Cow, boxed::Box, vec::Vec};
use core::any::Any;
#[cfg(pbrs_std)]
use std::borrow::Cow;

/// How an extension is written on the wire.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtensionKind {
    /// `bool`, `enum`, `int32`, `int64`, `uint32` and `uint64`.
    Varint,
    /// `sint32` and `sint64`.
    ZigZag,
    /// `fixed32`, `sfixed32` and `float`.
    Fixed32,
    /// `fixed64`, `sfixed64` and `double`.
    Fixed64,
    /// `bytes`, and `string` without UTF-8 validation.
    Bytes,
    /// A `string` that must be UTF-8.
    Utf8,
    /// A length-prefixed message.
    Message,
    /// A delimited message.
    Group,
}

/// The part of an identifier that doesn't depend on Rust types.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct ExtensionSpec {
    number: u32,
    full_name: &'static str,
    kind: ExtensionKind,
    packed: bool,
}

impl ExtensionSpec {
    #[must_use]
    pub const fn new(number: u32, full_name: &'static str, kind: ExtensionKind) -> Self {
        Self {
            number,
            full_name,
            kind,
            packed: false,
        }
    }

    /// Write a repeated field as one length-prefixed run.
    #[must_use]
    pub const fn packed(mut self) -> Self {
        self.packed = true;
        self
    }

    /// The value of a varint or fixed-width record.
    fn bits(&self, field: &UnknownField) -> Option<u64> {
        use ExtensionKind as Kind;
        match (self.kind, field) {
            (Kind::Varint | Kind::ZigZag, UnknownField::Varint { number, value })
            | (Kind::Fixed64, UnknownField::Fixed64 { number, value })
                if *number == self.number =>
            {
                Some(*value)
            }
            (Kind::Fixed32, UnknownField::Fixed32 { number, value }) if *number == self.number => {
                Some(u64::from(*value))
            }
            _ => None,
        }
    }

    fn record(&self, value: u64) -> UnknownField {
        let number = self.number;
        match self.kind {
            ExtensionKind::Fixed32 => UnknownField::Fixed32 {
                number,
                value: value as u32,
            },
            ExtensionKind::Fixed64 => UnknownField::Fixed64 { number, value },
            _ => UnknownField::Varint { number, value },
        }
    }

    fn payload<'a>(&self, field: &'a UnknownField) -> Option<&'a [u8]> {
        match field {
            UnknownField::LengthDelimited { number, value } if *number == self.number => {
                Some(value)
            }
            _ => None,
        }
    }

    fn write_bits(&self, value: u64, out: &mut Vec<u8>) {
        match self.kind {
            ExtensionKind::Fixed32 => out.extend_from_slice(&(value as u32).to_le_bytes()),
            ExtensionKind::Fixed64 => out.extend_from_slice(&value.to_le_bytes()),
            _ => wire::encode_varint(out, value),
        }
    }

    /// Visit each number of a repeated field in one record. Returns false for
    /// a record that isn't a well-formed value of this field.
    fn each_bits(&self, field: &UnknownField, mut visit: impl FnMut(u64)) -> bool {
        if let Some(value) = self.bits(field) {
            visit(value);
            return true;
        }
        let Some(run) = self.payload(field) else {
            return false;
        };
        let read = |pos: &mut usize| match self.kind {
            ExtensionKind::Fixed32 => wire::read_fixed32(run, pos).map(u64::from),
            ExtensionKind::Fixed64 => wire::read_fixed64(run, pos),
            _ => wire::decode_varint(run, pos),
        };
        // Check the whole run first, so a truncated one adds no values.
        let mut pos = 0;
        while pos < run.len() {
            if read(&mut pos).is_err() {
                return false;
            }
        }
        pos = 0;
        while pos < run.len() {
            let Ok(value) = read(&mut pos) else {
                return false;
            };
            visit(value);
        }
        true
    }

    fn write_tag(&self, out: &mut Vec<u8>) {
        let wire_type = match self.kind {
            ExtensionKind::Varint | ExtensionKind::ZigZag => wire::WIRE_VARINT,
            ExtensionKind::Fixed32 => wire::WIRE_I32,
            ExtensionKind::Fixed64 => wire::WIRE_I64,
            ExtensionKind::Group => wire::WIRE_SGROUP,
            _ => wire::WIRE_LEN,
        };
        wire::encode_tag(out, self.number, wire_type);
    }

    fn text<'a>(&self, field: &'a UnknownField) -> Option<&'a [u8]> {
        self.payload(field)
            .filter(|bytes| self.kind != ExtensionKind::Utf8 || core::str::from_utf8(bytes).is_ok())
    }

    /// Payload of a message record, without its tag or length.
    fn message<'a>(&self, field: &'a UnknownField) -> Option<Cow<'a, [u8]>> {
        match (self.kind, field) {
            (ExtensionKind::Group, UnknownField::Group { number, fields })
                if *number == self.number =>
            {
                let mut bytes = Vec::new();
                fields.encode(&mut bytes);
                Some(Cow::Owned(bytes))
            }
            (ExtensionKind::Message, _) => self.payload(field).map(Cow::Borrowed),
            _ => None,
        }
    }
}

/// An extension value that was set or edited, in place of its wire records.
pub(crate) trait EditedValue: Any + Send + Sync {
    /// The complete field, tags included.
    fn bytes(&self) -> &[u8];
    fn clone_box(&self) -> Box<dyn EditedValue>;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

struct Edited<T> {
    value: T,
    spec: ExtensionSpec,
    write: fn(&ExtensionSpec, &T, &mut Vec<u8>),
    bytes: MemoCell<Vec<u8>>,
}

impl<T: Clone + Send + Sync + 'static> EditedValue for Edited<T> {
    fn bytes(&self) -> &[u8] {
        self.bytes.get_or_init(|| {
            let mut out = Vec::new();
            (self.write)(&self.spec, &self.value, &mut out);
            out
        })
    }

    fn clone_box(&self) -> Box<dyn EditedValue> {
        Box::new(Self {
            value: self.value.clone(),
            spec: self.spec,
            write: self.write,
            bytes: MemoCell::new(),
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Holder that keeps [`UnknownField`] free of the value's type.
#[doc(hidden)]
pub struct EditedExtension(Box<dyn EditedValue>);

// Messages are plain data, and so are the edited ones held here.
impl core::panic::UnwindSafe for EditedExtension {}
impl core::panic::RefUnwindSafe for EditedExtension {}

impl EditedExtension {
    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }

    /// The equivalent wire records.
    pub(crate) fn records(&self) -> Vec<UnknownField> {
        let bytes = self.bytes();
        let mut records = Vec::new();
        let mut pos = 0;
        while pos < bytes.len() {
            let Ok(record) = wire::decode_tag(bytes, &mut pos).and_then(|(number, wire_type)| {
                wire::capture_unknown(bytes, &mut pos, number, wire_type)
            }) else {
                break;
            };
            records.push(record);
        }
        records
    }
}

impl Clone for EditedExtension {
    fn clone(&self) -> Self {
        Self(self.0.clone_box())
    }
}

impl core::fmt::Debug for EditedExtension {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.records().fmt(f)
    }
}

/// The edited value, when it is this field's only record.
fn sole_edit<'a, T: 'static>(
    fields: &'a UnknownFields,
    spec: &ExtensionSpec,
) -> Option<&'a Edited<T>> {
    let mut records = fields.fields.iter().filter(|f| f.number() == spec.number);
    match (records.next(), records.next()) {
        (Some(UnknownField::Edited { value, .. }), None) => value.0.as_any().downcast_ref(),
        _ => None,
    }
}

/// A field value that is decoded from all of its records.
#[doc(hidden)]
pub trait Merged: Default + Clone + Send + Sync + 'static {
    /// Apply one record. Returns false when it isn't part of this field.
    /// Values that the field can't hold go to `rejected`.
    fn merge(
        &mut self,
        spec: &ExtensionSpec,
        field: &UnknownField,
        rejected: &mut Vec<UnknownField>,
    ) -> bool;
    fn write(spec: &ExtensionSpec, value: &Self, out: &mut Vec<u8>);
}

fn merge_all<T: Merged>(
    spec: &ExtensionSpec,
    fields: &UnknownFields,
    rejected: &mut Vec<UnknownField>,
) -> T {
    let mut value = T::default();
    for field in fields.fields.iter().filter(|f| f.number() == spec.number) {
        if let UnknownField::Edited { value: edited, .. } = field {
            for record in edited.records() {
                value.merge(spec, &record, rejected);
            }
        } else {
            value.merge(spec, field, rejected);
        }
    }
    value
}

/// Decode a field once and keep the result until the records change.
fn merged<'m, T: Merged>(fields: &'m UnknownFields, spec: &ExtensionSpec) -> Option<&'m T> {
    if !fields.fields.iter().any(|f| f.number() == spec.number) {
        return None;
    }
    if let Some(edited) = sole_edit::<T>(fields, spec) {
        return Some(&edited.value);
    }
    fields
        .fields
        .decoded(spec.number, || merge_all(spec, fields, &mut Vec::new()))
}

fn store<T: Merged>(fields: &mut UnknownFields, spec: &ExtensionSpec, value: T) {
    fields.fields.push(UnknownField::Edited {
        number: spec.number,
        value: EditedExtension(Box::new(Edited {
            value,
            spec: *spec,
            write: T::write,
            bytes: MemoCell::new(),
        })),
    });
}

/// Replace the field's records by one value that can be edited in place.
fn edit<'m, T: Merged>(fields: &'m mut UnknownFields, spec: &ExtensionSpec) -> &'m mut T {
    if sole_edit::<T>(fields, spec).is_none() {
        let mut kept = Vec::new();
        let value = merge_all::<T>(spec, fields, &mut kept);
        remove::<T>(fields, spec);
        fields.fields.extend(kept);
        store(fields, spec, value);
    }
    let edited = fields
        .fields
        .iter_mut()
        .rev()
        .find_map(|field| match field {
            UnknownField::Edited { number, value } if *number == spec.number => {
                value.0.as_any_mut().downcast_mut::<Edited<T>>()
            }
            _ => None,
        });
    #[allow(
        clippy::unreachable,
        reason = "the record is either found above or was just stored with this type"
    )]
    let Some(edited) = edited else {
        unreachable!("the extension has an edited value")
    };
    edited.bytes = MemoCell::new();
    &mut edited.value
}

fn remove<T: Merged>(fields: &mut UnknownFields, spec: &ExtensionSpec) {
    fields.fields.retain(|field| {
        field.number() != spec.number
            || !(matches!(field, UnknownField::Edited { .. })
                || T::default().merge(spec, field, &mut Vec::new()))
    });
}

/// Scalar, string and bytes types.
#[doc(hidden)]
pub trait ExtensionPrimitive: Proxied {
    fn read<'m>(spec: &ExtensionSpec, field: &'m UnknownField) -> Option<View<'m, Self>>;
    fn default_view<'m>(default: &View<'static, Self>) -> View<'m, Self>;
    fn record(spec: &ExtensionSpec, value: &Self) -> UnknownField;
    fn each(spec: &ExtensionSpec, field: &UnknownField, visit: &mut dyn FnMut(Self)) -> bool;
    fn write_value(spec: &ExtensionSpec, value: &Self, out: &mut Vec<u8>);
}

macro_rules! scalar_extension {
    ($($ty:ty: $kind:ident, $value:ident, $read:expr, $write:expr;)*) => {$(
        impl ExtensionPrimitive for $ty {
            fn read(spec: &ExtensionSpec, field: &UnknownField) -> Option<Self> {
                let ($kind, $value) = (spec.kind, spec.bits(field)?);
                let _ = $kind;
                Some($read)
            }
            fn default_view<'m>(default: &Self) -> View<'m, Self> {
                *default
            }
            fn record(spec: &ExtensionSpec, value: &Self) -> UnknownField {
                let ($kind, $value) = (spec.kind, *value);
                let _ = $kind;
                spec.record($write)
            }
            fn each(spec: &ExtensionSpec, field: &UnknownField, visit: &mut dyn FnMut(Self)) -> bool {
                let $kind = spec.kind;
                let _ = $kind;
                spec.each_bits(field, |$value| visit($read))
            }
            fn write_value(spec: &ExtensionSpec, value: &Self, out: &mut Vec<u8>) {
                let ($kind, $value) = (spec.kind, *value);
                let _ = $kind;
                spec.write_bits($write, out);
            }
        }
    )*};
}

// Varints sign-extend to 64 bits. Fixed values keep their bit pattern.
scalar_extension! {
    i32: kind, v,
        if kind == ExtensionKind::ZigZag { wire::decode_zigzag32(v) } else { v as i32 },
        if kind == ExtensionKind::ZigZag { wire::encode_zigzag32(v) } else { v as u64 };
    i64: kind, v,
        if kind == ExtensionKind::ZigZag { wire::decode_zigzag64(v) } else { v as i64 },
        if kind == ExtensionKind::ZigZag { wire::encode_zigzag64(v) } else { v as u64 };
    u32: kind, v, v as u32, u64::from(v);
    u64: kind, v, v, v;
    bool: kind, v, v != 0, u64::from(v);
    f32: kind, v, f32::from_bits(v as u32), u64::from(v.to_bits());
    f64: kind, v, f64::from_bits(v), v.to_bits();
}

macro_rules! text_extension {
    ($ty:ty, $view:ty, $read:expr, $own:expr) => {
        impl ExtensionPrimitive for $ty {
            fn read<'m>(spec: &ExtensionSpec, field: &'m UnknownField) -> Option<&'m $view> {
                spec.text(field).map($read)
            }
            fn default_view<'m>(default: &&'static $view) -> &'m $view {
                default
            }
            fn record(spec: &ExtensionSpec, value: &Self) -> UnknownField {
                UnknownField::LengthDelimited {
                    number: spec.number,
                    value: value.as_bytes().to_vec(),
                }
            }
            fn each(
                spec: &ExtensionSpec,
                field: &UnknownField,
                visit: &mut dyn FnMut(Self),
            ) -> bool {
                spec.text(field).map($own).map(visit).is_some()
            }
            fn write_value(_: &ExtensionSpec, value: &Self, out: &mut Vec<u8>) {
                let bytes = value.as_bytes();
                wire::encode_varint(out, bytes.len() as u64);
                out.extend_from_slice(bytes);
            }
        }
    };
}

text_extension!(
    ProtoString,
    ProtoStr,
    ProtoStr::from_utf8_unchecked,
    ProtoString::from_utf8_unchecked
);
text_extension!(ProtoBytes, [u8], |bytes| bytes, ProtoBytes::from_bytes);

/// Extension storage for one value type, selected by its entity tag.
#[doc(hidden)]
pub trait ExtensionCodec<T: Proxied> {
    fn has(spec: &ExtensionSpec, fields: &UnknownFields) -> bool;
    fn get<'m>(
        spec: &ExtensionSpec,
        fields: &'m UnknownFields,
        default: Option<&View<'static, T>>,
    ) -> View<'m, T>;
    fn set(spec: &ExtensionSpec, fields: &mut UnknownFields, value: T);
    fn clear(spec: &ExtensionSpec, fields: &mut UnknownFields);
    /// Visit the elements that one record adds to a repeated field.
    fn each(
        spec: &ExtensionSpec,
        field: &UnknownField,
        rejected: &mut Vec<UnknownField>,
        visit: &mut dyn FnMut(T),
    ) -> bool;
    /// Write one element without its tag.
    fn write_value(spec: &ExtensionSpec, value: &T, out: &mut Vec<u8>);
}

#[allow(
    clippy::unreachable,
    reason = "generated identifiers for these types always carry a default"
)]
fn required_default<V>(default: Option<&V>) -> &V {
    let Some(default) = default else {
        unreachable!("the extension has a default value")
    };
    default
}

impl<T: ExtensionPrimitive> ExtensionCodec<T> for PrimitiveTag {
    fn has(spec: &ExtensionSpec, fields: &UnknownFields) -> bool {
        fields.fields.iter().any(|f| T::read(spec, f).is_some())
    }

    fn get<'m>(
        spec: &ExtensionSpec,
        fields: &'m UnknownFields,
        default: Option<&View<'static, T>>,
    ) -> View<'m, T> {
        let stored = fields.fields.iter().rev().find_map(|f| T::read(spec, f));
        stored.unwrap_or_else(|| T::default_view(required_default(default)))
    }

    fn set(spec: &ExtensionSpec, fields: &mut UnknownFields, value: T) {
        let record = T::record(spec, &value);
        <Self as ExtensionCodec<T>>::clear(spec, fields);
        fields.fields.push(record);
    }

    fn clear(spec: &ExtensionSpec, fields: &mut UnknownFields) {
        fields.fields.retain(|f| T::read(spec, f).is_none());
    }

    fn each(
        spec: &ExtensionSpec,
        field: &UnknownField,
        _: &mut Vec<UnknownField>,
        visit: &mut dyn FnMut(T),
    ) -> bool {
        T::each(spec, field, visit)
    }

    fn write_value(spec: &ExtensionSpec, value: &T, out: &mut Vec<u8>) {
        T::write_value(spec, value, out);
    }
}

// A closed enum leaves undeclared numbers among the unknown fields.
impl<E: Enum> ExtensionCodec<E> for EnumTag {
    fn has(spec: &ExtensionSpec, fields: &UnknownFields) -> bool {
        fields.fields.iter().any(|f| known::<E>(spec, f).is_some())
    }

    fn get<'m>(
        spec: &ExtensionSpec,
        fields: &'m UnknownFields,
        default: Option<&View<'static, E>>,
    ) -> View<'m, E> {
        let stored = fields.fields.iter().rev().find_map(|f| known(spec, f));
        stored.unwrap_or_else(|| *required_default(default))
    }

    fn set(spec: &ExtensionSpec, fields: &mut UnknownFields, value: E) {
        <Self as ExtensionCodec<E>>::clear(spec, fields);
        fields.fields.push(spec.record(number(value)));
    }

    fn clear(spec: &ExtensionSpec, fields: &mut UnknownFields) {
        fields.fields.retain(|f| known::<E>(spec, f).is_none());
    }

    fn each(
        spec: &ExtensionSpec,
        field: &UnknownField,
        rejected: &mut Vec<UnknownField>,
        visit: &mut dyn FnMut(E),
    ) -> bool {
        spec.each_bits(field, |value| match E::try_from(value as i32) {
            Ok(value) => visit(value),
            Err(_) => rejected.push(spec.record(value)),
        })
    }

    fn write_value(spec: &ExtensionSpec, value: &E, out: &mut Vec<u8>) {
        spec.write_bits(number(*value), out);
    }
}

fn known<E: Enum>(spec: &ExtensionSpec, field: &UnknownField) -> Option<E> {
    E::try_from(spec.bits(field)? as i32).ok()
}

fn number<E: Enum>(value: E) -> u64 {
    let value: i32 = value.into();
    value as u64
}

/// A message value. `Merged` can't be implemented for every message and for
/// `Repeated`, so this wrapper keeps the two apart.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct Single<M>(M);

impl<M: Message> Merged for Single<M> {
    fn merge(
        &mut self,
        spec: &ExtensionSpec,
        field: &UnknownField,
        _: &mut Vec<UnknownField>,
    ) -> bool {
        let Some(bytes) = spec.message(field) else {
            return false;
        };
        let Ok(part) = M::parse_dont_enforce_required(&bytes) else {
            return false;
        };
        self.0.merge_from(part);
        true
    }

    fn write(spec: &ExtensionSpec, value: &Self, out: &mut Vec<u8>) {
        spec.write_tag(out);
        MessageTag::write_value(spec, &value.0, out);
    }
}

impl<M: Message> ExtensionCodec<M> for MessageTag {
    fn has(spec: &ExtensionSpec, fields: &UnknownFields) -> bool {
        fields.fields.iter().any(|field| match field {
            UnknownField::Edited { number, .. } => *number == spec.number,
            UnknownField::Group { number, .. } => {
                spec.kind == ExtensionKind::Group && *number == spec.number
            }
            _ => spec.kind == ExtensionKind::Message && spec.payload(field).is_some(),
        })
    }

    fn get<'m>(
        spec: &ExtensionSpec,
        fields: &'m UnknownFields,
        _: Option<&View<'static, M>>,
    ) -> View<'m, M> {
        merged::<Single<M>>(fields, spec)
            .map_or_else(M::MessageView::default, |single| single.0.as_view())
    }

    fn set(spec: &ExtensionSpec, fields: &mut UnknownFields, value: M) {
        <Self as ExtensionCodec<M>>::clear(spec, fields);
        store(fields, spec, Single(value));
    }

    fn clear(spec: &ExtensionSpec, fields: &mut UnknownFields) {
        fields.fields.retain(|field| match field {
            UnknownField::Edited { number, .. } => *number != spec.number,
            UnknownField::Group { number, .. } => {
                spec.kind != ExtensionKind::Group || *number != spec.number
            }
            _ => spec.kind != ExtensionKind::Message || spec.payload(field).is_none(),
        });
    }

    fn each(
        spec: &ExtensionSpec,
        field: &UnknownField,
        _: &mut Vec<UnknownField>,
        visit: &mut dyn FnMut(M),
    ) -> bool {
        spec.message(field)
            .and_then(|bytes| M::parse_dont_enforce_required(&bytes).ok())
            .map(visit)
            .is_some()
    }

    fn write_value(spec: &ExtensionSpec, value: &M, out: &mut Vec<u8>) {
        let mut body = Vec::with_capacity(value.serialized_len());
        // Only a message beyond the 2 GiB format limit fails to encode.
        if value.encode(&mut body).is_err() {
            body.clear();
        }
        if spec.kind == ExtensionKind::Group {
            out.extend_from_slice(&body);
            wire::encode_tag(out, spec.number, wire::WIRE_EGROUP);
        } else {
            wire::encode_varint(out, body.len() as u64);
            out.extend_from_slice(&body);
        }
    }
}

impl<T> Merged for Repeated<T>
where
    T: Proxied + EntityType<Tag: ExtensionCodec<T>> + Clone + Send + Sync,
{
    fn merge(
        &mut self,
        spec: &ExtensionSpec,
        field: &UnknownField,
        rejected: &mut Vec<UnknownField>,
    ) -> bool {
        T::Tag::each(spec, field, rejected, &mut |value| self.push(value))
    }

    fn write(spec: &ExtensionSpec, values: &Self, out: &mut Vec<u8>) {
        if values.is_empty() {
            return;
        }
        if spec.packed {
            let mut run = Vec::new();
            for value in values.as_slice() {
                T::Tag::write_value(spec, value, &mut run);
            }
            wire::encode_len_field(out, spec.number, &run);
        } else {
            for value in values.as_slice() {
                spec.write_tag(out);
                T::Tag::write_value(spec, value, out);
            }
        }
    }
}

/// Message types that declare extension ranges. Implemented by generated code.
#[doc(hidden)]
pub trait Extendable: Message {
    fn __extension_view(view: View<'_, Self>) -> &Self;
    fn __extension_mut(message: Mut<'_, Self>) -> &mut Self;
}

/// Accessor of an extension that its message stores as a field.
#[doc(hidden)]
pub struct FieldMutator<Extendee, T: MutProxied>(pub for<'m> fn(&'m mut Extendee) -> Mut<'m, T>);

type Has<Extendee> = fn(&ExtensionSpec, &Extendee) -> bool;
type Get<Extendee, T> = for<'m> fn(&ExtensionId<Extendee, T>, &'m Extendee) -> View<'m, T>;
type Set<Extendee, T> = fn(&ExtensionSpec, &mut Extendee, T);
type Clear<Extendee> = fn(&ExtensionSpec, &mut Extendee);
type Edit<Extendee, T> = for<'m> fn(&ExtensionSpec, &'m mut Extendee) -> &'m mut T;

enum Mutator<Extendee, T> {
    None,
    Stored(Edit<Extendee, T>),
    // Holds a `FieldMutator`. Its type exists only for types with a mutator,
    // which `ExtensionId` doesn't require.
    Field(&'static (dyn Any + Send + Sync)),
}

/// Identifies an extension field of the message type `Extendee`.
///
/// `T` is the value type, or `Repeated<T>` for a repeated extension. The
/// generator emits one constant for each extension, in upper snake case. It is
/// next to the bindings of the file that declares the extension, or in the
/// module of the message that encloses the declaration.
///
/// ```ignore
/// use bindings::{Request, REQUEST_ID, TAGS};
///
/// let mut request = Request::new();
/// REQUEST_ID.set(&mut request, 42);
/// TAGS.get_mut(&mut request).push("blue");
/// assert!(REQUEST_ID.has(&request));
/// assert_eq!(TAGS.get(&request).len(), 1);
/// REQUEST_ID.clear(&mut request);
/// ```
///
/// A record that doesn't match the declared type is skipped, and stays among
/// the message's unknown fields.
pub struct ExtensionId<Extendee, T: Proxied> {
    spec: ExtensionSpec,
    default: Option<View<'static, T>>,
    has: Has<Extendee>,
    get: Get<Extendee, T>,
    set: Set<Extendee, T>,
    clear: Clear<Extendee>,
    mutator: Mutator<Extendee, T>,
}

impl<Extendee, T: Proxied> core::fmt::Debug for ExtensionId<Extendee, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ExtensionId")
            .field("number", &self.spec.number)
            .field("full_name", &self.spec.full_name)
            .finish_non_exhaustive()
    }
}

impl<Extendee, T: Proxied> ExtensionId<Extendee, T> {
    /// The field number.
    #[must_use]
    pub const fn number(&self) -> u32 {
        self.spec.number
    }

    /// The full protobuf name, without a leading dot.
    #[must_use]
    pub const fn full_name(&self) -> &'static str {
        self.spec.full_name
    }
}

impl<Extendee: ExtensionHost, T: Proxied> ExtensionId<Extendee, T> {
    const fn stored(
        spec: ExtensionSpec,
        default: Option<View<'static, T>>,
        mutator: Mutator<Extendee, T>,
    ) -> Self
    where
        T: EntityType<Tag: ExtensionCodec<T>>,
    {
        Self {
            spec,
            default,
            has: |spec, message| T::Tag::has(spec, message.__extension_fields()),
            get: |id, message| {
                T::Tag::get(&id.spec, message.__extension_fields(), id.default.as_ref())
            },
            set: |spec, message, value| T::Tag::set(spec, message.__extension_fields_mut(), value),
            clear: |spec, message| T::Tag::clear(spec, message.__extension_fields_mut()),
            mutator,
        }
    }

    /// A scalar, enum, string or bytes extension kept in the unknown fields.
    #[doc(hidden)]
    #[must_use]
    pub const fn __value(spec: ExtensionSpec, default: View<'static, T>) -> Self
    where
        T: EntityType<Tag: ExtensionCodec<T>>,
    {
        Self::stored(spec, Some(default), Mutator::None)
    }

    /// A message extension kept in the unknown fields.
    #[doc(hidden)]
    #[must_use]
    pub const fn __message(spec: ExtensionSpec) -> Self
    where
        T: Message + EntityType<Tag = MessageTag>,
    {
        Self::stored(
            spec,
            None,
            Mutator::Stored(|spec, message| {
                &mut edit::<Single<T>>(message.__extension_fields_mut(), spec).0
            }),
        )
    }
}

impl<Extendee, T> ExtensionId<Extendee, Repeated<T>>
where
    Extendee: ExtensionHost,
    T: Proxied + EntityType<Tag: ExtensionCodec<T>> + Clone + Send + Sync,
{
    /// A repeated extension kept in the unknown fields.
    #[doc(hidden)]
    #[must_use]
    pub const fn __repeated(spec: ExtensionSpec) -> Self {
        Self {
            spec,
            default: None,
            has: |spec, message| {
                merged::<Repeated<T>>(message.__extension_fields(), spec)
                    .is_some_and(|values| !values.is_empty())
            },
            get: |id, message| {
                merged::<Repeated<T>>(message.__extension_fields(), &id.spec)
                    .map_or_else(|| RepeatedView::from_slice(&[]), Repeated::as_view)
            },
            set: |spec, message, value| {
                *edit::<Repeated<T>>(message.__extension_fields_mut(), spec) = value;
            },
            clear: |spec, message| {
                remove::<Repeated<T>>(message.__extension_fields_mut(), spec);
            },
            mutator: Mutator::Stored(|spec, message| edit(message.__extension_fields_mut(), spec)),
        }
    }
}

impl<Extendee, T: Proxied> ExtensionId<Extendee, T> {
    /// An extension that the generated message stores as a field.
    #[doc(hidden)]
    #[must_use]
    pub const fn __field(
        spec: ExtensionSpec,
        has: Has<Extendee>,
        get: Get<Extendee, T>,
        set: Set<Extendee, T>,
        clear: Clear<Extendee>,
    ) -> Self {
        Self {
            spec,
            default: None,
            has,
            get,
            set,
            clear,
            mutator: Mutator::None,
        }
    }

    /// Like [`Self::__field`], for a message or repeated field.
    #[doc(hidden)]
    #[must_use]
    pub const fn __field_with_mutator(
        spec: ExtensionSpec,
        has: Has<Extendee>,
        get: Get<Extendee, T>,
        set: Set<Extendee, T>,
        clear: Clear<Extendee>,
        mutator: &'static FieldMutator<Extendee, T>,
    ) -> Self
    where
        Extendee: 'static,
        T: MutProxied,
    {
        Self {
            spec,
            default: None,
            has,
            get,
            set,
            clear,
            mutator: Mutator::Field(mutator),
        }
    }
}

impl<Extendee: Extendable, T: Proxied> ExtensionId<Extendee, T> {
    /// Whether the extension is set. Repeated extensions don't have this.
    pub fn has(&self, message: impl AsView<Proxied = Extendee>) -> bool
    where
        T: EntityType,
    {
        (self.has)(&self.spec, Extendee::__extension_view(message.as_view()))
    }

    /// The value, or the declared default when it isn't set.
    pub fn get<'msg>(&self, message: impl IntoView<'msg, Proxied = Extendee>) -> View<'msg, T> {
        (self.get)(self, Extendee::__extension_view(message.into_view()))
    }

    /// Set the value. Setting the default value also marks it as set.
    pub fn set(&self, mut message: impl AsMut<MutProxied = Extendee>, value: impl IntoProxied<T>) {
        (self.set)(
            &self.spec,
            Extendee::__extension_mut(message.as_mut()),
            value.into_proxied(Private),
        );
    }

    /// Remove the value.
    pub fn clear(&self, mut message: impl AsMut<MutProxied = Extendee>) {
        (self.clear)(&self.spec, Extendee::__extension_mut(message.as_mut()));
    }

    /// Edit a message or repeated extension in place. This sets a message
    /// extension that wasn't set.
    pub fn get_mut<'msg>(&self, message: impl IntoMut<'msg, MutProxied = Extendee>) -> Mut<'msg, T>
    where
        T: MutProxied,
    {
        let message = Extendee::__extension_mut(message.into_mut());
        match &self.mutator {
            Mutator::Stored(edit) => return edit(&self.spec, message).as_mut(),
            Mutator::Field(mutator) => {
                if let Some(mutator) = mutator.downcast_ref::<FieldMutator<Extendee, T>>() {
                    return (mutator.0)(message);
                }
            }
            Mutator::None => {}
        }
        #[allow(
            clippy::unreachable,
            reason = "generated identifiers of mutable types always carry a mutator"
        )]
        {
            unreachable!("the extension type has a mutator")
        }
    }
}
