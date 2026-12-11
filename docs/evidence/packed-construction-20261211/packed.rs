// Append this file to the proof consumer's generated modules, allocator and clock.
fn p_ids(n: i64) -> p::Ids {
    let mut m = p::Ids::new();
    m.set_ids(0..n);
    m
}

fn r_ids(n: i64) -> r::Ids {
    r::Ids {
        ids: (0..n).collect(),
    }
}

fn p_rpc() -> p::Rpc {
    let mut m = p::Rpc::new();
    m.set_id(42);
    m.set_method("List");
    m.set_path("/v1/items");
    m.set_ids(0..8);
    m
}

fn r_rpc() -> r::Rpc {
    r::Rpc {
        id: 42,
        method: "List".into(),
        path: "/v1/items".into(),
        ids: (0..8).collect(),
        ..Default::default()
    }
}

fn verify() {
    assert_eq!(p_rpc().serialize().unwrap(), r_rpc().encode_to_vec());
    for n in [0, 1, 8, 16, 256] {
        let bytes = r_ids(n).encode_to_vec();
        let ours = p_ids(n);
        assert_eq!(ours.serialize().unwrap(), bytes);
        assert_eq!(ours.serialize().unwrap(), bytes);
        let mut decoded = p::Ids::parse(&bytes).unwrap();
        let mut other = r::Ids::decode(bytes.as_slice()).unwrap();
        assert_eq!(decoded.ids().iter().collect::<Vec<_>>(), other.ids);
        assert_eq!(decoded.serialize().unwrap(), bytes);
        let cloned = decoded.clone();
        for x in [-1, 128, i64::MIN, i64::MAX] {
            decoded.ids_mut().push(x);
            other.ids.push(x);
            assert_eq!(decoded.serialize().unwrap(), other.encode_to_vec());
        }
        assert_eq!(cloned.serialize().unwrap(), bytes);
        let values = [-1, 0, 128, 3, 16384];
        decoded.set_ids(values);
        assert_eq!(decoded.ids().iter().collect::<Vec<_>>(), values);
        assert_eq!(
            r::Ids::decode(decoded.serialize().unwrap().as_slice())
                .unwrap()
                .ids,
            values
        );
        decoded.set_ids([]);
        assert!(decoded.serialize().unwrap().is_empty());
    }
    let mut multi = r_ids(8).encode_to_vec();
    multi.extend_from_within(..);
    assert_eq!(
        p::Ids::parse(&multi).unwrap().serialize().unwrap(),
        r::Ids::decode(multi.as_slice()).unwrap().encode_to_vec()
    );
    assert!(p::Ids::parse(&[10, 1, 128]).is_err());
    assert!(r::Ids::decode(&[10, 1, 128][..]).is_err());
}

// One indirect dispatch per window, never per operation. Start Callgrind
// here so generation, correctness checks and warmup stay outside its counts.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn packed_window(iters: u64, run: &mut dyn FnMut(u64)) {
    run(iters);
    black_box(());
}

fn measure<T>(iters: u64, mut op: impl FnMut() -> T) {
    let mut run = |n| {
        for _ in 0..n {
            drop(black_box(op()));
        }
    };
    run(2048);
    let start = cpu_ns();
    let wall = std::time::Instant::now();
    #[cfg(feature = "allocations")]
    count::start();
    packed_window(iters, &mut run);
    #[cfg(feature = "allocations")]
    let (calls, bytes) = count::stop();
    let elapsed = wall.elapsed().as_nanos();
    let cpu = cpu_ns() - start;
    #[cfg(feature = "allocations")]
    println!("{cpu},{elapsed},{calls},{bytes}");
    #[cfg(not(feature = "allocations"))]
    println!("{cpu},{elapsed},,");
}

fn main() {
    let a = std::env::args().collect::<Vec<_>>();
    let (peer, case, n, iters) = (
        a[1].as_str(),
        a[2].as_str(),
        a[3].parse::<i64>().unwrap(),
        a[4].parse::<u64>().unwrap(),
    );
    verify();
    let mut bytes = r_ids(n).encode_to_vec();
    if case == "segments" {
        bytes.extend_from_within(..);
    }
    let p = p::Ids::parse(&bytes).unwrap();
    let r = r::Ids::decode(bytes.as_slice()).unwrap();
    assert_eq!(p.ids().iter().collect::<Vec<_>>(), r.ids);
    assert_eq!(p.serialize().unwrap(), r.encode_to_vec());
    match (peer, case) {
        ("pbrs", "set") => measure(iters, || p_ids(n)),
        ("prost", "set") => measure(iters, || r_ids(n)),
        ("pbrs", "replace") => measure(iters, || {
            let mut m = p_ids(n);
            black_box(&m);
            m.set_ids(1..=n);
            m
        }),
        ("prost", "replace") => measure(iters, || {
            let mut m = r_ids(n);
            black_box(&m);
            m.ids = (1..=n).collect();
            m
        }),
        ("pbrs", "push") => measure(iters, || {
            let mut m = p::Ids::new();
            m.ids_mut().push(n);
            m
        }),
        ("prost", "push") => measure(iters, || {
            let mut m = r::Ids::default();
            m.ids.push(n);
            m
        }),
        ("pbrs", "rpc") => measure(iters, p_rpc),
        ("prost", "rpc") => measure(iters, r_rpc),
        ("pbrs", "first") => measure(iters, || p_ids(n).serialize().unwrap()),
        ("prost", "first") => measure(iters, || r_ids(n).encode_to_vec()),
        ("pbrs", "cached") => measure(iters, || black_box(&p).serialize().unwrap()),
        ("prost", "cached") => measure(iters, || black_box(&r).encode_to_vec()),
        ("pbrs", "parse" | "segments") => {
            measure(iters, || p::Ids::parse(black_box(&bytes)).unwrap())
        }
        ("prost", "parse" | "segments") => measure(iters, || {
            r::Ids::decode(black_box(bytes.as_slice())).unwrap()
        }),
        ("pbrs", "read") => measure(iters, || {
            p::Ids::parse(black_box(&bytes))
                .unwrap()
                .ids()
                .iter()
                .sum::<i64>()
        }),
        ("prost", "read") => measure(iters, || {
            r::Ids::decode(black_box(bytes.as_slice()))
                .unwrap()
                .ids
                .iter()
                .sum::<i64>()
        }),
        ("pbrs", "append") => measure(iters, || {
            let mut m = p::Ids::parse(black_box(&bytes)).unwrap();
            m.ids_mut().push(333);
            m.serialize().unwrap()
        }),
        ("prost", "append") => measure(iters, || {
            let mut m = r::Ids::decode(black_box(bytes.as_slice())).unwrap();
            m.ids.push(333);
            m.encode_to_vec()
        }),
        _ => panic!("unknown workload"),
    }
}
