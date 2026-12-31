//! Typed native extension identifiers backed by a message's unknown fields.
//!
//! Generated code can select singular Edition 2024 integer, boolean and
//! floating-point extensions. This is independent of the upb extension ABI.

use crate::wire::{self, MAX_FIELD_NUMBER, UnknownField, UnknownFields};
use core::marker::PhantomData;
use sealed::Encoding;

mod sealed {
    use super::UnknownField;

    // Only the generated identifier knows whether an i32 means int32,
    // sint32 or sfixed32. Keep that choice off the message and parse path.
    #[derive(Clone, Copy)]
    pub enum Encoding {
        Standard,
        ZigZag,
        Fixed,
    }

    pub trait Sealed: Copy {
        fn decode_extension(field: &UnknownField, number: u32, encoding: Encoding) -> Option<Self>;
        fn encode_extension(self, number: u32, encoding: Encoding) -> UnknownField;
    }
}

/// Scalar values that [`Extension`] supports.
///
/// The identifier selects the protobuf encoding. For example, `int32`,
/// `sint32` and `sfixed32` all use Rust `i32`.
pub trait ExtensionValue: sealed::Sealed + Copy {
    #[doc(hidden)]
    fn __read(field: &UnknownField, number: u32) -> Option<Self> {
        Self::decode_extension(field, number, Encoding::Standard)
    }
    #[doc(hidden)]
    fn __write(self, number: u32) -> UnknownField {
        self.encode_extension(number, Encoding::Standard)
    }
}

macro_rules! scalar_extension {
    ($ty:ty, $wire:ident, $decode:expr, $encode:expr
        $(; $ctor:ident, $encoding:ident, $alt_wire:ident, $read:expr, $write:expr)*) => {
        impl ExtensionValue for $ty {}

        impl sealed::Sealed for $ty {
            fn decode_extension(field: &UnknownField, number: u32, encoding: Encoding) -> Option<Self> {
                match (encoding, field) {
                    (Encoding::Standard, UnknownField::$wire { number: tag, value }) if *tag == number => {
                        Some(($decode)(*value))
                    }
                    $(
                        (Encoding::$encoding, UnknownField::$alt_wire { number: tag, value }) if *tag == number => {
                            Some(($read)(*value))
                        }
                    )*
                    _ => None,
                }
            }

            fn encode_extension(self, number: u32, encoding: Encoding) -> UnknownField {
                match encoding {
                    $(Encoding::$encoding => UnknownField::$alt_wire { number, value: ($write)(self) },)*
                    _ => UnknownField::$wire { number, value: ($encode)(self) },
                }
            }
        }

        $(
            impl<M> Extension<M, $ty> {
                #[doc(hidden)]
                #[must_use]
                pub const fn $ctor(number: u32, full_name: &'static str, default: $ty) -> Option<Self> {
                    Self::with_encoding(number, full_name, default, Encoding::$encoding)
                }
            }
        )*
    };
}

// Signed varints sign-extend to 64 bits. Fixed integers retain the exact
// two's complement bit pattern at their declared width.
scalar_extension!(i32, Varint, |v| v as i32, |v: i32| v as u64;
    __new_sint32, ZigZag, Varint, wire::decode_zigzag32, wire::encode_zigzag32;
    __new_sfixed32, Fixed, Fixed32, |v| v as i32, |v: i32| v as u32);
scalar_extension!(i64, Varint, |v| v as i64, |v: i64| v as u64;
    __new_sint64, ZigZag, Varint, wire::decode_zigzag64, wire::encode_zigzag64;
    __new_sfixed64, Fixed, Fixed64, |v| v as i64, |v: i64| v as u64);
scalar_extension!(u32, Varint, |v| v as u32, u64::from;
    __new_fixed32, Fixed, Fixed32, |v| v, |v| v);
scalar_extension!(u64, Varint, |v| v, |v| v;
    __new_fixed64, Fixed, Fixed64, |v| v, |v| v);
scalar_extension!(bool, Varint, |v| v != 0, u64::from);

// Keep signed zero and NaN payloads intact in both directions.
scalar_extension!(f32, Fixed32, f32::from_bits, f32::to_bits);
scalar_extension!(f64, Fixed64, f64::from_bits, f64::to_bits);

/// The identifier in bindings generated before 0.3. New bindings use
/// [`ExtensionId`](crate::ExtensionId), which covers every field type.
///
/// Reads scan existing unknown records without changing their order or
/// encoding. A getter returns the last matching value, or the declared default
/// when absent. Set/clear preserve same-number fields of another wire type.
pub struct Extension<M, V: ExtensionValue> {
    number: u32,
    full_name: &'static str,
    default: V,
    encoding: Encoding,
    host: PhantomData<fn() -> M>,
}

impl<M, V: ExtensionValue> Copy for Extension<M, V> {}

impl<M, V: ExtensionValue> Clone for Extension<M, V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M, V: ExtensionValue> Extension<M, V> {
    /// Generated-code construction. Returns `None` for illegal/reserved tags.
    #[doc(hidden)]
    #[must_use]
    pub const fn __new(number: u32, full_name: &'static str, default: V) -> Option<Self> {
        Self::with_encoding(number, full_name, default, Encoding::Standard)
    }

    const fn with_encoding(
        number: u32,
        full_name: &'static str,
        default: V,
        encoding: Encoding,
    ) -> Option<Self> {
        if number == 0 || number > MAX_FIELD_NUMBER || (number >= 19_000 && number <= 19_999) {
            None
        } else {
            Some(Self {
                number,
                full_name,
                default,
                encoding,
                host: PhantomData,
            })
        }
    }

    /// The protobuf field number.
    #[must_use]
    pub const fn number(&self) -> u32 {
        self.number
    }

    /// The fully qualified protobuf extension name, without a leading dot.
    #[must_use]
    pub const fn full_name(&self) -> &'static str {
        self.full_name
    }

    /// The descriptor default returned when the extension is absent.
    #[must_use]
    pub const fn default_value(&self) -> V {
        self.default
    }
}

/// Storage access implemented only for generated owned extension hosts.
///
/// Mutable access must invalidate the message's encoded-size cache, including
/// access that ultimately leaves the fields unchanged.
#[doc(hidden)]
pub trait ExtensionHost {
    fn __extension_fields(&self) -> &UnknownFields;
    fn __extension_fields_mut(&mut self) -> &mut UnknownFields;
}

impl<M: ExtensionHost, V: ExtensionValue> Extension<M, V> {
    fn read_field(&self, field: &UnknownField) -> Option<V> {
        V::decode_extension(field, self.number, self.encoding)
    }

    /// Read the last matching record, or the descriptor default when absent.
    #[must_use]
    pub fn get(&self, message: &M) -> V {
        message
            .__extension_fields()
            .fields
            .iter()
            .rev()
            .find_map(|field| self.read_field(field))
            .unwrap_or(self.default)
    }

    /// Whether a matching scalar record is present, even if its value is zero.
    #[must_use]
    pub fn has(&self, message: &M) -> bool {
        message
            .__extension_fields()
            .fields
            .iter()
            .any(|field| self.read_field(field).is_some())
    }

    /// Replace matching scalar records and append one explicitly present value.
    pub fn set(&self, message: &mut M, value: V) {
        let replacement = value.encode_extension(self.number, self.encoding);
        let fields = &mut message.__extension_fields_mut().fields;
        fields.retain(|field| self.read_field(field).is_none());
        fields.push(replacement);
    }

    /// Remove matching scalar records, preserving other wire types and fields.
    pub fn clear(&self, message: &mut M) {
        let fields = &mut message.__extension_fields_mut().fields;
        fields.retain(|field| self.read_field(field).is_none());
        if fields.is_empty() {
            fields.clear();
        }
    }
}
