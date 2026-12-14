use pbrs::rt::{Bytes, encode_len_field};

fn fixture(mode: &str, n: usize) -> Bytes {
    let mut wire = Vec::new();
    let number = if mode.contains("string") { 1 } else { 45 };
    if mode.ends_with("before") {
        encode_len_field(&mut wire, 9, &[9; 4096]);
    }
    for i in 0..n {
        let len = if mode.contains("vary") {
            [0, 3, 1, 128][i % 4]
        } else {
            1
        };
        encode_len_field(&mut wire, number, &vec![b'a' + (i % 26) as u8; len]);
    }
    if mode.ends_with("after") {
        encode_len_field(&mut wire, 9, &[9; 4096]);
    }
    wire.into()
}

fn exercise<M>(
    op: &str,
    count: u64,
    tails: bool,
    parse: impl Fn() -> M,
    read: impl Fn(&M) -> usize,
    write: impl Fn(&M, &mut Vec<u8>),
    expected: &r::Batch,
) {
    let canonical = expected.encode_to_vec();
    let sample = parse();
    let mut out = Vec::with_capacity(canonical.len());
    let cap = out.capacity();
    write(&sample, &mut out);
    assert_eq!(out, canonical);
    assert_eq!(read(&sample), read_prost(expected));
    assert_eq!(r::Batch::decode(&out[..]).unwrap(), *expected);
    match op {
        "parse" => measure(count, parse),
        "read" => run(count, tails, || read(&black_box(parse())) as i64),
        "write" => {
            let values: Vec<_> = (0..512).map(|_| parse()).collect();
            for value in &values {
                out.clear();
                write(value, &mut out);
                black_box(&out);
            }
            let mut cycle = values.iter().cycle();
            run(count, tails, || {
                out.clear();
                write(black_box(cycle.next().unwrap()), &mut out);
                black_box(&out).len() as i64
            });
            assert_eq!(out.capacity(), cap);
            assert_eq!(out, canonical);
        }
        _ => panic!("unknown operation"),
    }
}

fn touch(s: &[u8]) -> usize {
    s.len() + usize::from(s.first().copied().unwrap_or_default())
}

fn read_prost(m: &r::Batch) -> usize {
    m.tags.iter().map(|s| touch(s.as_bytes())).sum::<usize>()
        + m.chunks.iter().map(|s| touch(s)).sum::<usize>()
        + touch(&m.extra)
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[3].as_str();
    let count = args[5].parse().unwrap();
    let tails = args.get(6).is_some_and(|s| s == "tails");
    let shared = mode.starts_with("share");
    let input = fixture(mode, args[4].parse().unwrap());
    let expected = r::Batch::decode(&input[..]).unwrap();
    match args[1].as_str() {
        "clock" => run(count, tails, || black_box(0)),
        "pbrs" => exercise(
            &args[2],
            count,
            tails,
            || {
                if shared {
                    p::Batch::parse_bytes(input.clone()).unwrap()
                } else {
                    p::Batch::parse(&input).unwrap()
                }
            },
            |m| {
                m.tags().iter().map(|s| touch(s.as_bytes())).sum::<usize>()
                    + m.chunks()
                        .iter()
                        .map(|s| touch(s.as_bytes()))
                        .sum::<usize>()
                    + touch(m.extra())
            },
            |m, out| m.encode(out).unwrap(),
            &expected,
        ),
        "prost" => exercise(
            &args[2],
            count,
            tails,
            || {
                if shared {
                    r::Batch::decode(input.clone()).unwrap()
                } else {
                    r::Batch::decode(&input[..]).unwrap()
                }
            },
            read_prost,
            |m, out| m.encode(out).unwrap(),
            &expected,
        ),
        _ => panic!("unknown peer"),
    }
}
