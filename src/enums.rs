//! Packed storage for generated enum types.

use crate::error::ParseError;
use crate::packed::{Packed, PackedCodec};
use crate::wire::{decode_varint, encode_varint, validate_varints};
#[cfg(not(pbrs_std))]
use alloc::vec::Vec;
use core::marker::PhantomData;

/// Packed `int32` encoding of a generated enum.
///
/// A closed enum turns an undeclared number into its default. Generated
/// parsers move those numbers to the unknown fields before they get here.
#[derive(Clone, Copy, Debug)]
pub struct VarintEnum<E>(PhantomData<E>);

/// Storage for a packed repeated enum field.
pub type PackedEnum<E> = Packed<VarintEnum<E>>;

impl<E> PackedCodec for VarintEnum<E>
where
    E: Copy + Default + PartialEq + Into<i32> + TryFrom<i32>,
{
    type Elem = E;
    const REUSE_CANONICAL_INT32: bool = true;

    fn validate(buf: &[u8]) -> Result<(), ParseError> {
        validate_varints(buf)
    }

    fn decode(buf: &[u8], out: &mut Vec<E>) -> Result<(), ParseError> {
        let mut pos = 0;
        while pos < buf.len() {
            let value = decode_varint(buf, &mut pos)? as i32;
            out.push(E::try_from(value).unwrap_or_default());
        }
        Ok(())
    }

    fn encode(elems: &[E], out: &mut Vec<u8>) {
        for &e in elems {
            let value: i32 = e.into();
            encode_varint(out, value as u64);
        }
    }
}

/// Whether a packed run holds only values that `is_known` accepts.
pub fn enum_run_is_known(buf: &[u8], is_known: fn(i32) -> bool) -> Result<bool, ParseError> {
    let mut known = true;
    let mut pos = 0;
    while pos < buf.len() {
        known &= is_known(decode_varint(buf, &mut pos)? as i32);
    }
    Ok(known)
}
