use pbrs::ClearAndParse;
use pbrs::rt::{Bytes, encode_len_field};

fn fixture(mode: &str, n: usize) -> Bytes {
    let mut wire = Vec::new();
    let number = if mode.contains("high") { 48 } else { 1 };
    if mode.ends_with("before") {
        encode_len_field(&mut wire, 9, &[9; 4096]);
    }
    for i in 0..n {
        let seq = if mode.contains("empty") {
            0
        } else {
            (i % 127 + 1) as u32
        };
        let width = if mode.contains("vary") {
            [0, 3, 128, 1][i % 4]
        } else {
            0
        };
        let kid = r::Kid {
            seq,
            note: "x".repeat(width),
        };
        encode_len_field(&mut wire, number, &kid.encode_to_vec());
    }
    if mode.ends_with("after") {
        encode_len_field(&mut wire, 9, &[9; 4096]);
    }
    wire.into()
}

fn exercise<M: Clone>(
    op: &str,
    count: u64,
    tails: bool,
    parse: impl Fn() -> M,
    read: impl Fn(&M) -> usize,
    write: impl Fn(&M, &mut Vec<u8>),
    edit: impl Fn(&mut M),
    expected: &r::Batch,
    extra: &Bytes,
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
        "clone" => measure(count, || black_box(&sample).clone()),
        "append" | "merge" => {
            let mut check = expected.clone();
            check.merge(extra.clone()).unwrap();
            let mut edited = sample.clone();
            edit(&mut edited);
            out.clear();
            write(&edited, &mut out);
            assert_eq!(out, check.encode_to_vec());
            measure(count, || {
                let mut m = black_box(parse());
                edit(&mut m);
                m
            });
        }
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

fn read_prost(m: &r::Batch) -> usize {
    m.low
        .iter()
        .chain(&m.high)
        .map(|k| k.seq as usize + k.note.len())
        .sum::<usize>()
        + m.extra.len()
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let op = args[2].as_str();
    let mode = args[3].as_str();
    let count = args[5].parse().unwrap();
    let tails = args.get(6).is_some_and(|s| s == "tails");
    let shared = mode.starts_with("share");
    let high = mode.contains("high");
    let input = fixture(mode, args[4].parse().unwrap());
    let extra = fixture(if high { "highempty" } else { "lowempty" }, 1);
    let expected = r::Batch::decode(&input[..]).unwrap();
    match args[1].as_str() {
        "clock" => run(count, tails, || black_box(0)),
        "pbrs" => exercise(
            op,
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
                m.low()
                    .iter()
                    .chain(m.high().iter())
                    .map(|k| k.seq() as usize + k.note().as_bytes().len())
                    .sum::<usize>()
                    + m.extra().len()
            },
            |m, out| m.encode(out).unwrap(),
            |m| {
                if op == "append" {
                    if high {
                        m.high_mut().push(p::Kid::new())
                    } else {
                        m.low_mut().push(p::Kid::new())
                    }
                } else if shared {
                    m.merge_from_bytes_shared(extra.clone()).unwrap()
                } else {
                    m.merge_from_bytes(&extra).unwrap()
                }
            },
            &expected,
            &extra,
        ),
        "prost" => exercise(
            op,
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
            |m| {
                if op == "append" {
                    if high {
                        m.high.push(r::Kid::default())
                    } else {
                        m.low.push(r::Kid::default())
                    }
                } else if shared {
                    m.merge(extra.clone()).unwrap()
                } else {
                    m.merge(&extra[..]).unwrap()
                }
            },
            &expected,
            &extra,
        ),
        _ => panic!("unknown peer"),
    }
}
