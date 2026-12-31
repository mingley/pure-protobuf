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

    /// Append to one tonic frame if the message is tiny. Returns `false`,
    /// with nothing written, if it is not.
    #[doc(hidden)]
    fn __encode_tiny_frame(&self, _: &mut EncodeBuf<'_>) -> bool {
        // `__encode_frame` calls a hand-written `fast_encode`.
        false
    }

    /// Append to one tonic frame.
    #[doc(hidden)]
    fn __encode_frame(&self, buf: &mut EncodeBuf<'_>) {
        self.fast_encode(buf);
    }
}

/// Returns `false`, with a partial message, if the input is rejected.
#[inline(always)]
fn read<'a, M: Wire>(message: &mut M, input: &'a [u8], cx: &mut Cx<'a>) -> bool {
    let end = message.merge(Cur::new(input), ty::DEPTH, 0, cx);
    end.is_some()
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
        let mut message = M::default();
        let mut cx = Cx {
            backing: Backing::Copy,
            in_group: false,
        };
        read(&mut message, input, &mut cx).then_some(message)
    }

    #[inline]
    pub fn decode<M: Wire + prost::Message + Default>(input: Bytes) -> Result<M, DecodeError> {
        if M::SHARED {
            return M::decode(input);
        }
        let mut message = M::default();
        if input.is_empty() {
            return Ok(message);
        }
        let mut cx = Cx {
            backing: Backing::Input(&input),
            in_group: false,
        };
        if read(&mut message, &input, &mut cx) {
            Ok(message)
        } else {
            // Prost builds the same partial message again. Do not keep two.
            drop(message);
            explain(input)
        }
    }

    #[inline]
    pub fn decode_frame<M: Wire + prost::Message + Default>(
        buf: &mut DecodeBuf<'_>,
    ) -> Result<M, DecodeError> {
        let len = buf.remaining();
        if M::SHARED && len > read::SMALL + 16 {
            return M::decode(buf);
        }
        let mut message = M::default();
        if len == 0 {
            return Ok(message);
        }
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
            in_group: false,
        };
        // SAFETY: `input` is the readable memory of `buf`. Only `promote`
        // touches `buf` during the decode. If the `Bytes` it returns
        // starts at `input`, that keeps the memory alive in `cx`, or in the
        // message once no byte is left to read, and nothing writes to it.
        // If not, `Cx::share` fails and the decode ends without another
        // read.
        let accepted = read(&mut message, unsafe { &*input }, &mut cx);
        // Ends the borrow of `buf` in every case.
        let backing = match cx.backing {
            Backing::Shared(bytes) => Some(Backing::Shared(bytes)),
            Backing::Moved(bytes) => Some(Backing::Moved(bytes)),
            Backing::Taken => Some(Backing::Taken),
            Backing::Lazy { .. } | Backing::Input(_) | Backing::Copy => None,
        };
        if accepted {
            if backing.is_none() {
                buf.advance(len);
            }
            return Ok(message);
        }
        // As in `decode`.
        drop(message);
        match backing {
            None => explain(buf),
            Some(Backing::Moved(bytes)) => decode(bytes),
            Some(Backing::Shared(bytes)) => explain(bytes),
            // Nothing can fail after the last byte was read. A zero key is
            // an error in any message.
            Some(_) => explain(&[0_u8][..]),
        }
    }

    /// Try the in-place encoder. Returns `false`, with nothing written, if
    /// prost has to encode this tiny message.
    #[inline(always)]
    fn encode_tiny<M: Wire + prost::Message>(message: &M, target: &mut impl write::Target) -> bool {
        M::IN_PLACE && write::encode_flat(target, message.encoded_len(), |w| message.write_flat(w))
    }

    #[inline(always)]
    fn encode_large<M: Wire + prost::Message>(message: &M, target: &mut impl write::Target) {
        write::encode(target, || message.encoded_len(), |w| message.write(w));
    }

    #[inline]
    pub fn encode_to_vec<M: Wire + prost::Message>(message: &M) -> Vec<u8> {
        let mut out = Vec::new();
        if !message.tiny() {
            encode_large(message, &mut out);
        } else if !encode_tiny(message, &mut out) {
            return message.encode_to_vec();
        }
        out
    }

    #[inline]
    pub fn encode<M: Wire + prost::Message, B: BufMut>(message: &M, buf: &mut B) {
        if !message.tiny() {
            encode_large(message, &mut write::Plain(buf));
        } else if !encode_tiny(message, &mut write::Plain(buf)) {
            message.encode_raw(buf);
        }
    }

    #[inline(always)]
    pub fn encode_tiny_frame<M: Wire + prost::Message>(
        message: &M,
        buf: &mut EncodeBuf<'_>,
    ) -> bool {
        if !message.tiny() {
            return false;
        }
        if !encode_tiny(message, &mut write::Framed(buf)) {
            if size_of::<M>() != 0 && !M::NUMBERS {
                buf.reserve(message.encoded_len());
            }
            message.encode_raw(buf);
        }
        true
    }

    #[inline(never)]
    pub fn encode_frame<M: Wire + prost::Message>(message: &M, buf: &mut EncodeBuf<'_>) {
        if !encode_tiny_frame(message, buf) {
            encode_large(message, &mut write::Framed(buf));
        }
    }
}
