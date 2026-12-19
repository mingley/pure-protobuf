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
#[expect(
    clippy::disallowed_methods,
    reason = "inspect the synchronous build outputs"
)]
fn descriptor_sets_are_only_emitted_for_build_time_registration() -> std::io::Result<()> {
    let out = std::path::Path::new(env!("OUT_DIR"));
    let mapping = include_str!(concat!(env!("OUT_DIR"), "/crate_mapping.txt"));
    let registered = cfg!(feature = "registered-extensions");
    let mut merged = Vec::new();
    // Each mapping entry names a module, its input count (one) and the input.
    for module in mapping.lines().step_by(3) {
        let module = module.strip_prefix("crate::").unwrap();
        let file = out.join("bindings").join(module).join("schema.fds");
        assert_eq!(file.is_file(), registered, "{module}");
        if registered {
            let schema = std::fs::read(file)?;
            assert!(!schema.is_empty(), "{module}");
            merged.extend(schema);
        }
    }
    let file = out.join("schemas.fds");
    assert_eq!(file.is_file(), registered);
    if registered {
        assert!(!merged.is_empty());
        assert_eq!(merged, std::fs::read(file)?);
    }
    Ok(())
}

#[test]
fn extension_policy_is_scoped_to_the_generated_message_and_field() {
    #[cfg(any(feature = "registered-extensions", feature = "embedded-extensions"))]
    {
        use crate::test_messages_edition2023_rust_proto::test_all_types_edition2023::GroupLikeType;
        let mut policies = protobuf::RustOutUtf8Extensions::default();
        #[cfg(feature = "formats")]
        check_compiled_extensions(&mut policies);
        #[cfg(feature = "embedded-extensions")]
        {
            crate::upstream::register(&mut policies);
            register_imported_extensions(&mut policies);
        }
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
    let checked = cfg!(any(
        feature = "registered-extensions",
        feature = "embedded-extensions"
    ));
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
#[test]
fn manual_registration_respects_compiled_extensions() {
    use crate::extension_policy::{host::Child, Host};
    let mut policies = protobuf::RustOutUtf8Extensions::default();
    // Host has no verified extensions. Child has both kinds.
    assert!(policies.register::<Host>(101).is_err()); // Unchecked string.
    assert!(policies.register::<Host>(102).is_err()); // Bytes.
    assert!(policies.register::<Host>(103).is_err()); // Imported bytes.
    assert!(policies.register::<Child>(102).is_err());
    policies.register::<Child>(101).unwrap(); // Already verified.
    policies.register::<Host>(104).unwrap(); // No declaration.
    policies.register::<Child>(104).unwrap();
}

// The formats profile combines prepared MiniTables with runtime reflection.
#[cfg(feature = "formats")]
fn check_compiled_extensions(policies: &mut protobuf::RustOutUtf8Extensions) {
    use crate::extension_policy::{
        __unstable::IMPORTED_EXTENSION_DESCRIPTOR_INFO as ROOT, host::Child, Host,
    };
    let pool = protobuf::DescriptorPool::from_rust_out(&[&ROOT]).unwrap();
    // Start with no runtime registrations. A stale declaration for bytes on
    // Host or unchecked text on Child must not publish the extra tag 104.
    let mut stale = pool.clone();
    for (name, number) in [("policy_test.Host", 103), ("policy_test.Host.Child", 102)] {
        let mut host = (*pool.get_message(name).unwrap()).clone();
        let mut extra = host.fields.remove(&101).unwrap();
        extra.number = 104;
        extra.utf8_validate = true;
        host.fields.insert(104, extra);
        let field = host.fields.get_mut(&number).unwrap();
        field.field_type = protobuf::FieldType::String;
        field.utf8_validate = true;
        stale.register_message(host);
    }
    assert!(policies.register_from_pool::<Host>(&stale).is_err());
    assert!(policies.register_from_pool::<Child>(&stale).is_err());

    // A separate library can still add an undeclared verified tag.
    let mut external = protobuf::DescriptorPool::new();
    let mut host = (*pool.get_message("policy_test.Host").unwrap()).clone();
    let mut added = host.fields.remove(&101).unwrap();
    added.number = 105;
    added.utf8_validate = true;
    host.fields.insert(105, added);
    external.register_message(host);
    assert_eq!(policies.register_from_pool::<Host>(&external), Ok(1));

    // Tag 103 is bytes on Host but a verified string on its nested Child.
    assert_eq!(policies.register_from_pool::<Host>(&pool), Ok(0));
    let mut partial = pool.clone();
    let mut child = (*pool.get_message("policy_test.Host.Child").unwrap()).clone();
    let mut imported = child.fields.remove(&103).unwrap();
    partial.register_message(child.clone());
    assert_eq!(policies.register_from_pool::<Child>(&partial), Ok(1));

    // The missing declaration above must not hide the compiled check.
    // A rejected pool must also leave the new tag 104 opaque after install.
    let mut stale = pool.clone();
    let mut extra = child.fields.remove(&101).unwrap();
    extra.number = 104;
    child.fields.insert(104, extra);
    imported.utf8_validate = false;
    for ty in [protobuf::FieldType::String, protobuf::FieldType::Bytes] {
        imported.field_type = ty;
        child.fields.insert(103, imported.clone());
        stale.register_message(child.clone());
        assert!(policies.register_from_pool::<Child>(&stale).is_err());
    }
    assert_eq!(policies.register_from_pool::<Child>(&pool), Ok(2));
}

#[cfg(feature = "embedded-extensions")]
fn register_imported_extensions(policies: &mut protobuf::RustOutUtf8Extensions) {
    use crate::extension_policy::{
        __unstable::IMPORTED_EXTENSION_DESCRIPTOR_INFO as ROOT, host::Child, Host,
    };
    // The root imports the host. Do not pass a separate descriptor set.
    let pool = protobuf::DescriptorPool::from_rust_out(&[&ROOT, &ROOT]).unwrap();
    // Simulate verified declarations built against an older, wider range.
    // The first tag fits, the second is exactly at the new exclusive end.
    let mut stale = pool.clone();
    let mut host = (*pool.get_message("policy_test.Host").unwrap()).clone();
    host.extension_ranges = vec![(101, 103)];
    host.fields.get_mut(&101).unwrap().utf8_validate = true;
    let imported = host.fields.get_mut(&103).unwrap();
    imported.field_type = protobuf::FieldType::String;
    imported.utf8_validate = true;
    stale.register_message(host);
    assert!(policies.register_from_pool::<Host>(&stale).is_err());
    // A second library knows only the opaque tag 103. Even with the
    // correct range, a conflicting pool must not turn tag 103 into text
    // or publish its earlier verified tag 101 before discovering the error.
    let mut partial = pool.clone();
    let mut bytes = (*pool.get_message("policy_test.Host").unwrap()).clone();
    bytes.fields.remove(&101);
    partial.register_message(bytes);
    let mut valid_range = (*stale.get_message("policy_test.Host").unwrap()).clone();
    valid_range.extension_ranges = vec![(101, 201)];
    stale.register_message(valid_range);
    type Alias = Host;
    assert_eq!(policies.register_from_pool::<Host>(&partial), Ok(0));
    assert!(policies.register_from_pool::<Alias>(&stale).is_err());
    assert_eq!(policies.register_from_pool::<Host>(&pool), Ok(0));
    assert!(policies.register::<Host>(101).is_err()); // Unchecked string.
    assert!(policies.register::<Host>(103).is_err()); // Bytes.

    // Without compiled declarations, either runtime source can go first.
    #[cfg(not(feature = "registered-extensions"))]
    {
        let mut reverse = protobuf::RustOutUtf8Extensions::default();
        assert_eq!(reverse.register_from_pool::<Host>(&stale), Ok(2));
        assert!(reverse.register_from_pool::<Host>(&partial).is_err());
        assert_eq!(reverse.register_from_pool::<Host>(&stale), Ok(2));
        let mut manual = protobuf::RustOutUtf8Extensions::default();
        manual.register::<Alias>(101).unwrap();
        assert_eq!(manual.register_from_pool::<Host>(&partial), Ok(0));
        assert!(manual.register_from_pool::<Host>(&pool).is_err());
    }

    // After installation nested_extension_policy checks that both 101 and
    // 103 still carry opaque bytes on Host, and verifies both on Child.
    assert_eq!(policies.register_from_pool::<Child>(&pool), Ok(2));
    assert_eq!(policies.register_from_pool::<Child>(&pool), Ok(2));
    assert!(policies.register_from_pool::<Verified>(&pool).is_err());
}

#[cfg(any(feature = "registered-extensions", feature = "embedded-extensions"))]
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
    let imported = field(103, &[0xff]);
    assert!(Child::parse(&imported).is_err());
    let valid = field(103, "café".as_bytes());
    assert_eq!(Child::parse(&valid).unwrap().serialize().unwrap(), valid);
    let unknown = field(104, &[0xff]);
    assert_eq!(Host::parse(&unknown).unwrap().serialize().unwrap(), unknown);
    assert_eq!(
        Child::parse(&unknown).unwrap().serialize().unwrap(),
        unknown
    );
    #[cfg(feature = "formats")]
    assert!(Host::parse(&field(105, &[0xff])).is_err());
    assert!(Host::parse(&field(1, &imported)).is_err());
    assert_eq!(
        Host::parse(&imported).unwrap().serialize().unwrap(),
        imported
    );
}
