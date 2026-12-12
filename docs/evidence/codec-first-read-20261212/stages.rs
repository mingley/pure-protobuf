// Appended to the locked proof consumer's generated-type imports and counters.
const BATCH: u64 = 1024;

fn measure<T>(batches: u64, expected: u64, prepare: impl Fn() -> T, read: impl Fn(&T) -> u64) {
    let mut records = Vec::with_capacity(BATCH as usize);
    let (mut cpu, mut wall, mut checksum) = (0, 0, 0);
    #[cfg(feature = "allocations")]
    let (mut calls, mut bytes) = (0, 0);
    for batch in 0..batches + 8 {
        records.clear();
        records.extend((0..BATCH).map(|_| prepare()));
        let start = cpu_ns();
        let now = std::time::Instant::now();
        #[cfg(feature = "allocations")]
        count::start();
        let sum: u64 = records.iter().map(|m| black_box(read(black_box(m)))).sum();
        #[cfg(feature = "allocations")]
        let counts = count::stop();
        let elapsed = now.elapsed().as_nanos();
        let used = cpu_ns() - start;
        assert_eq!(sum, expected * BATCH);
        if batch >= 8 {
            cpu += used;
            wall += elapsed;
            checksum += sum;
            #[cfg(feature = "allocations")]
            {
                calls += counts.0;
                bytes += counts.1;
            }
        }
    }
    #[cfg(feature = "allocations")]
    println!("{checksum},,,{calls},{bytes}");
    #[cfg(not(feature = "allocations"))]
    println!("{checksum},{cpu},{wall},,");
    black_box((cpu, wall));
}

fn stages<T>(
    stage: &str,
    batches: u64,
    expected: u64,
    decode: impl Fn() -> T,
    root: impl Fn(&T) -> u64,
    all: impl Fn(&T) -> u64,
) {
    match stage {
        // Here T is constructed and dropped inside the measured loop.
        "root" => measure(batches, expected, || (), |_| root(black_box(&decode()))),
        "full" => measure(batches, expected, || (), |_| all(black_box(&decode()))),
        // Each fresh batch is traversed just once inside the measured loop.
        "first" => measure(batches, expected, decode, all),
        "warm" => measure(
            batches,
            expected,
            || {
                let m = decode();
                assert_eq!(black_box(all(black_box(&m))), expected);
                m
            },
            &all,
        ),
        _ => panic!("unknown stage"),
    }
}

fn tree(depth: i32) -> r::Node {
    r::Node {
        n: depth,
        child: (depth > 1).then(|| Box::new(tree(depth - 1))),
    }
}

// Attribute the first traversal independently of the timed batch loops.
#[cfg(feature = "allocations")]
fn levels<T>(mut node: &T, child: fn(&T) -> &T, value: fn(&T) -> i32) {
    assert_eq!(value(node), 8);
    for expected in (1..8).rev() {
        count::start();
        node = black_box(child(black_box(node)));
        let (calls, bytes) = count::stop();
        assert_eq!(value(node), expected);
        println!("{},{calls},{bytes}", 9 - expected);
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let prost = match args.next().unwrap().as_str() {
        "prost" => true,
        "pbrs" => false,
        _ => panic!("unknown codec"),
    };
    let case = args.next().unwrap();
    let stage = args.next().unwrap();
    let batches = args.next().unwrap().parse::<u64>().unwrap();
    assert!(batches > 0 && args.next().is_none());
    assert!(matches!(case.as_str(), "1" | "4" | "8" | "duplicate"));
    let (wire, expected) = if case == "duplicate" {
        assert_eq!(stage, "full");
        // The later child overwrites n but must keep the earlier grandchild.
        let mut wire = tree(3).encode_to_vec();
        wire.extend_from_slice(&[18, 2, 8, 7]);
        let mut expected = tree(3);
        expected.child.as_mut().unwrap().n = 7;
        (wire, expected)
    } else {
        let expected = tree(case.parse().unwrap());
        (expected.encode_to_vec(), expected)
    };
    let input = wire.as_slice();
    let parsed = p::Node::parse(input).unwrap();
    assert_eq!(r::Node::decode(input).unwrap(), expected);
    assert_eq!(
        r::Node::decode(parsed.serialize().unwrap().as_slice()).unwrap(),
        expected
    );
    let (mut actual, mut reference) = (&parsed, &expected);
    loop {
        assert_eq!(actual.n(), reference.n);
        assert_eq!(actual.has_child(), reference.child.is_some());
        let Some(next) = reference.child.as_deref() else {
            break;
        };
        actual = actual.child();
        reference = next;
    }
    assert_eq!(touch_p_node(&parsed), touch_r_node(&expected));

    #[cfg(feature = "allocations")]
    if stage == "levels" {
        assert_eq!(case, "8");
        if prost {
            levels(
                &r::Node::decode(input).unwrap(),
                |m| m.child.as_deref().unwrap(),
                |m| m.n,
            );
        } else {
            levels(&p::Node::parse(input).unwrap(), |m| m.child(), |m| m.n());
        }
        return;
    }
    if stage == "forward" {
        let shared = prost::bytes::Bytes::copy_from_slice(input);
        let encode = || {
            let buf = black_box(shared.clone());
            if prost {
                r::Node::decode(buf).unwrap().encode_to_vec()
            } else {
                p::Node::parse_bytes(buf).unwrap().serialize().unwrap()
            }
        };
        assert_eq!(encode(), wire);
        let sum = |bytes: &[u8]| bytes.iter().map(|&b| u64::from(b)).sum();
        measure(batches, sum(input), || (), |_| sum(&black_box(encode())));
        return;
    }
    let check = if stage == "root" {
        expected.n as u64
    } else {
        touch_r_node(&expected)
    };
    if prost {
        stages(
            &stage,
            batches,
            check,
            || r::Node::decode(black_box(input)).unwrap(),
            |m| m.n as u64,
            touch_r_node,
        );
    } else {
        stages(
            &stage,
            batches,
            check,
            || p::Node::parse(black_box(input)).unwrap(),
            |m| m.n() as u64,
            touch_p_node,
        );
    }
}
