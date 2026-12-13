// Use the earlier generated consumers, segment layouts and timer.
fn fixture(layout: &str, n: usize) -> (r::Ids, Vec<u8>) {
    let mut ids = input("blend", n);
    let bytes = match layout {
        "empty" => {
            ids.ids.clear();
            [10, 0].repeat(n)
        }
        "leading" => [vec![10, 0], ids.encode_to_vec()].concat(),
        "trailing" => [ids.encode_to_vec(), vec![10, 0]].concat(),
        "expanded" => {
            ids.ids.fill(1);
            [vec![10, 0], [8, 1].repeat(n)].concat()
        }
        _ => segments(&ids.ids, layout),
    };
    (ids, bytes)
}

#[cfg(feature = "allocations")]
fn trace(bytes: &[u8], expected: &[i64]) {
    fn measured<T>(op: impl FnOnce() -> T) -> (T, (u64, u64)) {
        count::start();
        let result = black_box(op());
        (result, count::stop())
    }

    let (message, parse) = measured(|| p::Ids::parse(black_box(bytes)).unwrap());
    let (sum, read) = measured(|| message.ids().iter().fold(0, i64::wrapping_add));
    assert_eq!(sum, expected.iter().copied().fold(0, i64::wrapping_add));
    let (_, root_cost) = measured(|| pbrs::rt::Wire::from_slice(black_box(bytes)));
    let mut root = None;
    let mut field = pbrs::rt::PackedI64::new();
    let mut pos = 0;
    let mut total = (0, 0);
    let mut steps = Vec::new();
    while pos < bytes.len() {
        assert_eq!(bytes[pos], 10);
        pos += 1;
        let (s, e) = pbrs::rt::read_len_span(bytes, &mut pos).unwrap();
        let (_, cost) = measured(|| field.append_varint_run(&mut root, bytes, s, e).unwrap());
        total.0 += cost.0;
        total.1 += cost.1;
        steps.push([cost.0, cost.1, u64::from(root.is_some())]);
    }
    assert_eq!(parse, total);
    let (_, getter) = measured(|| field.iter().fold(0, |n, &v| i64::wrapping_add(n, v)));
    assert_eq!(getter, read);
    assert!(field.iter().copied().eq(expected.iter().copied()));
    println!(
        "{{\"bytes\":{},\"root_only\":[{},{}],\"parse\":[{},{}],\"getter\":[{},{}],\"steps\":{:?}}}",
        bytes.len(),
        root_cost.0,
        root_cost.1,
        parse.0,
        parse.1,
        read.0,
        read.1,
        steps
    );
}

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let op = &args[2];
    let (action, layout) = op.split_at(if op.starts_with("read") { 4 } else { 5 });
    let (ids, bytes) = fixture(layout, args[3].parse().unwrap());
    let wire = bytes.as_slice();
    let iters = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|s| s == "tails");
    let canonical = ids.encode_to_vec();
    let mut native = p::Ids::parse(wire).unwrap();
    let mut peer = r::Ids::decode(wire).unwrap();
    assert_eq!(native.ids().iter().collect::<Vec<_>>(), ids.ids);
    assert_eq!(peer.ids, ids.ids);
    assert_eq!(native.serialize().unwrap(), canonical);
    assert_eq!(peer.encode_to_vec(), canonical);
    native.ids_mut().push(-7);
    peer.ids.push(-7);
    assert_eq!(native.serialize().unwrap(), peer.encode_to_vec());
    let mut bad = bytes.clone();
    bad.extend_from_slice(&[10, 1, 128, 10, 0, 10, 1, 1]);
    assert!(p::Ids::parse(&bad).is_err());
    assert!(r::Ids::decode(bad.as_slice()).is_err());

    match (action, args[1].as_str()) {
        #[cfg(feature = "allocations")]
        (_, "trace") => trace(wire, &ids.ids),
        ("parse", "pbrs") => measure(iters, || p::Ids::parse(black_box(wire)).unwrap()),
        ("parse", "prost") => measure(iters, || r::Ids::decode(black_box(wire)).unwrap()),
        ("read", "pbrs") => run(iters, tails, || read_pbrs(black_box(wire))),
        ("read", "prost") => run(iters, tails, || read_prost(black_box(wire))),
        (_, "clock") if tails => run(iters, true, || black_box(0)),
        _ => panic!("unknown command"),
    }
}
