use crate::error::{ParseError, SerializeError};
use crate::internal::SealedInternal;
use crate::proxied::{AsMut, AsView, IntoMut, IntoProxied, IntoView, MutProxied, Proxied};
use crate::repeated::Singular;
#[cfg(not(pbrs_std))]
use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use core::fmt::Debug;

/// Operations related to constructing a message.
pub trait Parse: SealedInternal + Sized {
    fn parse(serialized: &[u8]) -> Result<Self, ParseError>;
    fn parse_dont_enforce_required(serialized: &[u8]) -> Result<Self, ParseError>;
    /// Parse, retaining `serialized` as shared backing for large fields
    /// instead of copying (PK-09). Falls back to [`Self::parse`] unless the
    /// message overrides
    /// [`ClearAndParse::merge_from_bytes_shared`].
    fn parse_bytes(serialized: bytes::Bytes) -> Result<Self, ParseError> {
        Self::parse(&serialized)
    }
}

impl<T> Parse for T
where
    T: Default + ClearAndParse,
{
    #[inline(always)]
    fn parse(serialized: &[u8]) -> Result<Self, ParseError> {
        if serialized.is_empty() && T::EMPTY_PARSE_OK {
            return Ok(Self::default());
        }
        T::__parse_fresh(serialized)
    }

    #[inline(always)]
    fn parse_bytes(serialized: bytes::Bytes) -> Result<Self, ParseError> {
        if serialized.is_empty() && T::EMPTY_PARSE_OK {
            return Ok(Self::default());
        }
        T::__parse_fresh_shared(serialized)
    }

    #[inline]
    fn parse_dont_enforce_required(serialized: &[u8]) -> Result<Self, ParseError> {
        if serialized.is_empty() {
            return Ok(Self::default());
        }
        T::__parse_fresh_partial(serialized)
    }
}

/// Encode a message in the binary protobuf format.
///
/// Use [`serialize`](Self::serialize) when the caller needs to keep the bytes.
/// To reuse a buffer, call [`encode`](Self::encode) and consume the bytes
/// before clearing it. Both methods write the payload without a length prefix.
///
/// This example uses the `Int64Value` type available with the default features.
///
/// ```
/// # #[cfg(feature = "conformance")]
/// # {
/// use pbrs::{Serialize, wkt::Int64Value};
///
/// let mut message = Int64Value::new();
/// message.set_value(150);
/// let owned = message.serialize().unwrap();
/// assert_eq!(owned, [0x08, 0x96, 0x01]);
///
/// let mut buffer = Vec::with_capacity(message.serialized_len());
/// message.encode(&mut buffer).unwrap();
/// assert_eq!(buffer, owned);
///
/// buffer.clear(); // Retain capacity for the next message.
/// message.set_value(1);
/// message.encode(&mut buffer).unwrap();
/// assert_eq!(buffer, [0x08, 0x01]);
/// assert_eq!(owned, [0x08, 0x96, 0x01]);
/// # }
/// ```
pub trait Serialize: SealedInternal {
    /// Whether `encode` efficiently appends to a generic byte buffer.
    ///
    /// Field-wise generated messages opt in. The default preserves the
    /// contiguous-buffer path for older and custom serializers that use
    /// [`crate::WireOut::write_contiguous`].
    const ENCODE_APPEND_ONLY: bool = false;

    /// Return the binary payload in a new vector.
    fn serialize(&self) -> Result<Vec<u8>, SerializeError>;

    /// Return the payload length in bytes for the current field values.
    ///
    /// Use this to reserve capacity or size a fixed output slice. Recompute
    /// the length after editing the message.
    fn serialized_len(&self) -> usize;

    #[doc(hidden)]
    fn __message_eq(&self, other: &Self) -> bool {
        match (self.serialize(), other.serialize()) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
    }

    /// Payload bytes that [`Self::encode`] hands to [`crate::WireOut::put_shared`]
    /// on a shared-capable sink instead of copying into contiguous head storage.
    #[doc(hidden)]
    #[inline(always)]
    fn shared_bytes_len(&self) -> usize {
        0
    }
    /// Append the binary payload to `out`, preserving any bytes already there.
    ///
    /// Clear a reusable vector first if it should contain only this message.
    /// For a fixed slice, provide at least [`serialized_len`](Self::serialized_len)
    /// bytes of space. A sink can panic if it runs out of room.
    ///
    /// Field-wise generated messages write directly to the sink. The default
    /// implementation copies from a temporary vector.
    fn encode(&self, out: &mut impl crate::wire::WireOut) -> Result<(), SerializeError> {
        let bytes = self.serialize()?;
        out.put_slice(&bytes);
        Ok(())
    }
}

pub trait Clear: SealedInternal {
    fn clear(&mut self);
}

pub trait ClearAndParse: SealedInternal {
    const EMPTY_PARSE_OK: bool = false;

    /// Parse into a new value. Merging into an existing value must preserve
    /// absent fields, so generated bindings can specialize only this path.
    #[doc(hidden)]
    #[inline(always)]
    fn __parse_fresh(data: &[u8]) -> Result<Self, ParseError>
    where
        Self: Default,
    {
        // Build the message in the return slot. Moving it out of a local
        // right after its last field was written costs more than the copy.
        let mut parsed = Ok(Self::default());
        if let Ok(msg) = &mut parsed {
            if let Err(error) = msg.merge_from_bytes(data) {
                parsed = Err(error);
            }
        }
        parsed
    }

    /// The same for [`Parse::parse_bytes`].
    #[doc(hidden)]
    #[inline(always)]
    fn __parse_fresh_shared(data: bytes::Bytes) -> Result<Self, ParseError>
    where
        Self: Default,
    {
        let mut msg = Self::default();
        msg.merge_from_bytes_shared(data).map(|()| msg)
    }
    /// The same for [`Parse::parse_dont_enforce_required`].
    #[doc(hidden)]
    #[inline(always)]
    fn __parse_fresh_partial(data: &[u8]) -> Result<Self, ParseError>
    where
        Self: Default,
    {
        let mut msg = Self::default();
        msg.merge_from_bytes_dont_enforce_required(data)
            .map(|()| msg)
    }

    fn clear_and_parse(&mut self, data: &[u8]) -> Result<(), ParseError>;
    fn clear_and_parse_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError>;
    /// Merge the encoded fields in `data` into this message without clearing it.
    ///
    /// Absent fields keep their current values. A scalar tag can explicitly
    /// overwrite a field with zero. If parsing fails, earlier fields may
    /// already have been applied.
    ///
    /// Use [`Self::clear_and_parse`] to replace the contents. For an update
    /// you already have as a message, see [`MergeFrom::merge_from`].
    fn merge_from_bytes(&mut self, data: &[u8]) -> Result<(), ParseError>;
    fn merge_from_bytes_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.merge_from_bytes(data)
    }
    /// Merge, retaining `data` as shared backing for large fields (PK-09).
    /// The default copies via [`Self::merge_from_bytes`]; generated messages
    /// override this to window the shared buffer.
    fn merge_from_bytes_shared(&mut self, data: bytes::Bytes) -> Result<(), ParseError> {
        self.merge_from_bytes(&data)
    }
}

pub trait CopyFrom: AsView + SealedInternal {
    fn copy_from(&mut self, src: impl AsView<Proxied = Self::Proxied>);
}

pub trait TakeFrom: AsView + SealedInternal {
    fn take_from(&mut self, src: impl AsMut<MutProxied = Self::Proxied>);
}

/// Merge another message of the same type into an existing message.
pub trait MergeFrom: AsView + SealedInternal {
    /// Apply `src` using protobuf merge semantics. Borrow it with
    /// [`AsView::as_view`] to keep using the source.
    ///
    /// Generated messages omit default values for scalars with implicit
    /// presence. If the original bytes explicitly encode a default, pass them to
    /// [`ClearAndParse::merge_from_bytes`] to preserve the overwrite.
    ///
    /// ```
    /// # #[cfg(feature = "conformance")]
    /// # {
    /// use pbrs::{prelude::*, wkt::Int64Value};
    ///
    /// let mut current = Int64Value::new();
    /// let mut update = Int64Value::new();
    /// update.set_value(150);
    ///
    /// // Keep the encoded update and merge directly from the typed source.
    /// let mut payload = Vec::new();
    /// update.encode(&mut payload).unwrap();
    /// current.merge_from(update.as_view());
    /// assert_eq!(payload, [8, 150, 1]);
    /// assert_eq!(current.value(), 150);
    ///
    /// update.set_value(0);
    /// current.merge_from(update.as_view());
    /// assert_eq!(current.value(), 150);
    /// current.merge_from_bytes(&[8, 0]).unwrap();
    /// assert_eq!(current.value(), 0);
    /// # }
    /// ```
    fn merge_from(&mut self, src: impl AsView<Proxied = Self::Proxied>);
}

/// The protobuf full name of a generated message (`package.Message`).
///
/// Used to pack [`google.protobuf.Any`](https://protobuf.dev/programming-guides/proto3/#any)
/// without the caller repeating the type URL. Every generated message
/// implements this; `FULL_NAME` is the same associated constant the
/// generated `impl` block already exposes.
pub trait MessageName {
    /// `package.Message` as written in the `.proto`, with no leading dot.
    const FULL_NAME: &'static str;
}

/// Optional protobuf names and configured type URL for a generated message.
///
/// Enable emission with `pbrs::codegen::Config::enable_type_names` when the
/// `codegen` feature is enabled. Unlike the always-on [`MessageName`], this
/// trait also records the source package and a configurable type URL domain.
/// Its naming and URL behavior follows Prost's `Name` API; it is a pbrs trait,
/// not an implementation of `prost::Message`.
///
/// `pbrs::wkt::Any::from_msg(&message)` uses the configured URL when packing
/// a message. With the gRPC helper type, pass `T::type_url()` explicitly to
/// `pbrs_grpc::pb::Any::pack_with`.
pub trait Name: Message + MessageName {
    /// Simple message name exactly as written in its source `.proto`.
    const NAME: &'static str;
    /// Declared source package, excluding enclosing message names.
    const PACKAGE: &'static str;

    /// Full protobuf name, including enclosing messages and excluding a leading dot.
    fn full_name() -> String {
        Self::FULL_NAME.to_owned()
    }

    /// Configured domain followed by `/` and the full protobuf name.
    ///
    /// Without a matching domain rule, this has just the leading slash.
    fn type_url() -> String {
        format!("/{}", Self::full_name())
    }
}

/// Marker implemented only by message types.
pub trait MessageType {}

impl<T> MessageType for T where
    T: crate::internal::EntityType<Tag = crate::internal::entity_tag::MessageTag>
{
}

/// A trait that all owned message types implement.
pub trait Message:
    SealedInternal
    + MessageType
    + MutProxied
    + for<'a> MutProxied<View<'a> = Self::MessageView<'a>, Mut<'a> = Self::MessageMut<'a>>
    + Parse
    + Default
    + Debug
    + Serialize
    + Clear
    + ClearAndParse
    + TakeFrom
    + CopyFrom
    + MergeFrom
    + Send
    + Sync
    + Clone
{
    type MessageView<'msg>: MessageView<'msg, Message = Self>;
    type MessageMut<'msg>: MessageMut<'msg, Message = Self>;

    fn new() -> Self {
        Self::default()
    }
}

/// A trait that all message views implement.
pub trait MessageView<'msg>:
    SealedInternal
    + IntoProxied<Self::Message>
    + AsView<Proxied = Self::Message>
    + IntoView<'msg, Proxied = Self::Message>
    + Debug
    + Serialize
    + Send
    + Sync
    + Copy
    + Clone
    + Default
{
    type Message: Message;
}

/// A trait that all message muts implement.
pub trait MessageMut<'msg>:
    SealedInternal
    + IntoProxied<Self::Message>
    + AsView<Proxied = Self::Message>
    + IntoView<'msg, Proxied = Self::Message>
    + AsMut<MutProxied = Self::Message>
    + IntoMut<'msg, MutProxied = Self::Message>
    + Debug
    + Serialize
    + Clear
    + ClearAndParse
    + TakeFrom
    + CopyFrom
    + MergeFrom
    + Send
    + Sync
{
    type Message: Message;
}

/// Implemented by generated enum types.
pub trait Enum:
    TryFrom<i32> + Into<i32> + Copy + for<'a> Proxied<View<'a> = Self> + Singular + SealedInternal
{
    const NAME: &'static str;
    fn is_known(value: i32) -> bool;
}

impl<T> Enum for T
where
    T: crate::internal::Enum + TryFrom<i32> + for<'a> Proxied<View<'a> = T> + Singular,
{
    const NAME: &'static str = <T as crate::internal::Enum>::NAME;
    fn is_known(value: i32) -> bool {
        <T as crate::internal::Enum>::is_known(value)
    }
}

/// An integer value wasn't known for an enum while converting.
#[derive(Clone, PartialEq, Eq)]
pub struct UnknownEnumValue<T>(i32, core::marker::PhantomData<T>);

impl<T> UnknownEnumValue<T> {
    pub fn new(_private: crate::internal::Private, unknown_value: i32) -> Self {
        Self(unknown_value, core::marker::PhantomData)
    }

    pub fn value(self) -> i32 {
        self.0
    }
}

impl<T> core::fmt::Debug for UnknownEnumValue<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("UnknownEnumValue").field(&self.0).finish()
    }
}

impl<T: Enum> core::fmt::Display for UnknownEnumValue<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{} is not a known value for {}", self.0, T::NAME)
    }
}

impl<T: Enum> core::error::Error for UnknownEnumValue<T> {}

/// Compare two protobuf messages, including unknown fields in retained order.
///
/// For Google's `protoc --rust_out` bindings this compares maps by key,
/// repeated values in order, floating-point values by their bits and
/// presence on fields that track it. Other serializers compare their
/// encoded bytes. Different unknown-field orderings can compare unequal.
/// Returns `false` if comparison exceeds the kernel's recursion limit or
/// either fallback serialization fails.
pub fn message_eq<T: Serialize>(a: &T, b: &T) -> bool {
    a.__message_eq(b)
}
