// Appended to the same timing and allocation harness as the fixed-width cases.
fn main() {
    let mut args = std::env::args().skip(1);
    let operation = args.next().unwrap();
    let shape = args.next().unwrap();
    let n = args.next().unwrap().parse::<u64>().unwrap();
    assert!(n > 0 && args.next().is_none());

    let integer = [0x10, 0xac, 0x02]; // field 2 = 300
    let group = [0x1b, 0x20, 1, 0x1c]; // field 3 contains field 4
    let tail = match shape.as_str() {
        "none" => Vec::new(),
        "one" => integer.to_vec(),
        "many" => integer.repeat(32),
        "groups" => group.repeat(8),
        _ => panic!("unknown input"),
    };
    let mut message = p::Id::parse(&tail).unwrap();
    let mut output = Vec::with_capacity(4 + tail.len());
    let mut value = 16_384;
    let mut next = || {
        value ^= 1;
        black_box(value)
    };
    match operation.as_str() {
        "size" => measure(n, || {
            message.set_id(next());
            message.serialized_len()
        }),
        "owned" => measure(n, || {
            message.set_id(next());
            message.serialize().unwrap()
        }),
        "reused" => measure(n, || {
            output.clear();
            message.set_id(next());
            message.encode(&mut output).unwrap();
            black_box(output.as_slice());
        }),
        _ => panic!("unknown operation"),
    }
    // An odd count must preserve the edited value as well as all unknowns.
    let mut expected = vec![8, 0x80 | (n as u8 & 1), 0x80, 1];
    expected.extend_from_slice(&tail);
    if operation == "reused" {
        assert_eq!(output, expected);
    }
    assert_eq!(message.serialized_len(), expected.len());
    assert_eq!(message.serialize().unwrap(), expected);
    message.set_id(0);
    assert_eq!(message.serialize().unwrap(), tail);
}
