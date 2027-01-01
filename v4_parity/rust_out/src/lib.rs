//! Generated bindings under the module names used by the shared suites.
#![allow(warnings, clippy::all)]

include!(concat!(env!("OUT_DIR"), "/protos.rs"));

/// Merges encoded fields into `m`.
pub fn merge_bytes<T: protobuf::ClearAndParse>(m: &mut T, more: &[u8]) {
    m.merge_from_bytes(more).unwrap();
}
