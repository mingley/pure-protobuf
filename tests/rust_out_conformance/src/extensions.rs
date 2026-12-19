// Run each variant in its own process. The registry freezes on first use.
use crate::test_messages_edition2023_rust_proto::TestAllTypesEdition2023 as Verified;
use crate::test_messages_proto2_editions_rust_proto::TestAllTypesProto2 as Unchecked;
use protobuf::prelude::*;
use protobuf::rt::{encode_len_field, encode_tag, WIRE_EGROUP, WIRE_SGROUP};

fn field(number: u32, bytes: &[u8]) -> Vec<u8> {
    let mut wire = Vec::new();
    encode_len_field(&mut wire, number, bytes);
    wire
}

fn group(number: u32, payload: &[u8]) -> Vec<u8> {
    let mut wire = Vec::new();
    encode_tag(&mut wire, number, WIRE_SGROUP);
    wire.extend_from_slice(payload);
    encode_tag(&mut wire, number, WIRE_EGROUP);
    wire
}

#[test]
fn extension_policy_is_scoped_to_the_generated_message_and_field() {
    #[cfg(feature = "registered-extensions")]
    {
        use crate::test_messages_edition2023_rust_proto::test_all_types_edition2023::GroupLikeType;
        let mut policies = protobuf::RustOutUtf8Extensions::default();
        for number in [0, 19_000, 19_999, 1 << 29] {
            assert!(policies.register::<Verified>(number).is_err());
        }
        // Emulate independent libraries registering the same tag for several
        // hosts. Even a conflicting registration cannot shadow a real field.
        policies.register::<Verified>(1).unwrap();
        policies.register::<Verified>(15).unwrap();
        policies.register::<Verified>(180).unwrap();
        policies.register::<Unchecked>(180).unwrap();
        policies.register::<Unchecked>(180).unwrap();
        policies.register::<GroupLikeType>(180).unwrap();
        policies.install().unwrap();
        assert!(protobuf::RustOutUtf8Extensions::default()
            .install()
            .is_err());

        let invalid = field(180, &[0xff]);
        assert!(Verified::parse(&invalid).is_err());
        assert!(Unchecked::parse(&invalid).is_err());
        assert!(Verified::parse(&group(201, &invalid)).is_err());
        nested_extension_policy();
    }

    let invalid = field(133, &[0xff]);
    let valid = field(133, "café".as_bytes());
    let checked = cfg!(feature = "registered-extensions");
    // The same declared string extension number verifies in Edition 2023
    // and remains permissive with the proto2-equivalent file options.
    assert_eq!(Verified::parse(&invalid).is_err(), checked);
    assert_eq!(Verified::parse(&field(27, &invalid)).is_err(), checked);
    assert_eq!(
        Verified::parse(&[valid.clone(), invalid.clone()].concat()).is_err(),
        checked
    );
    assert_eq!(
        Unchecked::parse(&invalid).unwrap().serialize().unwrap(),
        invalid
    );
    assert!(Verified::parse(&valid[..valid.len() - 1]).is_err());

    // Ordinary bytes, mismatched wire types, unchecked bytes extensions,
    // unregistered tags and opaque unknown groups all keep their wire data.
    for wire in [
        valid,
        field(15, &[0xff]),
        field(1, &[0xff]),
        vec![0xa8, 0x08, 1], // field 133, varint
        field(134, &[0xff]),
        field(135, &[0xff]),
        group(181, &invalid),
    ] {
        let source = Verified::parse(&wire).unwrap();
        let mut copy = Verified::new();
        copy.merge_from(&source);
        assert_eq!(copy.serialize().unwrap(), wire);
    }
}

#[cfg(feature = "registered-extensions")]
fn nested_extension_policy() {
    use crate::extension_policy::{host::Child, Host};
    let invalid = field(101, &[0xff]);
    assert!(Child::parse(&invalid).is_err());
    assert!(Host::parse(&field(1, &invalid)).is_err());
    assert_eq!(Host::parse(&invalid).unwrap().serialize().unwrap(), invalid);
    let valid = [field(101, b""), field(101, "café".as_bytes())].concat();
    assert_eq!(Child::parse(&valid).unwrap().serialize().unwrap(), valid);
    assert!(Child::parse(&[valid, invalid].concat()).is_err());
    let unchecked = field(102, &[0xff]);
    assert_eq!(
        Child::parse(&unchecked).unwrap().serialize().unwrap(),
        unchecked
    );
}
