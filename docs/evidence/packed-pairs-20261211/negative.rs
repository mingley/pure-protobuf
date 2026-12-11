// Append to the generated driver before its main function. This binary
// links a single fixture and dispatches between two consumer operations.
fn main() {
    let mut args = std::env::args().skip(1);
    let op = args.next().unwrap();
    let n: u64 = args.next().unwrap().parse().unwrap();
    let expected = input("negative", 256);
    let bytes = expected.encode_to_vec();
    let parsed = p::Ids::parse(&bytes).unwrap();
    assert_eq!(parsed.ids().iter().collect::<Vec<_>>(), expected.ids);
    assert_eq!(parsed.serialize().unwrap(), bytes);
    assert_eq!(r::Ids::decode(bytes.as_slice()).unwrap().ids, expected.ids);
    match op.as_str() {
        "negative256" => measure(n, || p::Ids::parse(black_box(&bytes)).unwrap()),
        "readnegative256" => measure(n, || {
            p::Ids::parse(black_box(&bytes))
                .unwrap()
                .ids()
                .iter()
                .sum::<i64>()
        }),
        _ => panic!("unknown case"),
    }
}
