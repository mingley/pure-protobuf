use pbrs::rt::Bytes;
use std::sync::Arc;

// Overwrite a scalar repeatedly to vary frame size without another retained field.
// The final packed run is field 6 on Rpc, with the single ID 7.
fn envelope(n: usize) -> Vec<u8> {
    let mut bytes = [8, 1].repeat((n - 5) / 2);
    if n % 2 == 0 {
        bytes.extend([8, 128, 1]);
    } else {
        bytes.extend([8, 1]);
    }
    bytes.extend([50, 1, 7]);
    assert_eq!(bytes.len(), n);
    bytes
}

fn retention(n: usize) {
    let owner: Arc<[u8]> = envelope(n).into();
    let original = Arc::downgrade(&owner);
    let native = p::Rpc::parse_bytes(Bytes::from_owner(owner)).unwrap();
    let after_parse = original.upgrade().is_some();
    assert!(native.ids().iter().eq([7]));
    let after_read = original.upgrade().is_some();
    let canonical = native.serialize().unwrap();
    drop(native);
    assert!(original.upgrade().is_none());
    let owner: Arc<[u8]> = envelope(n).into();
    let original = Arc::downgrade(&owner);
    let peer = r::Rpc::decode(Bytes::from_owner(owner)).unwrap();
    assert!(original.upgrade().is_none());
    assert_eq!(peer.ids, [7]);
    assert_eq!(peer.encode_to_vec(), canonical);
    println!("[{after_parse},{after_read}]");
}

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let peer = args[1].as_str();
    let case = args[2].as_str();
    let n = args[3].parse().unwrap();
    let iters = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|s| s == "tails");
    if peer == "owner" {
        return retention(n);
    }
    if peer == "clock" {
        return run(iters, tails, || black_box(0));
    }
    if case == "frame" {
        let bytes = Bytes::from(envelope(n));
        let source = bytes.clone();
        let sum = |id: i64, value: i64| id.wrapping_add(value);
        let a = || {
            let msg = p::Rpc::parse_bytes(black_box(&source).clone()).unwrap();
            msg.ids().iter().fold(msg.id(), sum)
        };
        let b = || {
            let msg = r::Rpc::decode(black_box(&source).clone()).unwrap();
            msg.ids.iter().copied().fold(msg.id, sum)
        };
        assert_eq!(a(), b());
        return match peer {
            "pbrs" => run(iters, tails, a),
            "prost" => run(iters, tails, b),
            _ => panic!("unknown peer"),
        };
    }

    let (mode, layout) = case.split_at(5);
    let ids = input("blend", n);
    let bytes = Bytes::from(segments(&ids.ids, layout));
    let source = bytes.clone();
    let canonical = ids.encode_to_vec();
    for native in [
        p::Ids::parse(&bytes).unwrap(),
        p::Ids::parse_bytes(source.clone()).unwrap(),
    ] {
        assert_eq!(native.ids().iter().collect::<Vec<_>>(), ids.ids);
        assert_eq!(native.serialize().unwrap(), canonical);
    }
    for msg in [
        r::Ids::decode(bytes.as_ref()).unwrap(),
        r::Ids::decode(source.clone()).unwrap(),
    ] {
        assert_eq!(msg.ids, ids.ids);
        assert_eq!(msg.encode_to_vec(), canonical);
    }
    let mut truncated = bytes.to_vec();
    truncated.extend_from_slice(&[10, 1, 128, 10, 1, 1]);
    assert!(p::Ids::parse_bytes(truncated.clone().into()).is_err());
    assert!(r::Ids::decode(Bytes::from(truncated)).is_err());

    let a = |msg: p::Ids| msg.ids().iter().fold(0, i64::wrapping_add);
    let b = |msg: r::Ids| msg.ids.iter().copied().fold(0, i64::wrapping_add);
    match (mode, peer) {
        ("slice", "pbrs") => run(iters, tails, || {
            a(p::Ids::parse(black_box(bytes.as_ref())).unwrap())
        }),
        ("slice", "prost") => run(iters, tails, || {
            b(r::Ids::decode(black_box(bytes.as_ref())).unwrap())
        }),
        ("share", "pbrs") => run(iters, tails, || {
            a(p::Ids::parse_bytes(black_box(&source).clone()).unwrap())
        }),
        ("share", "prost") => run(iters, tails, || {
            b(r::Ids::decode(black_box(&source).clone()).unwrap())
        }),
        _ => panic!("unknown case"),
    }
}
