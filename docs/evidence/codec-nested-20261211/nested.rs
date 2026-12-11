fn p_node(depth: i32) -> p::Node {
    let mut n = p::Node::new();
    n.set_n(depth);
    if depth > 1 {
        n.set_child(p_node(depth - 1));
    }
    n
}

fn r_node(depth: i32) -> r::Node {
    r::Node {
        n: depth,
        child: (depth > 1).then(|| Box::new(r_node(depth - 1))),
    }
}

fn p_env() -> p::Envelope {
    let mut meta = p::Meta::new();
    meta.set_id(7);
    meta.set_ts(1_700_000_000);
    meta.set_trace("abc123");
    let mut m = p::Envelope::new();
    m.set_meta(meta);
    m.set_body("hello body");
    m
}

fn r_env() -> r::Envelope {
    r::Envelope {
        meta: Some(r::Meta {
            id: 7,
            ts: 1_700_000_000,
            trace: "abc123".into(),
        }),
        body: "hello body".into(),
    }
}

fn measure<T>(iters: u64, f: impl Fn() -> T) {
    for _ in 0..iters / 10 {
        drop(black_box(f()));
    }
    #[cfg(feature = "allocations")]
    count::start();
    let start = cpu_ns();
    let wall = std::time::Instant::now();
    for _ in 0..iters {
        drop(black_box(f()));
    }
    let elapsed = wall.elapsed().as_nanos();
    let cpu = cpu_ns() - start;
    #[cfg(feature = "allocations")]
    {
        let (calls, bytes) = count::stop();
        println!("{cpu},{elapsed},{calls},{bytes}");
    }
    #[cfg(not(feature = "allocations"))]
    println!("{cpu},{elapsed},,");
}

fn main() {
    let mut a = std::env::args().skip(1);
    let case = a.next().unwrap();
    let backend = a.next().unwrap();
    let iters = a.next().unwrap().parse::<u64>().unwrap();
    assert!(iters > 0 && a.next().is_none());
    let depth = match case.as_str() {
        "node1" => 1,
        "node8" => 8,
        _ => 4,
    };
    let reference = r_node(depth);
    let wire = reference.encode_to_vec();
    let p = p_node(depth);
    assert_eq!(p.serialize().unwrap(), wire);
    assert_eq!(touch_p_node(&p), touch_r_node(&reference));
    assert_eq!(p_env().serialize().unwrap(), r_env().encode_to_vec());
    let mut updated = p.clone();
    updated.child_mut().set_n(99);
    assert_eq!(updated.child().n(), 99);
    updated.clear_child();
    assert!(!updated.has_child());
    updated.set_child(p_node(2));
    assert_eq!(updated.child().child().n(), 1);
    assert_eq!(p.serialize().unwrap(), wire);
    let duplicate = b"\x08\x01\x12\x02\x08\x04\x12\x02\x08\x03";
    let input = if case == "duplicate" {
        duplicate.as_slice()
    } else {
        wire.as_slice()
    };
    let shared = prost::bytes::Bytes::copy_from_slice(input);
    let parsed = p::Node::parse(input).unwrap();
    let decoded = r::Node::decode(input).unwrap();
    assert_eq!(touch_p_node(&parsed), touch_r_node(&decoded));
    let forwarded = p::Node::parse_bytes(shared.clone())
        .unwrap()
        .serialize()
        .unwrap();
    assert_eq!(r::Node::decode(forwarded.as_slice()).unwrap(), decoded);
    if case == "duplicate" {
        assert_eq!(parsed.child().n(), 3);
    }
    macro_rules! pair {
        ($p:expr, $r:expr) => {
            match backend.as_str() {
                "pbrs" => measure(iters, || $p),
                "prost" => measure(iters, || $r),
                _ => panic!("unknown backend"),
            }
        };
    }
    match case.as_str() {
        "node1" | "node4" | "node8" => pair!(p_node(black_box(depth)), r_node(black_box(depth))),
        "envelope" => pair!(p_env(), r_env()),
        "parse4" => pair!(
            p::Node::parse(black_box(input)).unwrap(),
            r::Node::decode(black_box(input)).unwrap()
        ),
        "read4" | "duplicate" => pair!(
            touch_p_node(&p::Node::parse(black_box(input)).unwrap()),
            touch_r_node(&r::Node::decode(black_box(input)).unwrap())
        ),
        "forward4" => pair!(
            p::Node::parse_bytes(black_box(shared.clone()))
                .unwrap()
                .serialize()
                .unwrap(),
            r::Node::decode(black_box(shared.clone()))
                .unwrap()
                .encode_to_vec()
        ),
        _ => panic!("unknown case"),
    }
}
