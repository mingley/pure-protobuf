fn main() {
    let a = std::env::args().collect::<Vec<_>>();
    let (peer, case, n, iters) = (
        a[1].as_str(),
        a[2].as_str(),
        a[3].parse::<usize>().unwrap(),
        a[4].parse::<u64>().unwrap(),
    );
    let expected = input(case.strip_prefix("append").unwrap(), n);
    let bytes = expected.encode_to_vec();
    let mut p = p::Ids::parse(&bytes).unwrap();
    let mut r = r::Ids::decode(bytes.as_slice()).unwrap();
    assert_eq!(r.ids, expected.ids);
    assert_eq!(p.ids().iter().collect::<Vec<_>>(), expected.ids);
    assert_eq!(p.serialize().unwrap(), bytes);
    p.ids_mut().push(99);
    r.ids.push(99);
    assert_eq!(p.serialize().unwrap(), r.encode_to_vec());

    match peer {
        "pbrs" => measure(iters, || {
            let mut m = p::Ids::parse(black_box(&bytes)).unwrap();
            black_box(m.ids().iter().sum::<i64>());
            m.ids_mut().push(99);
            m
        }),
        "prost" => measure(iters, || {
            let mut m = r::Ids::decode(black_box(bytes.as_slice())).unwrap();
            black_box(m.ids.iter().sum::<i64>());
            m.ids.push(99);
            m
        }),
        _ => panic!("unknown peer"),
    }
}
