// Append to a scratch copy of tests/repeated_storage.rs to reuse its allocator.
#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn prefix_storage_probe() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::PackedI64;
    use pbrs::{Parse, Serialize};

    let mut batch = Message::new();
    batch.set_packed_sfixed32(0..16_384);
    let readings = batch.serialize().unwrap();
    for (name, payload, values) in [
        ("empty", &[][..], &[][..]),
        ("one", &[7], &[7_i64]),
        ("wide", &[0xac, 2], &[300]),
        ("pair", &[7, 0], &[7, 0]),
        ("overlong", &[0x81, 0], &[1]),
        ("triple", &[7, 8, 9], &[7, 8, 9]),
    ] {
        let mut ids = PackedI64::new();
        let (result, calls, bytes) = measure_storage(|| ids.append_bytes(black_box(payload)));
        result?;
        assert!(ids.iter().eq(values));
        println!("{name} append {calls} {bytes}");

        let mut field = vec![0xda, 4, payload.len() as u8];
        field.extend_from_slice(payload);
        for (order, wire) in [
            ("first", [&field[..], &readings].concat()),
            ("last", [&readings[..], &field].concat()),
        ] {
            let (parsed, calls, bytes) = measure_storage(|| Message::parse(black_box(&wire)));
            let parsed = parsed?;
            assert!(
                parsed
                    .packed_int32()
                    .iter()
                    .map(i64::from)
                    .eq(values.iter().copied())
            );
            assert!(parsed.packed_sfixed32().iter().eq(0..16_384));
            println!("{name} {order} {calls} {bytes}");
        }
    }
    Ok(())
}
