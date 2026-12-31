//! Compares `FastMessage` with `prost::Message` for one input.

use bytes::{BufMut, Bytes, BytesMut};
use prost::Message;
use protobuf_tonic::FastMessage;
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// One generated type, with its Protobuf name.
pub struct Case {
    pub name: &'static str,
    /// Which generated variant of the type this is.
    pub variant: &'static str,
    /// Returns whether Prost accepted the input, or describes a difference.
    pub check: fn(&[u8]) -> Result<bool, String>,
}

impl Case {
    /// Checks one input. A difference is shrunk before it is reported.
    ///
    /// # Panics
    ///
    /// Panics if `FastMessage` and Prost differ.
    pub fn run(&self, wire: &[u8]) -> bool {
        match (self.check)(wire) {
            Ok(accepted) => accepted,
            Err(_) => {
                let small = shrink(wire, |bytes| (self.check)(bytes).is_err());
                let why = (self.check)(&small).expect_err("shrinking keeps the failure");
                panic!(
                    "{} ({}): {why}\nsmallest input: {}\noriginal input: {}",
                    self.name,
                    self.variant,
                    hex(&small),
                    hex(wire),
                );
            }
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Removes byte ranges for as long as `fails` stays true.
fn shrink(wire: &[u8], fails: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let mut best = wire.to_vec();
    let mut window = best.len().max(1);
    while window > 0 {
        let mut at = 0;
        while at < best.len() {
            let end = (at + window).min(best.len());
            let mut candidate = best[..at].to_vec();
            candidate.extend_from_slice(&best[end..]);
            if fails(&candidate) {
                best = candidate;
            } else {
                at += window;
            }
        }
        window /= 2;
    }
    best
}

fn guarded<T>(what: &str, run: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|_| format!("{what} panicked"))
}

/// Compares decoding, the decoded value and every encoding of it.
///
/// `Ordered` is the same message with `BTreeMap` fields. Re-encoding through
/// it gives bytes that do not depend on `HashMap` order and that tell apart
/// NaN payloads and signed zeros, which `PartialEq` does not.
pub fn compare<T, Ordered>(wire: &[u8]) -> Result<bool, String>
where
    T: FastMessage + PartialEq + Debug,
    Ordered: Message + Default,
{
    let exact = Bytes::from(wire.to_vec().into_boxed_slice());
    // The same input inside a larger allocation. Reading past the end finds
    // bytes that continue a varint and look like fields.
    let mut padded = vec![0xff; 3];
    padded.extend_from_slice(wire);
    padded.extend_from_slice(&[0x81, 0x80, 0x08, 0x01, 0x0a, 0x01, 0x41, 0x7f, 0x01, 0x01]);
    let inside = Bytes::from(padded).slice(3..3 + wire.len());

    let expected = T::decode(exact.clone());
    let accepted = expected.is_ok();
    for (place, input) in [("exact", exact), ("padded", inside)] {
        let actual = guarded("fast_decode", || T::fast_decode(input))?;
        match (&expected, actual) {
            (Ok(expected), Ok(actual)) => same_value::<T, Ordered>(expected, &actual)
                .map_err(|why| format!("{place} buffer: {why}"))?,
            (Err(_), Err(_)) => {}
            (Ok(_), Err(why)) => {
                return Err(format!("{place} buffer: only prost accepts it: {why}"));
            }
            (Err(why), Ok(_)) => {
                return Err(format!("{place} buffer: only prost rejects it: {why}"));
            }
        }
    }
    if let Ok(value) = &expected {
        same_encoding(value)?;
    }
    Ok(accepted)
}

/// Returns `None` if Prost cannot read back what it wrote, which happens when a
/// proto2 message at the recursion limit has a required child.
fn ordered<T: Message, Ordered: Message + Default>(value: &T) -> Option<Vec<u8>> {
    let value = Ordered::decode(&*value.encode_to_vec()).ok()?;
    Some(value.encode_to_vec())
}

fn same_value<T, Ordered>(expected: &T, actual: &T) -> Result<(), String>
where
    T: FastMessage + PartialEq + Debug,
    Ordered: Message + Default,
{
    // A message that holds NaN is not equal to itself.
    #[allow(clippy::eq_op, reason = "finds NaN")]
    let comparable = expected == expected;
    let same = !comparable || expected == actual;
    if same && ordered::<T, Ordered>(expected) == ordered::<T, Ordered>(actual) {
        return Ok(());
    }
    Err(format!("different values\n prost: {expected:?}\n  fast: {actual:?}"))
}

/// Compares every way to encode `value`.
pub fn same_encoding<T: FastMessage + Debug>(value: &T) -> Result<(), String> {
    let expected = value.encode_to_vec();
    let differs = |what: &str, actual: &[u8]| {
        if actual == expected {
            return Ok(());
        }
        Err(format!(
            "{what} differs for {value:?}\n prost: {}\n  fast: {}",
            hex(&expected),
            hex(actual)
        ))
    };

    differs(
        "fast_encode_to_vec",
        &guarded("fast_encode_to_vec", || value.fast_encode_to_vec())?,
    )?;

    // `fast_encode` appends, so what is already in the buffer must stay.
    let mut buffer = BytesMut::from(&b"head"[..]);
    guarded("fast_encode", || value.fast_encode(&mut buffer))?;
    if !buffer.starts_with(b"head") {
        return Err("fast_encode changed earlier bytes".to_owned());
    }
    differs("fast_encode to BytesMut", &buffer[4..])?;

    // A destination whose free space comes in short pieces.
    let mut first = [0_u8; 1];
    let mut second = [0_u8; 6];
    let mut rest = Vec::new();
    guarded("fast_encode to pieces", || {
        let mut pieces = (&mut first[..]).chain_mut(&mut second[..]).chain_mut(&mut rest);
        value.fast_encode(&mut pieces);
    })?;
    let mut joined = [&first[..], &second[..], &rest[..]].concat();
    if rest.is_empty() {
        joined.truncate(expected.len());
    }
    differs("fast_encode to pieces", &joined)
}
