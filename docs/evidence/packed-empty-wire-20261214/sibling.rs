// Append to a scratch copy of tests/repeated_storage.rs to reuse its allocator.
#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn empty_run_with_a_populated_sibling() {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::{Parse, Serialize};

    for count in [1, 32_766] {
        let mut wire = vec![0xda, 4, 0]; // empty packed_int32 before a scalar
        wire.extend([8, 3].repeat(count));
        for sibling in [false, true] {
            let mut message = Message::new();
            if sibling {
                message.set_packed_sfixed32([1]);
            }
            let (result, calls, bytes) =
                measure_storage(|| message.merge_bytes(black_box(&wire), 0));
            result.unwrap();
            assert_eq!(message.optional_int32(), 3);
            assert!(message.packed_int32().is_empty());
            assert!(message.packed_sfixed32().iter().eq(sibling.then_some(1)));
            println!(
                "{} sibling={sibling} requests={calls} bytes={bytes}",
                wire.len()
            );
        }
        let mut combined = vec![0x9a, 5, 4, 1, 0, 0, 0];
        combined.extend_from_slice(&wire);
        let (result, calls, bytes) = measure_storage(|| Message::parse(black_box(&combined)));
        assert_eq!(
            result.unwrap().serialize().unwrap(),
            [8, 3, 0x9a, 5, 4, 1, 0, 0, 0]
        );
        println!("{} parse requests={calls} bytes={bytes}", combined.len());
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn one_value_before_a_large_fixed_run() {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    let mut batch = Message::new();
    batch.set_packed_sfixed32(0..16_384);
    let fixed = batch.serialize().unwrap();
    let empty = [0xda, 4, 0];
    for populated in [false, true] {
        let mut ids = empty.to_vec();
        if populated {
            ids.extend([0xda, 4, 1, 7]);
        }
        let canonical = [&ids[empty.len()..], &fixed].concat();
        for first in [false, true] {
            let data = if first {
                [&ids[..], &fixed].concat()
            } else {
                [&fixed[..], &ids].concat()
            };
            let input = Bytes::from(data);
            let shared = input.clone();
            let borrowed = measure_storage(|| Message::parse(black_box(&input)));
            let owned = measure_storage(|| Message::parse_bytes(black_box(shared)));
            for (api, (result, calls, bytes)) in [("slice", borrowed), ("Bytes", owned)] {
                let message = result.unwrap();
                assert_eq!(message.serialize().unwrap(), canonical);
                assert!(message.packed_int32().iter().eq(populated.then_some(7)));
                assert!(message.packed_sfixed32().iter().eq(0..16_384));
                println!(
                    "{api} value={populated} ids_first={first} requests={calls} bytes={bytes}"
                );
            }
        }
    }
}
