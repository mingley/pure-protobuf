// Append to a scratch copy of tests/repeated_storage.rs to use its allocation counter.
#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn one_byte_int32_read_clone_append() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    let mut first_read_requests = 0;
    for byte in 0..=127_u8 {
        let wire = [0xda, 4, 1, byte];
        let value = i32::from(byte);
        for message in [
            TestAllTypesProto3::parse(&wire)?,
            TestAllTypesProto3::parse_bytes(Bytes::copy_from_slice(&wire))?,
        ] {
            let read = || black_box(&message).packed_int32().iter().eq([value]);
            let (correct, calls) = measure(read);
            first_read_requests += calls;
            assert!(correct);
            assert_eq!(measure(read), (true, 0));
            let mut copy = message.clone();
            assert!(copy.packed_int32().iter().eq([value]));
            copy.packed_int32_mut().push(300);
            assert_eq!(copy.serialize()?, [0xda, 4, 3, byte, 0xac, 2]);
            assert_eq!(message.serialize()?, wire);
            assert!(message.packed_int32().iter().eq([value]));
        }
    }
    for byte in 128..=255_u8 {
        let wire = [0xda, 4, 1, byte, 8, 1];
        assert!(TestAllTypesProto3::parse(&wire).is_err());
        assert!(TestAllTypesProto3::parse_bytes(Bytes::copy_from_slice(&wire)).is_err());
    }
    eprintln!("Requests on 256 first reads = {first_read_requests}");
    Ok(())
}
