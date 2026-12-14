//! Compile a caller of both packed clone paths with the alloc-only runtime.
#![no_std]

use pbrs::rt::PackedI64;

pub fn copies(input: &[u8]) -> Result<(PackedI64, PackedI64), pbrs::ParseError> {
    let mut ids = PackedI64::new();
    ids.append_bytes(input)?;
    let unread = ids.clone();
    let _ = ids.iter().len();
    let mut edited = ids.clone();
    edited.push(99);
    Ok((unread, edited))
}
