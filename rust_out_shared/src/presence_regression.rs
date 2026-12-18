//! Field presence through unmodified Google-generated accessors and wire merges.
use crate::descriptor_rust_proto::FileOptions;
use crate::edition2023_rust_proto::EditionsMessage;
use crate::unittest_proto3_optional_rust_proto::TestProto3Optional;
use crate::unittest_proto3_rust_proto::TestAllTypes as Proto3;
use crate::unittest_rust_proto::TestAllTypes as Editions;
use pbrs::{ClearAndParse, Parse, Serialize};

#[test]
fn explicit_proto2_and_edition_defaults_survive_wire_and_clear() {
    let mut options = FileOptions::new();
    assert!(options.cc_enable_arenas());
    assert!(!options.has_cc_enable_arenas());
    options.set_cc_enable_arenas(true);
    let mut copy = FileOptions::parse(&options.serialize().unwrap()).unwrap();
    assert_eq!(copy.cc_enable_arenas_opt(), Some(true));
    copy.merge_from_bytes(&[0xf8, 1, 0]).unwrap();
    assert_eq!(copy.cc_enable_arenas_opt(), Some(false));
    copy.clear_cc_enable_arenas();
    assert!(copy.cc_enable_arenas());
    assert!(copy.serialize().unwrap().is_empty());

    let mut edition = Editions::new();
    edition.set_default_int32(41);
    let wire = edition.clone().serialize().unwrap();
    assert_eq!(wire, [0xe8, 3, 41]);
    let mut copy = Editions::parse(&wire).unwrap();
    assert_eq!(copy.default_int32_opt(), Some(41));
    copy.merge_from_bytes(&[0xe8, 3, 0]).unwrap();
    assert_eq!(copy.default_int32_opt(), Some(0));
    copy.clear_default_int32();
    assert_eq!(copy.default_int32(), 41);
    assert!(copy.serialize().unwrap().is_empty());

    let mut mixed = EditionsMessage::new();
    mixed.set_plain_field(0);
    mixed.set_implicit_presence_field(42);
    mixed.merge_from_bytes(&[16, 0]).unwrap();
    assert_eq!(mixed.serialize().unwrap(), [8, 0]);
    assert!(mixed.has_plain_field());
    assert_eq!(mixed.implicit_presence_field(), 0);
}

#[test]
fn proto3_optional_and_oneof_defaults_remain_present_during_implicit_clears() {
    let defaults = [8, 0, 0x5d, 0, 0, 0, 0, 0x72, 0, 0x7a, 0];
    let mut optional = TestProto3Optional::new();
    optional.set_optional_int32(7);
    optional.merge_from_bytes(&defaults).unwrap();
    let copy = optional.clone();
    assert_eq!(copy.serialize().unwrap(), defaults);
    assert!(copy.has_optional_int32());
    assert!(copy.has_optional_string());
    assert!(copy.has_optional_bytes());
    assert!(copy.has_optional_float());

    let mut ordinary = Proto3::new();
    ordinary.set_optional_int32(9);
    ordinary.set_optional_float(4.5);
    ordinary.set_optional_string("value");
    ordinary.set_optional_bytes(b"value".as_slice());
    ordinary.merge_from_bytes(&defaults).unwrap();
    assert_eq!(ordinary.optional_int32(), 0);
    assert!(ordinary.optional_string().as_bytes().is_empty());
    assert!(ordinary.optional_bytes().is_empty());
    assert!(ordinary.serialize().unwrap().is_empty());

    ordinary.set_oneof_uint32(0);
    let mut round = Proto3::parse(&ordinary.serialize().unwrap()).unwrap();
    assert!(round.has_oneof_uint32());
    round.merge_from_bytes(&[0x92, 7, 0]).unwrap();
    assert!(!round.has_oneof_uint32());
    assert!(round.has_oneof_bytes());
    assert_eq!(round.serialize().unwrap(), [0x92, 7, 0]);
    round.clear_oneof_bytes();
    assert!(round.serialize().unwrap().is_empty());
}

#[test]
fn implicit_floats_distinguish_the_sign_of_zero() {
    let mut message = Proto3::new();
    message.set_optional_float(-0.0);
    message.set_optional_double(-0.0);
    let wire = message.serialize().unwrap();
    assert_eq!(wire.len(), 14);
    let mut round = Proto3::parse(&wire).unwrap();
    assert!(round.optional_float().is_sign_negative());
    assert!(round.optional_double().is_sign_negative());
    round.set_optional_float(0.0);
    round
        .merge_from_bytes(&[0x61, 0, 0, 0, 0, 0, 0, 0, 0])
        .unwrap();
    assert_eq!(round.serialized_len(), 0);
    assert!(round.serialize().unwrap().is_empty());
}
