use super::FastMessage;
use std::fmt;
use std::marker::PhantomData;
use tonic::Status;
use tonic::codec::{BufferSettings, Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};

/// A tonic [`Codec`] for prost messages that derive [`FastMessage`].
///
/// Sends and accepts the same bytes as tonic's own prost codec.
#[derive(Clone, Copy, Debug, Default)]
pub struct FastProstCodec<E, D>(PhantomData<fn() -> (E, D)>);

impl<E, D> FastProstCodec<E, D> {
    /// Construct a codec with tonic's default buffer settings.
    #[must_use]
    pub fn new() -> Self {
        Self(PhantomData)
    }
}

impl<E, D> FastProstCodec<E, D>
where
    E: FastMessage + Send + 'static,
    D: FastMessage + Send + 'static,
{
    /// Build an encoder with explicit [`BufferSettings`].
    #[must_use]
    pub fn raw_encoder(settings: BufferSettings) -> <Self as Codec>::Encoder {
        FastProstEncoder::new(settings)
    }

    /// Build a decoder with explicit [`BufferSettings`].
    #[must_use]
    pub fn raw_decoder(settings: BufferSettings) -> <Self as Codec>::Decoder {
        FastProstDecoder::new(settings)
    }
}

impl<E, D> Codec for FastProstCodec<E, D>
where
    E: FastMessage + Send + 'static,
    D: FastMessage + Send + 'static,
{
    type Encode = E;
    type Decode = D;
    type Encoder = FastProstEncoder<E>;
    type Decoder = FastProstDecoder<D>;

    fn encoder(&mut self) -> Self::Encoder {
        FastProstEncoder::default()
    }

    fn decoder(&mut self) -> Self::Decoder {
        FastProstDecoder::default()
    }
}

macro_rules! half {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        pub struct $name<T>(PhantomData<fn() -> T>, BufferSettings);

        impl<T> $name<T> {
            /// Construct with explicit tonic [`BufferSettings`].
            #[must_use]
            pub fn new(settings: BufferSettings) -> Self {
                Self(PhantomData, settings)
            }
        }
        impl<T> Default for $name<T> {
            fn default() -> Self {
                Self::new(BufferSettings::default())
            }
        }
        impl<T> Clone for $name<T> {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl<T> Copy for $name<T> {}
        impl<T> fmt::Debug for $name<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_tuple(stringify!($name)).field(&self.1).finish()
            }
        }
    };
}

half! {
    /// Encoder half of [`FastProstCodec`].
    FastProstEncoder
}
half! {
    /// Decoder half of [`FastProstCodec`].
    FastProstDecoder
}

impl<T: FastMessage> Encoder for FastProstEncoder<T> {
    type Item = T;
    type Error = Status;

    #[inline]
    fn encode(&mut self, item: T, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        if !item.__encode_tiny_frame(dst) {
            // The large encoder keeps a pointer to the message, for which
            // the compiler would copy every message. This limits the copy
            // to large ones.
            let item = std::hint::black_box(item);
            item.__encode_frame(dst);
        }
        Ok(())
    }

    fn buffer_settings(&self) -> BufferSettings {
        self.1
    }
}

impl<T: FastMessage> Decoder for FastProstDecoder<T> {
    type Item = T;
    type Error = Status;

    #[inline]
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<T>, Status> {
        match T::__decode_frame(src) {
            Ok(message) => Ok(Some(message)),
            Err(error) => Err(Status::internal(error.to_string())),
        }
    }

    fn buffer_settings(&self) -> BufferSettings {
        self.1
    }
}
