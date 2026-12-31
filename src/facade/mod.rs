//! The runtime of Google's generated code on top of [`kernel`](crate::kernel).
//!
//! With the `fixed-kernel` feature this is `pbrs::runtime`, in place of
//! `src/runtime.rs`. Both have the names that `protoc --rust_out` needs, and
//! nothing else in the crate knows which one it uses.
//!
//! | Module | Holds |
//! |---|---|
//! | [`layout`] | static tables from the calls that the build step adds |
//! | `message` | owners, proxies, views and field accessors |
//! | `collection` | how values of lists and maps are stored |
//! | `array`, `map` | lists and maps |
//! | `access` | setters that take owned values |
//! | `wire` | parse, serialize, merge, copy and clear |
//! | `compare` | equality |
//! | `mini_table` | protoc's own description, which is not used |
//!
//! Generated code has to go through `pbrs::codegen::prepare_rust_out`. Without
//! that it does not compile here, because [`AssociatedMiniTable`] has
//! constants without a default.
//!
//! # Names that only the default kernel has
//!
//! - How it stores a message: `ArenaInner`, `FieldKind`, `FieldType`,
//!   `MiniField`, `MsgData` and `RawMapInner`.
//! - Arenas that a program makes and joins by hand: `Arena::new`,
//!   `Arena::fuse`, `MessagePtr::new`, `MessagePtr::wrap`, the setters
//!   `MessagePtr::set_*_at_index` for a message, a list or a map,
//!   `InnerProtoString::into_raw_parts`, and `from_raw_inner` of
//!   `RepeatedMut` and `MapMut`. Here the memory always belongs to a message.
//!
//! protoc 35 and 36 write none of them (`scripts/rust-out-abi.py` lists what
//! they write). In this repository only that kernel and its own tests use them:
//! `tests/runtime.rs` in `raw_arenas`, `tests/upb_kernel` and one helper in
//! `rust_out_shared`.

mod access;
mod array;
mod collection;
mod compare;
#[path = "../runtime/extension.rs"]
mod extension;
#[cfg(feature = "rust-out-extensions")]
mod extension_text;
#[path = "../runtime/interop.rs"]
mod interop;
pub mod layout;
mod map;
mod message;
mod mini_table;
#[cfg(test)]
pub(crate) mod tests;
mod wire;

use crate::internal::Private;
use crate::kernel::table::{EnumValues, Field, Table};

pub use crate::message_eq;
pub use access::{
    InnerProtoString, message_set_bytes_field, message_set_map_field, message_set_repeated_field,
    message_set_string_field, message_set_sub_message,
};
pub use array::{InnerRepeatedMut, RawArrayInner, RawRepeatedField, empty_array};
pub use collection::{KernelCodec, KernelCollectionValue};
#[cfg(feature = "rust-out-extensions")]
pub use extension::RustOutUtf8Extensions;
pub use extension::{ExtensionRegistryPtr, MiniTableExtensionPtr};
pub use interop::{
    KernelMessage, KernelMessageMut, KernelMessageView, MessageMutInterop, MessageViewInterop,
    OwnedMessageInterop, debug_string,
};
pub use layout::{enum_values, message_layout};
pub use map::{InnerMapMut, RawMap, empty_map};
pub use message::{
    Arena, ChildMutPtr, MessageMutInner, MessagePtr, MessageViewInner, OwnedMessageInner,
    PtrAndLen, RawMessage, StringView,
};
#[cfg(feature = "rust-out-extensions")]
pub use mini_table::build_mini_table_with_extensions;
pub use mini_table::{
    __unstable, MiniTable, MiniTableEnum, MiniTableEnumInitPtr, MiniTableEnumPtr, MiniTableInitPtr,
    MiniTablePtr, build_enum_mini_table, build_mini_table, link_mini_table,
};

pub(crate) use array::*;
pub(crate) use interop::bytes_to_view;
pub(crate) use map::*;

/// A generated message type.
///
/// # Safety
/// The constants come from `message_layout!` with protoc's description of the
/// type. The accessors of the type use the fields in that order.
pub unsafe trait AssociatedMiniTable {
    /// The full name in the schema, or empty.
    #[doc(hidden)]
    const PROTO_FULL_NAME: &'static str = "";
    /// Properties that a field of this type has to know, see [`layout`].
    const IS: u16;
    /// Sorted by number. protoc's accessors use the index in this order.
    const FIELDS: &'static [Field];
    /// A static. The pointer lets types contain each other.
    const TABLE: *const Table;

    fn mini_table() -> MiniTablePtr;
}

#[inline(always)]
pub(crate) fn table<T: AssociatedMiniTable>() -> &'static Table {
    // SAFETY: `message_layout!` made a static.
    unsafe { &*T::TABLE }
}

/// A generated enum type.
///
/// # Safety
/// `VALUES` has the values that the conversion from `i32` accepts.
pub unsafe trait AssociatedMiniTableEnum {
    /// Only closed enums have it. Fields of open enums do not use it.
    const VALUES: &'static EnumValues = panic!("run pbrs::codegen::prepare_rust_out");

    fn mini_table() -> MiniTableEnumPtr {
        std::ptr::null()
    }
}

/// Something with exclusive access to the memory of a message.
///
/// # Safety
/// The arena belongs to the message of [`UpbGetMessagePtrMut::get_ptr_mut`].
pub unsafe trait UpbGetArena {
    fn get_arena(&mut self, _private: Private) -> &Arena;
}

/// Something that refers to a message.
///
/// # Safety
/// The pointer is valid while `self` is borrowed.
pub unsafe trait UpbGetMessagePtr {
    type Msg: AssociatedMiniTable;
    fn get_ptr(&self, _private: Private) -> MessagePtr<Self::Msg>;
    #[doc(hidden)]
    fn verified(&self, _: Private) -> Option<(MiniTablePtr, &[u8])> {
        None
    }
    /// The input of a message that did not change since.
    #[doc(hidden)]
    fn canonical_wire(&self, private: Private) -> Option<&[u8]> {
        self.verified(private).map(|x| x.1)
    }
}

/// Something with exclusive access to a message.
///
/// # Safety
/// The pointer is valid, with its block, while `self` is borrowed. Only owners
/// have `from_inner`, and they contain nothing but the inner value.
pub unsafe trait UpbGetMessagePtrMut {
    type Msg: AssociatedMiniTable;
    /// Whether this is an owner, for which `from_inner` works.
    #[doc(hidden)]
    const OWNED: bool = false;
    fn get_ptr_mut(&mut self, _private: Private) -> MessagePtr<Self::Msg>;
    #[doc(hidden)]
    fn try_load_fresh(&mut self, _: Private, _: &[u8]) -> bool {
        false
    }
    #[doc(hidden)]
    fn reset_for_parse(&mut self, _private: Private)
    where
        Self: Sized + crate::Clear,
    {
        crate::Clear::clear(self);
    }
    /// Makes an owner. A proxy gives the message back.
    #[doc(hidden)]
    fn from_inner(
        _: Private,
        inner: OwnedMessageInner<Self::Msg>,
    ) -> Result<Self, OwnedMessageInner<Self::Msg>>
    where
        Self: Sized,
    {
        Err(inner)
    }
}
