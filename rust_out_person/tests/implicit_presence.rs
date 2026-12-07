//! Exercise unmodified official 4.35.1 Rust bindings on the pbrs kernel.
extern crate pbrs as protobuf;

use pbrs::{ClearAndParse, MergeFrom, Parse, Serialize};
use rust_out_person::Person;

#[allow(nonstandard_style, unused, clippy::all)]
mod cases {
    mod generated {
        include!("../../tonic-bench/checked_v4/codec_cases.u.pb.rs");
    }
    pub use generated::*;
}

#[test]
fn implicit_defaults_merge_differently_from_explicit_wire_occurrences() {
    // Implicit id and name, explicit optional email, one empty tag, a map's
    // default key and value, an empty present Address, and unknown field 99.
    let input = b"\x08\x00\x12\x00\x1a\x00\x22\x00\x2a\x04\x0a\x00\x10\x00\x32\x00\x98\x06\x07";
    let source = Person::parse(input).unwrap();
    let mut destination = Person::new();
    destination.set_id(7);
    destination.set_name("keep");
    destination.set_email("old");
    destination.address_mut().set_city("keep");
    destination.merge_from(source.as_view());
    assert_eq!(destination.id(), 7);
    assert_eq!(destination.name(), "keep");
    assert!(destination.has_email());
    assert_eq!(destination.email(), "");
    assert_eq!(destination.tags().len(), 1);
    assert_eq!(destination.scores().get(""), Some(0));
    assert_eq!(destination.address().city(), "keep");
    assert!(destination.serialize().unwrap().ends_with(b"\x98\x06\x07"));

    destination.merge_from_bytes(input).unwrap();
    assert_eq!(destination.id(), 0);
    assert_eq!(destination.name(), "");
    assert_eq!(destination.tags().len(), 2);
    assert_eq!(source.serialize().unwrap(), &input[4..]);
    assert_eq!(source.serialized_len(), input.len() - 4);

    let mut set = Person::new();
    set.set_id(7);
    set.set_id(0);
    set.set_name("old");
    set.set_name("");
    assert!(set.serialize().unwrap().is_empty());
    assert_eq!(set.serialized_len(), 0);
}

#[test]
fn scalar_defaults_keep_signed_zero_and_explicit_collection_values() {
    let zeroes = b"\x08\0\x10\0\x18\0\x20\0\x28\0\x31\0\0\0\0\0\0\0\0";
    let mut values = cases::Scalars::parse(zeroes).unwrap();
    assert_eq!(values.serialized_len(), 0);
    assert!(values.serialize().unwrap().is_empty());
    values.set_lat(-0.0);
    let negative_zero = b"\x31\0\0\0\0\0\0\0\x80";
    assert_eq!(values.serialize().unwrap(), negative_zero);
    assert_eq!(values.serialized_len(), negative_zero.len());
    assert_eq!(
        cases::Scalars::parse(negative_zero)
            .unwrap()
            .lat()
            .to_bits(),
        (-0.0f64).to_bits()
    );
    assert!(cases::Blob::parse(b"\x0a\0")
        .unwrap()
        .serialize()
        .unwrap()
        .is_empty());
    let oneof = cases::Result::parse(b"\x0a\0").unwrap();
    assert_eq!(oneof.serialize().unwrap(), b"\x0a\0");
    let repeated = cases::Ids::parse(b"\x0a\x01\0").unwrap();
    assert_eq!(repeated.serialize().unwrap(), b"\x0a\x01\0");
}
