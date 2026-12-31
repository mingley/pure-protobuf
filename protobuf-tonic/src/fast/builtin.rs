//! The message types that prost itself defines.

use super::__private::{Cur, Cx, Flat, Plain as _, Ty, Wire, Writer, skip};
use super::{__private, FastMessage, ty};
use bytes::{BufMut, Bytes};
use prost::{DecodeError, Message as _};
use tonic::codec::{DecodeBuf, EncodeBuf};

/// Implement [`FastMessage`] for a type that has [`Wire`].
macro_rules! native {
    ($($t:ty),* $(,)?) => {$(
        impl FastMessage for $t {
            #[inline]
            fn fast_decode(bytes: Bytes) -> Result<Self, DecodeError> {
                __private::decode(bytes)
            }
            #[inline]
            fn fast_encode_to_vec(&self) -> Vec<u8> {
                __private::encode_to_vec(self)
            }
            #[inline]
            fn fast_encode<B: BufMut>(&self, buf: &mut B) {
                __private::encode(self, buf);
            }
            #[inline]
            fn __decode_frame(buf: &mut DecodeBuf<'_>) -> Result<Self, DecodeError> {
                __private::decode_frame(buf)
            }
            #[inline]
            fn __encode_tiny_frame(&self, buf: &mut EncodeBuf<'_>) -> bool {
                __private::encode_tiny_frame(self, buf)
            }
            #[inline]
            fn __encode_frame(&self, buf: &mut EncodeBuf<'_>) {
                __private::encode_frame(self, buf);
            }
        }
    )*};
}

impl Wire for () {
    fn merge<'a>(
        &mut self,
        mut cur: Cur<'a>,
        depth: u32,
        close: u32,
        _: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        loop {
            let (tag, rest) = cur.tag()?;
            if tag == close {
                return rest.finish(tag);
            }
            cur = skip(tag, rest, depth, false)?;
        }
    }
    fn write(&self, _: &mut Writer<'_>) {}
    #[inline(always)]
    fn tiny(&self) -> bool {
        true
    }
}
native!(());

/// The wrapper messages, such as `google.protobuf.Int64Value`: field 1,
/// left out when it has the default value.
macro_rules! wrapper {
    ($($t:ty => $ty:ident,)*) => {$(
        impl Wire for $t {
            fn merge<'a>(
                &mut self,
                mut cur: Cur<'a>,
                depth: u32,
                close: u32,
                cx: &mut Cx<'a>,
            ) -> Option<Cur<'a>> {
                loop {
                    let (tag, rest) = cur.tag()?;
                    cur = if tag == 8 | <ty::$ty as Ty>::WIRE {
                        ty::$ty.merge(self, rest, depth, cx)?
                    } else if tag == close {
                        return rest.finish(tag);
                    } else {
                        skip(tag, rest, depth, tag >> 3 == 1)?
                    };
                }
            }
            fn write(&self, w: &mut Writer<'_>) {
                if *self != Self::default() {
                    ty::$ty.put(self, 8 | <ty::$ty as Ty>::WIRE, w);
                }
            }
            const FLAT: bool = true;
            #[inline(always)]
            fn tiny(&self) -> bool {
                true
            }
            const IN_PLACE: bool = <ty::$ty as Ty>::WIRE == 2;
            const NUMBERS: bool = !Self::IN_PLACE;
            #[inline(always)]
            fn write_flat(&self, w: &mut Flat<'_>) {
                if *self != Self::default() {
                    ty::$ty.put_flat(self, 8 | <ty::$ty as Ty>::WIRE, w);
                }
            }
        }
        native!($t);
    )*};
}
wrapper! {
    bool => Bool,
    u32 => Uint32,
    u64 => Uint64,
    i32 => Int32,
    i64 => Int64,
    f32 => Float,
    f64 => Double,
    String => Str,
    Vec<u8> => BytesVec,
    Bytes => BytesShared,
}

/// Fields of the well-known messages that services use most. The derive
/// implements the traits for the type in `remote`.
#[allow(dead_code, reason = "only the derive reads these definitions")]
mod remote {
    use super::super::FastMessage;
    use prost_types::{ListValue, Value};
    use std::collections::BTreeMap;

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::Timestamp")]
    struct Timestamp {
        #[prost(int64, tag = "1")]
        seconds: i64,
        #[prost(int32, tag = "2")]
        nanos: i32,
    }

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::Duration")]
    struct Duration {
        #[prost(int64, tag = "1")]
        seconds: i64,
        #[prost(int32, tag = "2")]
        nanos: i32,
    }

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::Any")]
    struct Any {
        #[prost(string, tag = "1")]
        type_url: String,
        #[prost(bytes = "vec", tag = "2")]
        value: Vec<u8>,
    }

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::FieldMask")]
    struct FieldMask {
        #[prost(string, repeated, tag = "1")]
        paths: Vec<String>,
    }

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::Struct")]
    struct Struct {
        #[prost(btree_map = "string, message", tag = "1")]
        fields: BTreeMap<String, Value>,
    }

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::ListValue")]
    struct List {
        #[prost(message, repeated, tag = "1")]
        values: Vec<Value>,
    }

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::Value")]
    struct AnyValue {
        #[prost(oneof = "::prost_types::value::Kind", tags = "1, 2, 3, 4, 5, 6")]
        kind: Option<::prost_types::value::Kind>,
    }

    #[derive(FastMessage)]
    #[fast_message(remote = "::prost_types::value::Kind")]
    #[allow(clippy::enum_variant_names, reason = "the names are prost's")]
    enum Kind {
        #[prost(enumeration = "::prost_types::NullValue", tag = "1")]
        NullValue(i32),
        #[prost(double, tag = "2")]
        NumberValue(f64),
        #[prost(string, tag = "3")]
        StringValue(String),
        #[prost(bool, tag = "4")]
        BoolValue(bool),
        #[prost(message, tag = "5")]
        StructValue(::prost_types::Struct),
        #[prost(message, tag = "6")]
        ListValue(ListValue),
    }
}

/// Descriptor messages keep prost's code.
macro_rules! foreign {
    ($($t:ident),* $(,)?) => {$(
        impl FastMessage for prost_types::$t {
            fn __decode_frame(buf: &mut DecodeBuf<'_>) -> Result<Self, DecodeError> {
                Self::decode(buf)
            }
        }
    )*};
}
foreign! {
    Api, DescriptorProto, Enum, EnumDescriptorProto, EnumOptions, EnumValue,
    EnumValueDescriptorProto, EnumValueOptions, ExtensionRangeOptions, Field,
    FieldDescriptorProto, FieldOptions, FileDescriptorProto,
    FileDescriptorSet, FileOptions, GeneratedCodeInfo, MessageOptions, Method,
    MethodDescriptorProto, MethodOptions, Mixin, OneofDescriptorProto,
    OneofOptions, Option, ServiceDescriptorProto, ServiceOptions,
    SourceCodeInfo, SourceContext, Type, UninterpretedOption,
}
