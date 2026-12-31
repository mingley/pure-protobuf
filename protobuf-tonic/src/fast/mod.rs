//! A faster codec for the structs that prost generates.
//!
//! `#[derive(FastMessage)]` reads the `#[prost(...)]` attributes of a
//! generated struct and adds an encoder and a decoder that work on
//! contiguous memory. The struct, its fields and its `prost::Message`
//! implementation stay as they are. [`FastProstCodec`] uses the new code
//! under tonic.
//!
//! Results match prost: the same values, the same bytes, and the same
//! inputs rejected with the same error.

#![allow(
    unsafe_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "raw cursors over checked ranges, and protobuf's own integer conversions"
)]

mod builtin;
mod codec;
mod read;
#[cfg(test)]
mod tests;
mod ty;
mod write;

pub use codec::{FastProstCodec, FastProstDecoder, FastProstEncoder};
pub use protobuf_tonic_derive::FastMessage;

use bytes::{Buf, BufMut, Bytes};
use prost::DecodeError;
use read::{Backing, Cur, Cx};
use tonic::codec::{DecodeBuf, EncodeBuf};
use ty::Wire;

/// A prost message with a faster encoder and decoder.
///
/// Derive this next to `prost::Message`. Every method has the result of its
/// prost counterpart, and the default bodies call prost.
pub trait FastMessage: prost::Message + Default {
    /// Decode one message from the whole input.
    ///
    /// Fields of type [`Bytes`] share the input instead of copying it.
    ///
    /// # Errors
    /// The error of [`prost::Message::decode`] for the same input.
    fn fast_decode(bytes: Bytes) -> Result<Self, DecodeError> {
        Self::decode(bytes)
    }

    /// Encode to a new vector.
    fn fast_encode_to_vec(&self) -> Vec<u8> {
        self.encode_to_vec()
    }

    /// Append the encoded message to `buf`.
    ///
    /// # Panics
    /// If `buf` cannot hold the message.
    fn fast_encode<B: BufMut>(&self, buf: &mut B) {
        self.encode_raw(buf);
    }

    /// Decode one tonic frame.
    #[doc(hidden)]
    fn __decode_frame(buf: &mut DecodeBuf<'_>) -> Result<Self, DecodeError> {
        let len = buf.remaining();
        Self::fast_decode(buf.copy_to_bytes(len))
    }

    /// Append to one tonic frame.
    #[doc(hidden)]
    fn __encode_frame(&self, buf: &mut EncodeBuf<'_>) {
        self.fast_encode(buf);
    }
}

fn read<'a, M: Wire + Default>(input: &'a [u8], cx: &mut Cx<'a>) -> Option<M> {
    let mut message = M::default();
    message.merge(Cur::new(input), ty::DEPTH, 0, cx)?;
    Some(message)
}

/// Prost describes the errors, so rejected input is read twice.
#[cold]
#[inline(never)]
fn explain<M: prost::Message + Default>(buf: impl Buf) -> Result<M, DecodeError> {
    M::decode(buf)
}

/// Support for generated code. Not a public interface.
#[doc(hidden)]
#[allow(missing_docs, reason = "only the derive macro uses these items")]
pub mod __private {
    use super::*;

    pub use super::read::{Cur, Cx, skip};
    pub use super::ty::*;
    pub use super::write::{Flat, Writer};
    pub use ::prost;
    pub use bytes;
    pub use tonic::codec::{DecodeBuf, EncodeBuf};

    /// Decode without the fallback to prost, so that tests can tell the
    /// two apart. `None` means that the input is rejected.
    #[must_use]
    pub fn decode_only<M: Wire + Default>(input: &[u8]) -> Option<M> {
        let backing = Backing::Copy;
        read(input, &mut Cx { backing })
    }

    #[inline]
    pub fn decode<M: Wire + prost::Message + Default>(input: Bytes) -> Result<M, DecodeError> {
        let backing = Backing::Lazy {
            base: input.as_ptr(),
            promote: &mut || input.clone(),
        };
        match read(&input, &mut Cx { backing }) {
            Some(message) => Ok(message),
            None => explain(input),
        }
    }

    #[inline]
    pub fn decode_frame<M: Wire + prost::Message + Default>(
        buf: &mut DecodeBuf<'_>,
    ) -> Result<M, DecodeError> {
        let len = buf.remaining();
        let input = std::ptr::from_ref(buf.chunk());
        if input.len() != len {
            return decode(buf.copy_to_bytes(len));
        }
        let mut promote = || buf.copy_to_bytes(len);
        let mut cx = Cx {
            backing: Backing::Lazy {
                base: input.cast(),
                promote: &mut promote,
            },
        };
        // SAFETY: `input` is the readable memory of `buf`. Only `promote`
        // touches `buf` during the decode. If the `Bytes` it returns
        // starts at `input`, that keeps the memory alive in `cx`, and
        // nothing writes to it. If not, `Cx::share` fails and the decode
        // ends without another read.
        let message = read(unsafe { &*input }, &mut cx);
        // Ends the borrow of `buf` in every case.
        let (bytes, aliased) = match cx.backing {
            Backing::Shared(bytes) => (Some(bytes), true),
            Backing::Moved(bytes) => (Some(bytes), false),
            Backing::Lazy { .. } | Backing::Copy => (None, false),
        };
        match (message, bytes) {
            (Some(message), bytes) => {
                if bytes.is_none() {
                    buf.advance(len);
                }
                Ok(message)
            }
            (None, Some(bytes)) if aliased => explain(bytes),
            (None, Some(bytes)) => decode(bytes),
            (None, None) => explain(buf),
        }
    }

    #[inline(always)]
    fn encode_into<M: Wire + prost::Message>(message: &M, target: &mut impl write::Target) {
        if M::FLAT {
            let len = message.encoded_len();
            if write::encode_flat(target, len, |w| message.write_flat(w)) {
                return;
            }
        }
        write::encode(target, || message.encoded_len(), |w| message.write(w));
    }

    #[inline]
    pub fn encode_to_vec<M: Wire + prost::Message>(message: &M) -> Vec<u8> {
        let mut out = Vec::new();
        encode_into(message, &mut out);
        out
    }

    #[inline]
    pub fn encode<M: Wire + prost::Message, B: BufMut>(message: &M, buf: &mut B) {
        encode_into(message, &mut write::Plain(buf));
    }

    #[inline]
    pub fn encode_frame<M: Wire + prost::Message>(message: &M, buf: &mut EncodeBuf<'_>) {
        encode_into(message, &mut write::Framed(buf));
    }
}
