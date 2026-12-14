    // This check runs separately from both benchmark binaries. Rpc32 and
    // Selected have identical wire layouts and extra is the last field.
    assert!(canonical.ends_with(&[0x4a, 3, 1, 2, 3]));
    let wire = Bytes::from(canonical.clone());
    let extra = &wire[wire.len() - 3..];
    let check = |field: &[u8], shares: bool| {
        assert_eq!(field, extra);
        assert_eq!(field.as_ptr() == extra.as_ptr(), shares);
    };
    check(p::Rpc32::parse_bytes(wire.clone()).unwrap().extra(), false);
    check(p::Selected::parse_bytes(wire.clone()).unwrap().extra(), true);
    check(&r::Rpc32::decode(wire.clone()).unwrap().extra, true);
    check(&r::Selected::decode(wire.clone()).unwrap().extra, true);
    check(p::Rpc32::parse(&wire).unwrap().extra(), false);
    check(p::Selected::parse(&wire).unwrap().extra(), false);
    check(&r::Rpc32::decode(wire.as_ref()).unwrap().extra, false);
    check(&r::Selected::decode(wire.as_ref()).unwrap().extra, false);
    eprintln!("{n} IDs, {} wire bytes, payload ownership checks passed", wire.len());
