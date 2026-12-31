//! Protocol Buffers runtime and code generator with the Google protobuf v4 API.
//!
//! [Benchmarks against Prost, prost-reflect and Google upb](https://github.com/mingley/pure-protobuf/blob/main/docs/benchmarks/README.md)
//!
//! Use [`Parse`] and [`Serialize`] for binary messages. Generate bindings with
//! `protoc-gen-pbrs` or `pbrs::codegen`. For Google's experimental
//! `protoc --rust_out` path, call `pbrs::codegen::prepare_rust_out` on the
//! output directory before including the generated bindings.
//!
//! ```toml
//! [dependencies]
//! pbrs = "0.3"
//! ```
//!
//! To read schemas at runtime without the generator, set `default-features = false`
//! and enable `features = ["reflect"]`.
#![cfg_attr(
    feature = "reflect",
    doc = "\nSee [`DescriptorPool`] for a runnable example using [`DynamicMessage`]."
)]
#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(not(pbrs_std), no_std)]
#![expect(
    missing_docs,
    reason = "the v4 application API is described in the crate docs and README; per-item rustdoc is follow-up"
)]
#![expect(
    unsafe_code,
    reason = "MiniTable ABI, ProtoStr cast, packed memcpy, JSON strtod, generated zeroed Default"
)]
#![allow(
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::let_underscore_must_use,
    clippy::too_many_lines,
    clippy::mem_forget,
    unreachable_pub,
    reason = "wire parser and generated gencode: checked offsets, specified integer widths, String fmt is infallible"
)]

extern crate alloc;
extern crate self as pbrs;

#[cfg(all(not(pbrs_std), not(target_os = "none")))]
compile_error!(
    "alloc-only without std currently supports only bare-metal targets (target_os = none); enable std for host consumers"
);
#[cfg(all(not(pbrs_std), not(target_has_atomic = "ptr")))]
compile_error!("alloc-only requires pointer compare-and-swap atomics");
#[cfg(all(not(pbrs_std), not(target_has_atomic = "32")))]
compile_error!("alloc-only requires 32-bit atomics");

/// Allocation types used by generated alloc-only messages.
#[doc(hidden)]
pub mod __alloc {
    pub use alloc::{borrow, boxed, collections, format, string, sync, vec};
}

#[cfg(not(pbrs_std))]
mod alloc_cell;

#[cfg(feature = "conformance")]
mod any;

#[doc(hidden)]
pub use paste as __paste;

#[cfg(feature = "reflect")]
pub use crate::dynamic::{
    Cardinality, DescriptorOption, DescriptorPool, DynamicMessage, DynamicMessageMut,
    DynamicMessageView, EnumDescriptor, FieldDescriptor, FieldType, FileDescriptor, MapKeyValue,
    MessageDescriptor, MethodDescriptor, Presence, RECURSION_LIMIT, ServiceDescriptor, Value,
};
#[cfg(not(feature = "reflect"))]
pub const RECURSION_LIMIT: u32 = 100;
pub use crate::error::{ParseError, SerializeError};
#[doc(hidden)]
pub use crate::extension::ExtensionHost;
pub use crate::extension::{Extension, ExtensionValue};
pub use crate::extension_id::ExtensionId;
pub use crate::map::{Map, MapIter, MapKey, MapMut, MapQuery, MapValue, MapView};
pub use crate::message::{
    Clear, ClearAndParse, CopyFrom, Enum, MergeFrom, Message, MessageMut, MessageName, MessageType,
    MessageView, Name, Parse, Serialize, TakeFrom, UnknownEnumValue, message_eq,
};
pub use crate::proxied::{
    AsMut, AsView, IntoMut, IntoProxied, IntoView, Mut, MutProxied, Proxied, View,
};
pub use crate::repeated::{ProtoPut, Repeated, RepeatedIter, RepeatedMut, RepeatedView, Singular};
#[cfg(feature = "rust-out-extensions")]
pub use crate::runtime::RustOutUtf8Extensions;
pub use crate::string::{ProtoBytes, ProtoStr, ProtoString, Utf8Error};
pub use crate::tree_map::{TreeMap, TreeMapMut, TreeMapView, TreeMapViewIter};
pub use crate::wire::{UnknownFields, WireOut};

pub use Singular as ProxiedInRepeated;

pub mod prelude;

#[doc(hidden)]
pub mod __internal {
    pub use crate::internal::{
        EntityType, Enum, MatcherEq, Private, SealedInternal, assert_compatible_gencode_version,
        entity_tag, get_map_default_value, get_repeated_default_value,
    };
    #[cfg(pbrs_std)]
    pub use crate::runtime;
}

#[cfg(feature = "codegen")]
pub mod codegen;
pub mod copy_counts;
mod deferred;
#[cfg(feature = "reflect")]
mod dynamic;
mod enums;
mod error;
mod extension;
mod extension_id;
pub mod gen_support;
#[cfg(feature = "conformance")]
pub mod gencode;
#[cfg(feature = "conformance")]
mod generated;
/// Shared standard `google.protobuf` message and enum types.
///
/// Available with the `conformance` feature (enabled by default). Descriptor
/// schema types such as `DescriptorProto` are not part of this module.
#[cfg(feature = "conformance")]
pub mod wkt {
    pub use crate::generated::{
        any::*, duration::*, empty::*, field_mask::*, pb_struct::*, timestamp::*, wrappers::*,
    };
    // The names of `Value` before 0.3.
    pub use crate::generated::pb_struct::{
        Value as PbValue, ValueMut as PbValueMut, ValueView as PbValueView, value as pb_value,
    };
}
mod internal;
#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "fixed-kernel")]
#[doc(hidden)]
pub mod kernel;
mod lazy;
mod map;
mod map_convert;
mod message;
#[cfg(pbrs_std)]
mod once;
mod packed;
mod proxied;
mod repeated;
pub mod rt;
// The same names on one of two message kernels.
#[doc(hidden)]
#[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
pub mod runtime;
#[doc(hidden)]
#[cfg(feature = "fixed-kernel")]
#[path = "facade/mod.rs"]
pub mod runtime;
mod shared_buf;
mod string;
pub mod table;
#[cfg(pbrs_std)]
pub mod testdata;
#[cfg(feature = "text")]
pub mod text;
mod tree_map;
mod wire;

/// Builds a message with the syntax of a struct literal.
///
/// ```ignore
/// let person = proto!(Person {
///     id: 1,
///     name: "ada",
///     address: Address { city: "nyc" },
///     tags: ["a", "b"],
///     phones: [__ { number: "555" }, __ { number: "556" }],
///     scores: [("math", 9), ("art", 7)],
///     ..defaults.as_view()
/// });
/// ```
///
/// Each field goes through its setter. Write `__` for a nested message to
/// leave out its type. The message after `..` is merged first. A list then
/// replaces the merged one, and a nested message edits it in place.
#[macro_export]
macro_rules! proto {
    // Statements for the fields of `$this`, collected so that `..base` can
    // come before them.
    (@fields $this:ident { $($done:tt)* }) => { $($done)* };
    (@fields $this:ident { $($done:tt)* } .. $base:expr_2021 $(,)?) => {
        $crate::MergeFrom::merge_from(&mut $this, $base);
        $($done)*
    };
    // These keywords would otherwise look like a message type.
    (@fields $this:ident { $($done:tt)* } $field:ident : unsafe { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@set $this $field (unsafe { $($body)* }));
        } $($($rest)*)?);
    };
    (@fields $this:ident { $($done:tt)* } $field:ident : const { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@set $this $field ({ const { $($body)* } }));
        } $($($rest)*)?);
    };
    (@fields $this:ident { $($done:tt)* } $field:ident : loop { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@set $this $field (loop { $($body)* }));
        } $($($rest)*)?);
    };
    (@fields $this:ident { $($done:tt)* } $field:ident : __ { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@nested $this $field (_) $($body)*);
        } $($($rest)*)?);
    };
    (@fields $this:ident { $($done:tt)* } $field:ident : $($ty:ident)::+ { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@nested $this $field ($crate::Mut<'_, $($ty)::+>) $($body)*);
        } $($($rest)*)?);
    };
    (@fields $this:ident { $($done:tt)* } $field:ident : $(:: $ty:ident)+ { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@nested $this $field ($crate::Mut<'_, $(:: $ty)+>) $($body)*);
        } $($($rest)*)?);
    };
    (@fields $this:ident { $($done:tt)* } $field:ident : [ $($items:tt)* ] $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@list $this $field $($items)*);
        } $($($rest)*)?);
    };
    (@fields $this:ident { $($done:tt)* } $field:ident : $value:expr_2021 $(, $($rest:tt)*)?) => {
        $crate::proto!(@fields $this {
            $($done)* $crate::proto!(@set $this $field ($value));
        } $($($rest)*)?);
    };

    (@set $this:ident $field:ident ($value:expr_2021)) => {
        $crate::__paste::paste! { $this.[<set_ $field>]($value) }
    };
    (@nested $this:ident $field:ident ($ty:ty) $($body:tt)*) => {
        $crate::__paste::paste! {{
            let mut nested: $ty = $this.[<$field _mut>]();
            $crate::proto!(@fields nested {} $($body)*);
        }}
    };

    (@list $this:ident $field:ident) => {
        $crate::__paste::paste! { $this.[<$field _mut>]().clear() }
    };
    // Literals don't need a step for each item, so a long list stays within
    // the recursion limit.
    (@list $this:ident $field:ident $($item:literal),+ $(,)?) => {
        $crate::__paste::paste! { $this.[<set_ $field>]([$($item),+].into_iter()) }
    };
    // `match` keeps temporaries in the items alive for the setter.
    (@list $this:ident $field:ident $($items:tt)+) => {
        $crate::__paste::paste! {
            match $crate::proto!(@items $this $field [] $($items)+) {
                items => $this.[<set_ $field>](items),
            }
        }
    };

    (@items $this:ident $field:ident [$($done:tt)*]) => { [$($done)*].into_iter() };
    (@items $this:ident $field:ident [$($done:tt)*] __ { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@items $this $field [$($done)*
            $crate::proto!(@new ($crate::__internal::get_repeated_default_value(
                $crate::__internal::Private, $this.$field())) $($body)*),
        ] $($($rest)*)?)
    };
    (@items $this:ident $field:ident [$($done:tt)*] $($ty:ident)::+ { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@items $this $field [$($done)*
            $crate::proto!($($ty)::+ { $($body)* }),
        ] $($($rest)*)?)
    };
    (@items $this:ident $field:ident [$($done:tt)*] $(:: $ty:ident)+ { $($body:tt)* } $(, $($rest:tt)*)?) => {
        $crate::proto!(@items $this $field [$($done)*
            $crate::proto!($(:: $ty)+ { $($body)* }),
        ] $($($rest)*)?)
    };
    (@items $this:ident $field:ident [$($done:tt)*] ($key:expr_2021, __ { $($body:tt)* } $(,)?) $(, $($rest:tt)*)?) => {
        $crate::proto!(@items $this $field [$($done)*
            ($key, $crate::proto!(@new ($crate::__internal::get_map_default_value(
                $crate::__internal::Private, $this.$field())) $($body)*)),
        ] $($($rest)*)?)
    };
    (@items $this:ident $field:ident [$($done:tt)*] ($key:expr_2021, $($ty:ident)::+ { $($body:tt)* } $(,)?) $(, $($rest:tt)*)?) => {
        $crate::proto!(@items $this $field [$($done)*
            ($key, $crate::proto!($($ty)::+ { $($body)* })),
        ] $($($rest)*)?)
    };
    (@items $this:ident $field:ident [$($done:tt)*] ($key:expr_2021, $(:: $ty:ident)+ { $($body:tt)* } $(,)?) $(, $($rest:tt)*)?) => {
        $crate::proto!(@items $this $field [$($done)*
            ($key, $crate::proto!($(:: $ty)+ { $($body)* })),
        ] $($($rest)*)?)
    };
    (@items $this:ident $field:ident [$($done:tt)*] $item:expr_2021 $(, $($rest:tt)*)?) => {
        $crate::proto!(@items $this $field [$($done)* $item,] $($($rest)*)?)
    };

    (@new ($start:expr_2021) $($body:tt)*) => {{
        let mut this = $start;
        $crate::proto!(@fields this {} $($body)*);
        this
    }};

    (__ { $($body:tt)* }) => {
        ::core::compile_error!("message type must be specified explicitly")
    };
    ($($ty:ident)::+ { $($body:tt)* }) => {
        $crate::proto!(@new (<$($ty)::+ as ::core::default::Default>::default()) $($body)*)
    };
    ($(:: $ty:ident)+ { $($body:tt)* }) => {
        $crate::proto!(@new (<$(:: $ty)+ as ::core::default::Default>::default()) $($body)*)
    };
}
