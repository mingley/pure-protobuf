// Append to a scratch copy of tests/repeated_storage.rs to reuse its allocator.
#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn empty_wire_storage() {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::{Parse, Serialize};

    for wire in [&[][..], &[0xda, 4, 0], &[0x8a, 5, 0], &[0x92, 5, 0]] {
        let bytes = pbrs::rt::Bytes::from_static(wire);
        for shared in [false, true] {
            let (message, calls, bytes) = measure_storage(|| {
                let value = if shared {
                    Message::parse_bytes(black_box(&bytes).clone())
                } else {
                    Message::parse(black_box(wire))
                }
                .unwrap();
                assert!(value.packed_int32().is_empty());
                assert!(value.packed_fixed32().is_empty());
                assert!(value.packed_fixed64().is_empty());
                value
            });
            assert_eq!(message, Message::default());
            assert!(message.serialize().unwrap().is_empty());
            println!("{wire:02x?} shared={shared} requests={calls} bytes={bytes}");
        }
    }
}
