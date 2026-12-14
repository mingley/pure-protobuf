// The surrounding harness supplies both generated modules and exercise().
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    if peer == "check" {
        println!(
            "pbrs Rpc32 {} Ids32 {}, prost Rpc32 {} Ids32 {}",
            size_of::<p::Rpc32>(),
            size_of::<p::Ids32>(),
            size_of::<r::Rpc32>(),
            size_of::<r::Ids32>()
        );
        return;
    }
    let shape = args[2].as_str();
    let mut mode = args[3].as_str();
    let n: usize = args[4].parse().unwrap();
    let iters = args[5].parse().unwrap();
    let tails = args.get(6).is_some_and(|s| s == "tails");
    if peer == "clock" {
        return run(iters, tails, || black_box(0));
    }

    let shared = strip(&mut mode, "share");
    let frame = if strip(&mut mode, "edge") {
        1024
    } else if strip(&mut mode, "over") {
        1025
    } else if strip(&mut mode, "large") {
        65536
    } else {
        0
    };
    let full = strip(&mut mode, "full");
    let split = strip(&mut mode, "split");
    let present = strip(&mut mode, "present");
    let ids: Vec<_> = (0..n).map(|i| (i % 127 + 1) as i32).collect();
    let mut rpc = r::Rpc32 {
        ids: ids.clone(),
        ..Default::default()
    };
    if full {
        assert_eq!(shape, "rpc");
        rpc.id = 7;
        rpc.method = "GET".into();
        rpc.path = "/home".into();
        rpc.user = "user".into();
        rpc.meta = Some(r::Meta {
            id: 8,
            ts: 9,
            trace: "local".into(),
        });
        rpc.tags.push("a".into());
        rpc.headers.insert("key".into(), "value".into());
        rpc.extra = vec![1, 2, 3].into();
    }
    if frame != 0 {
        assert_eq!(shape, "rpc");
        // One-byte tag, then a two- or three-byte length for field 9.
        let header = if frame == 65536 { 4 } else { 3 };
        rpc.extra = vec![42; frame - rpc.encoded_len() - header].into();
        assert_eq!(rpc.encoded_len(), frame);
    }
    let canonical = rpc.encode_to_vec();
    rpc.ids.push(99);
    let edited = rpc.encode_to_vec();
    // Independent expected bytes for both shapes, before and after appending.
    if !full && frame == 0 {
        assert!(n < 127);
        let mut wire = Vec::new();
        if n != 0 {
            wire.extend([0x32, n as u8]);
            wire.extend(ids.iter().map(|&n| n as u8));
        }
        assert_eq!(canonical, wire);
        assert_eq!(r::Ids32 { ids: ids.clone() }.encode_to_vec(), wire);
        let mut changed = vec![0x32, (n + 1) as u8];
        changed.extend(ids.iter().map(|&n| n as u8));
        changed.push(99);
        assert_eq!(edited, changed);
        assert_eq!(r::Ids32 { ids: rpc.ids }.encode_to_vec(), edited);
    }
    let wire = if split {
        assert!(!full && n == 16);
        ids.chunks_exact(2)
            .flat_map(|pair| [0x32, 2, pair[0] as u8, pair[1] as u8])
            .collect()
    } else if present {
        assert!(!full && n == 0);
        vec![0x32, 0]
    } else {
        canonical.clone()
    };
    let input = Bytes::from(wire);
    macro_rules! compare {
        ($ty:ident) => {{
            match peer {
                "pbrs" => exercise(
                    mode,
                    input,
                    &canonical,
                    &edited,
                    &ids,
                    iters,
                    tails,
                    |b| {
                        if shared {
                            p::$ty::parse_bytes(black_box(b.clone())).unwrap()
                        } else {
                            p::$ty::parse(black_box(b.as_ref())).unwrap()
                        }
                    },
                    |m| m.ids().iter().map(i64::from).sum(),
                    |m| m.serialize().unwrap(),
                    |m| m.ids_mut().push(99),
                ),
                "prost" => exercise(
                    mode,
                    input,
                    &canonical,
                    &edited,
                    &ids,
                    iters,
                    tails,
                    |b| {
                        if shared {
                            r::$ty::decode(black_box(b.clone())).unwrap()
                        } else {
                            r::$ty::decode(black_box(b.as_ref())).unwrap()
                        }
                    },
                    |m| m.ids.iter().copied().map(i64::from).sum(),
                    |m| m.encode_to_vec(),
                    |m| m.ids.push(99),
                ),
                _ => panic!("unknown peer"),
            }
        }};
    }
    match shape {
        "rpc" => compare!(Rpc32),
        "ids" => compare!(Ids32),
        _ => panic!("unknown shape"),
    }
}
