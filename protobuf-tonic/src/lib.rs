//! A tonic `Codec` for pbrs messages using `Parse` and `Serialize`.
//!
//! [Protobuf and gRPC benchmarks](https://github.com/mingley/pure-protobuf/blob/main/docs/benchmarks/README.md)
//!
//! Keeps tonic transport and middleware while using pbrs-generated messages.
//! Code that requires `prost::Message` needs an adapter.

extern crate self as protobuf_tonic;

use bytes::buf::UninitSlice;
use bytes::{Buf, BufMut, Bytes};
use pbrs::{ClearAndParse, Parse, Serialize, SerializeError, WireOut};
use prost::Message as ProstMessage;
use std::error::Error;
use std::fmt;
use std::marker::PhantomData;
use tonic::Status;
use tonic::codec::{BufferSettings, Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};

/// Google Protobuf wire-format message size ceiling (`i32::MAX`, 2 GiB - 1).
const MAX_PROTOBUF_MESSAGE_BYTES: usize = 0x7fff_ffff;

/// tonic [`Codec`] using pbrs [`Serialize`] / [`Parse`] (not `prost::Message`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ProtobufCodec<E, D> {
    _e: PhantomData<fn() -> E>,
    _d: PhantomData<fn() -> D>,
}

impl<E, D> ProtobufCodec<E, D> {
    /// Construct a new [`ProtobufCodec`] with default Tonic buffer settings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            _e: PhantomData,
            _d: PhantomData,
        }
    }
}

impl<E, D> ProtobufCodec<E, D>
where
    E: Serialize + Send + 'static,
    D: Parse + Default + ClearAndParse + Send + 'static,
{
    /// Build an encoder half configured with explicit [`BufferSettings`].
    #[must_use]
    pub fn raw_encoder(buffer_settings: BufferSettings) -> <Self as Codec>::Encoder {
        ProtobufEncoder::new(buffer_settings)
    }

    /// Build a decoder half configured with explicit [`BufferSettings`].
    #[must_use]
    pub fn raw_decoder(buffer_settings: BufferSettings) -> <Self as Codec>::Decoder {
        ProtobufDecoder::new(buffer_settings)
    }
}

impl<E, D> Codec for ProtobufCodec<E, D>
where
    E: Serialize + Send + 'static,
    D: Parse + Default + ClearAndParse + Send + 'static,
{
    type Encode = E;
    type Decode = D;
    type Encoder = ProtobufEncoder<E>;
    type Decoder = ProtobufDecoder<D>;

    fn encoder(&mut self) -> Self::Encoder {
        ProtobufEncoder(PhantomData, BufferSettings::default())
    }

    fn decoder(&mut self) -> Self::Decoder {
        ProtobufDecoder(PhantomData, BufferSettings::default())
    }
}

/// Messages below this size are parsed in place. A larger message shares
/// Tonic's buffer, because pbrs keeps a string or bytes field of this size as
/// a window instead of copying it. Sharing costs an allocation, so it only
/// pays when there can be such a field.
const SHARE_THRESHOLD: usize = 4096;

/// Reserved space for one message. Tonic's own buffer checks its capacity and
/// updates its length on every write. This writes to a fixed slice instead.
struct FrameOut<'a> {
    free: &'a mut UninitSlice,
    len: usize,
    overflow: bool,
}

impl WireOut for FrameOut<'_> {
    #[inline]
    fn put_u8(&mut self, byte: u8) {
        if self.len < self.free.len() {
            self.free.write_byte(self.len, byte);
            self.len += 1;
        } else {
            self.overflow = true;
        }
    }

    #[inline]
    fn put_slice(&mut self, data: &[u8]) {
        if data.len() <= self.free.len() - self.len {
            let end = self.len + data.len();
            self.free[self.len..end].copy_from_slice(data);
            self.len = end;
        } else {
            self.overflow = true;
        }
    }
}

#[inline]
fn encode_message<T: Serialize>(item: &T, dst: &mut EncodeBuf<'_>) -> Result<(), SerializeError> {
    // Other serializers build their own buffer and append it once. Asking
    // them for a length first would walk the message twice.
    if !T::ENCODE_APPEND_ONLY {
        return item.encode(dst);
    }
    let len = item.serialized_len();
    if len > MAX_PROTOBUF_MESSAGE_BYTES {
        // Encoding reports this error before it writes.
        return item.encode(dst);
    }
    dst.reserve(len);
    let mut out = FrameOut {
        free: dst.chunk_mut(),
        len: 0,
        overflow: false,
    };
    item.encode(&mut out)?;
    let FrameOut { len, overflow, .. } = out;
    if overflow {
        // The message is longer than it said. Nothing was committed, so
        // write it again to the buffer that can grow.
        return item.encode(dst);
    }
    // SAFETY: `FrameOut` advances `len` only past bytes that it has written
    // from the start of this chunk, and nothing else has used `dst` since.
    #[allow(unsafe_code, reason = "commit bytes written to reserved space")]
    unsafe {
        dst.advance_mut(len);
    }
    Ok(())
}

/// Encoder half of [`ProtobufCodec`].
#[derive(Clone, Copy, Debug, Default)]
pub struct ProtobufEncoder<T>(PhantomData<fn() -> T>, BufferSettings);

impl<T> ProtobufEncoder<T> {
    /// Construct an encoder with explicit Tonic [`BufferSettings`].
    #[must_use]
    pub fn new(buffer_settings: BufferSettings) -> Self {
        Self(PhantomData, buffer_settings)
    }
}

impl<T: Serialize> Encoder for ProtobufEncoder<T> {
    type Item = T;
    type Error = Status;

    fn encode(&mut self, item: Self::Item, dst: &mut EncodeBuf<'_>) -> Result<(), Self::Error> {
        encode_message(&item, dst).map_err(|e| Status::internal(e.to_string()))
    }

    fn buffer_settings(&self) -> BufferSettings {
        self.1
    }
}

/// Decoder half of [`ProtobufCodec`].
#[derive(Clone, Copy, Debug, Default)]
pub struct ProtobufDecoder<T>(PhantomData<fn() -> T>, BufferSettings);

impl<T> ProtobufDecoder<T> {
    /// Construct a decoder with explicit Tonic [`BufferSettings`].
    #[must_use]
    pub fn new(buffer_settings: BufferSettings) -> Self {
        Self(PhantomData, buffer_settings)
    }
}

impl<T: Parse + Default + ClearAndParse> Decoder for ProtobufDecoder<T> {
    type Item = T;
    type Error = Status;

    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Self::Item>, Self::Error> {
        let len = src.remaining();
        let parsed = match src.chunk() {
            // The message copies what it keeps, so it does not hold Tonic's
            // buffer, and Tonic can reuse that buffer for the next message.
            data if len < SHARE_THRESHOLD && data.len() == len => {
                let parsed = T::parse(data);
                src.advance(len);
                parsed
            }
            // Generated messages keep views of large fields in the buffer
            // that this splits off.
            _ => T::parse_bytes(src.copy_to_bytes(len)),
        };
        parsed
            .map(Some)
            .map_err(|e| Status::internal(e.to_string()))
    }

    fn buffer_settings(&self) -> BufferSettings {
        self.1
    }
}

pub mod fast;
pub mod hello;

#[doc(hidden)]
pub use fast::__private;
pub use fast::{FastMessage, FastProstCodec};

/// Failure while converting between wire-compatible prost and pbrs messages.
///
/// Conversion deliberately goes through protobuf wire bytes. This keeps the
/// API schema-agnostic. The encoded buffer is moved into the decoder: neither
/// direction copies that buffer after encoding, and the prost-to-pbrs
/// direction retains it as pbrs' shared backing storage.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConversionError(String);

impl fmt::Display for ConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for ConversionError {}

/// Convert a prost message to its wire-compatible pbrs representation.
///
/// This allocates exactly one wire buffer. [`Bytes::from`] takes ownership of
/// prost's `Vec`, and pbrs parses from that shared buffer without copying it.
pub fn prost_to_pbrs<P, R>(message: &P) -> Result<R, ConversionError>
where
    P: ProstMessage,
    R: Parse,
{
    let len = message.encoded_len();
    if len > MAX_PROTOBUF_MESSAGE_BYTES {
        return Err(ConversionError("encoded message exceeds 2 GiB".to_owned()));
    }
    let mut wire = Vec::with_capacity(len);
    message
        .encode(&mut wire)
        .map_err(|error| ConversionError(error.to_string()))?;
    R::parse_bytes(Bytes::from(wire)).map_err(|error| ConversionError(error.to_string()))
}

/// Convert a pbrs message to its wire-compatible prost representation.
///
/// This allocates one wire buffer for pbrs serialization. Prost consumes the
/// owned buffer directly through its [`bytes::Buf`] decoder interface.
pub fn pbrs_to_prost<P, R>(message: &P) -> Result<R, ConversionError>
where
    P: Serialize,
    R: ProstMessage + Default,
{
    let wire = message
        .serialize()
        .map_err(|error| ConversionError(error.to_string()))?;
    R::decode(Bytes::from(wire)).map_err(|error| ConversionError(error.to_string()))
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "unit tests assert encode reservation and conversion invariants directly"
)]
mod tests {
    use super::*;
    use prost::encoding::{DecodeContext, WireType};
    use std::future::poll_fn;
    use std::pin::Pin;
    use tokio::sync::mpsc::{self, UnboundedSender};
    use tonic::codec::{CompressionEncoding, EncodeBody, Streaming};

    struct ReserveObservation {
        initial_chunk_len: usize,
        written: usize,
    }

    struct ObservingEncoder<T> {
        inner: ProtobufEncoder<T>,
        observation: UnboundedSender<ReserveObservation>,
    }

    impl<T: Serialize> Encoder for ObservingEncoder<T> {
        type Item = T;
        type Error = Status;

        fn encode(&mut self, item: Self::Item, dst: &mut EncodeBuf<'_>) -> Result<(), Self::Error> {
            let initial_chunk_len = dst.chunk_mut().len();
            let remaining = dst.remaining_mut();
            self.inner.encode(item, dst)?;
            self.observation
                .send(ReserveObservation {
                    initial_chunk_len,
                    written: remaining - dst.remaining_mut(),
                })
                .expect("send observation");
            Ok(())
        }

        fn buffer_settings(&self) -> BufferSettings {
            self.inner.buffer_settings()
        }
    }

    #[test]
    fn frame_output_stops_at_the_end_of_its_space() {
        let mut storage = [0_u8; 4];
        let mut out = FrameOut {
            free: UninitSlice::new(&mut storage),
            len: 0,
            overflow: false,
        };
        out.put_slice(b"ab");
        out.put_slice(b"");
        out.put_slice(b"cde");
        assert_eq!((out.len, out.overflow), (2, true));
        out.overflow = false;
        out.put_u8(b'c');
        out.put_slice(b"d");
        assert_eq!((out.len, out.overflow), (4, false));
        out.put_u8(b'e');
        out.put_slice(b"");
        assert_eq!((out.len, out.overflow), (4, true));
        assert_eq!(&storage, b"abcd");
    }

    /// Writes far more than `serialized_len` says.
    #[derive(Default)]
    struct Understated(Vec<u8>);
    impl pbrs::__internal::SealedInternal for Understated {}
    impl Serialize for Understated {
        const ENCODE_APPEND_ONLY: bool = true;
        fn serialize(&self) -> Result<Vec<u8>, SerializeError> {
            Ok(self.0.clone())
        }
        fn serialized_len(&self) -> usize {
            1
        }
        fn encode(&self, out: &mut impl WireOut) -> Result<(), SerializeError> {
            let (first, rest) = self.0.split_first().expect("not empty");
            out.put_u8(*first);
            rest.chunks(1000).for_each(|part| out.put_slice(part));
            Ok(())
        }
    }

    #[tokio::test]
    async fn encoder_writes_a_message_that_understates_its_length() {
        let bytes: Vec<u8> = (0..=250).cycle().take(20_000).collect();
        let source =
            tokio_stream::iter([Ok(Understated(vec![7; 3])), Ok(Understated(bytes.clone()))]);
        let body = EncodeBody::new_client(ProtobufEncoder::default(), source, None, None);
        let framed = drain_body_frames(body).await;
        assert_eq!(framed.get(..8), Some(&[0, 0, 0, 0, 3, 7, 7, 7][..]));
        assert_eq!(framed.get(13..), Some(&bytes[..]));
    }

    async fn drain_body_frames<B>(mut body: B) -> Bytes
    where
        B: tonic::codegen::Body<Data = Bytes, Error = Status> + Unpin,
    {
        let mut out = bytes::BytesMut::new();
        while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
            let frame = frame.expect("encode frame");
            if let Ok(data) = frame.into_data() {
                out.extend_from_slice(&data);
            }
        }
        out.freeze()
    }

    #[tokio::test]
    async fn encoder_writes_a_message_larger_than_its_initial_buffer() {
        let payload = "x".repeat(256 * 1024);
        let mut msg = hello::HelloRequest::new();
        msg.set_name(payload.clone());
        let expected_len = msg.serialized_len();
        assert!(expected_len > 256 * 1024);

        let (obs_tx, mut obs_rx) = mpsc::unbounded_channel();
        let encoder = ObservingEncoder::<hello::HelloRequest> {
            inner: ProtobufEncoder::default(),
            observation: obs_tx,
        };
        let body = EncodeBody::new_client(encoder, tokio_stream::iter([Ok(msg)]), None, None);
        let framed = drain_body_frames(body).await;
        assert_eq!(framed.len(), expected_len + 5);

        let obs = obs_rx.recv().await.expect("recorded observation");
        // Tonic's default per-RPC buffer is 8 KiB minus the 5-byte gRPC prefix.
        assert!(obs.initial_chunk_len < 8 * 1024);
        assert_eq!(obs.written, expected_len);

        // Verify full ProtobufEncoder + ProtobufDecoder round-trip (identity and gzip).
        for encoding in [None, Some(CompressionEncoding::Gzip)] {
            let mut req = hello::HelloRequest::new();
            req.set_name(payload.clone());
            let encode_body = EncodeBody::new_client(
                ProtobufCodec::<hello::HelloRequest, hello::HelloRequest>::new().encoder(),
                tokio_stream::iter([Ok(req)]),
                encoding,
                Some(1024 * 1024),
            );
            let mut stream = Streaming::new_request(
                ProtobufCodec::<hello::HelloRequest, hello::HelloRequest>::new().decoder(),
                encode_body,
                encoding,
                Some(1024 * 1024),
            );
            let decoded = stream
                .message()
                .await
                .expect("decode status")
                .expect("decoded message");
            assert_eq!(decoded.name().to_str(), Ok(payload.as_str()));
            assert!(stream.message().await.expect("eof").is_none());
        }
    }

    #[tokio::test]
    async fn custom_buffer_settings_propagate_through_raw_encoder() {
        let mut msg = hello::HelloRequest::new();
        msg.set_name("hello".to_owned());

        let (obs_tx, mut obs_rx) = mpsc::unbounded_channel();
        let raw_encoder = ProtobufCodec::<hello::HelloRequest, hello::HelloReply>::raw_encoder(
            BufferSettings::new(64 * 1024, 128 * 1024),
        );
        let encoder = ObservingEncoder::<hello::HelloRequest> {
            inner: raw_encoder,
            observation: obs_tx,
        };
        let body = EncodeBody::new_client(encoder, tokio_stream::iter([Ok(msg)]), None, None);
        let _ = drain_body_frames(body).await;

        let obs = obs_rx.recv().await.expect("recorded observation");
        assert!(obs.initial_chunk_len >= 64 * 1024 - 5);
    }

    #[derive(Debug, Default)]
    struct OversizedProstMessage;

    impl ProstMessage for OversizedProstMessage {
        fn encode_raw(&self, _buf: &mut impl BufMut)
        where
            Self: Sized,
        {
            panic!("encode_raw must not be called when encoded_len exceeds 2 GiB");
        }

        fn merge_field(
            &mut self,
            _tag: u32,
            _wire_type: WireType,
            _buf: &mut impl Buf,
            _ctx: DecodeContext,
        ) -> Result<(), prost::DecodeError>
        where
            Self: Sized,
        {
            Ok(())
        }

        fn encoded_len(&self) -> usize {
            MAX_PROTOBUF_MESSAGE_BYTES + 1
        }

        fn clear(&mut self) {}
    }

    #[test]
    fn prost_to_pbrs_rejects_over_2gib_length_without_allocating() {
        let err =
            prost_to_pbrs::<OversizedProstMessage, hello::HelloRequest>(&OversizedProstMessage)
                .expect_err("over-2-GiB prost message must be rejected");
        assert_eq!(err.to_string(), "encoded message exceeds 2 GiB");
    }
}
