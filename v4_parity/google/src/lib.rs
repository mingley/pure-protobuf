//! Generated bindings under the module names used by the shared suites.
#![allow(warnings, clippy::all)]

include!(concat!(env!("OUT_DIR"), "/protos.rs"));

/// Merges encoded fields into `m`. Google's crate can only parse them together.
pub fn merge_bytes<T: protobuf::Parse + protobuf::Serialize>(m: &mut T, more: &[u8]) {
    *m = T::parse(&[&m.serialize().unwrap()[..], more].concat()).unwrap();
}
