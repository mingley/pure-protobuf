// Linked into the pinned generated consumer by build.sh.
fn fixture(ids: &[i32], bytes: usize) -> r::Rpc32 {
    r::Rpc32 {
        ids: ids.to_vec(),
        extra: vec![42; bytes].into(),
        ..Default::default()
    }
}

// A weak observer sees the backing allocation, even when the input is a slice.
fn live() {
    use std::sync::Arc;
    println!("input backing   field   policy   parse   cloned   edited   cleared");
    for width in [1018, 1019, 4095, 4096] {
        let message = fixture(&[1], width);
        let wire = message.encode_to_vec();
        let len = width + 6; // field 6 (3 bytes), field 9 tag and two-byte length
        assert_eq!(wire.len(), len);
        for capacity in [len, 65536] {
            let owner = || {
                let mut storage = wire.clone();
                storage.resize(capacity, 0);
                let root: Arc<[u8]> = storage.into();
                let weak = Arc::downgrade(&root);
                (Bytes::from_owner(root).slice(..len), weak)
            };
            macro_rules! verify {
                ($ty:ident, $selected:expr) => {{
                    let (input, root) = owner();
                    let retained = || usize::from(root.upgrade().is_some()) * capacity;
                    let extra = input[6..].as_ptr();
                    let mut original = p::$ty::parse_bytes(input).unwrap();
                    let parsed = retained();
                    let shares = $selected || width >= 4096;
                    assert_eq!(original.extra().as_ptr() == extra, shares);
                    let mut copy = original.clone();
                    original.set_extra(&[][..]);
                    drop(original);
                    let cloned = retained();
                    assert_eq!(copy.serialize().unwrap(), wire);
                    copy.ids_mut().push(99);
                    let edited = retained();
                    assert_eq!(copy.serialize().unwrap(), fixture(&[1, 99], width).encode_to_vec());
                    copy.set_extra(&[][..]);
                    let cleared = retained();
                    assert!(copy.ids().iter().eq([1, 99]));
                    assert!(copy.extra().is_empty());
                    let early = if shares || len <= 1024 { capacity } else { 0 };
                    assert_eq!([parsed, cloned, edited, cleared],
                               [early, early, usize::from(shares) * capacity, 0]);
                    println!("{len:5} {capacity:7} {width:7} {:>8} {parsed:7} {cloned:8} {edited:8} {cleared:9}", stringify!($ty));
                }};
            }
            verify!(Rpc32, false);
            verify!(Selected, true);
            let (input, root) = owner();
            let mut copy = r::Rpc32::decode(input).unwrap();
            assert_eq!(copy, message);
            assert!(root.upgrade().is_some());
            copy.ids.push(99);
            assert!(root.upgrade().is_some());
            copy.extra = Bytes::new();
            assert!(root.upgrade().is_none());
            let (input, root) = owner();
            let extra = p::Selected::parse_bytes(input).unwrap().extra_shared();
            assert!(root.upgrade().is_some());
            let detached = extra.into_vec();
            assert!(root.upgrade().is_none());
            assert_eq!(&detached[..], &message.extra[..]);
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    if peer == "live" {
        return live();
    }
    if peer == "check" {
        println!(
            "pbrs Rpc32 {} Selected {}, Prost Rpc32 {} Selected {}",
            size_of::<p::Rpc32>(),
            size_of::<p::Selected>(),
            size_of::<r::Rpc32>(),
            size_of::<r::Selected>()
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
    let selected = strip(&mut mode, "selected");
    assert_eq!(selected, shape == "selected");
    let shared = strip(&mut mode, "share");
    let ids: Vec<_> = (1..=n as i32).collect();
    let width = if strip(&mut mode, "edge") {
        1024 - (5 + n)
    } else if strip(&mut mode, "over") {
        1025 - (5 + n)
    } else if strip(&mut mode, "below") {
        4095
    } else if strip(&mut mode, "at") {
        4096
    } else if strip(&mut mode, "large") {
        65536 - (6 + n)
    } else {
        0
    };
    assert!(n < 127 && (width == 0 || n > 0));
    let mut rpc = fixture(&ids, width);
    if strip(&mut mode, "full") {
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
    let canonical = rpc.encode_to_vec();
    rpc.ids.push(99);
    let edited = rpc.encode_to_vec();
    let input = if strip(&mut mode, "split") {
        assert_eq!(n, 16);
        Bytes::from(
            ids.chunks_exact(2)
                .flat_map(|pair| [0x32, 2, pair[0] as u8, pair[1] as u8])
                .collect::<Vec<_>>(),
        )
    } else {
        Bytes::from(canonical.clone())
    };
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
        "selected" => compare!(Selected),
        _ => panic!("unknown shape"),
    }
}
