// The PK-33h consumer supplies the timer, owner checks, full reads and parsers.
use pbrs::ClearAndParse;

const REAL: &[&str] = &[
    "sx",
    "no-counts",
    "no-note",
    "no-name",
    "no-leaf",
    "only",
    "split",
];
const LENGTHS: &[usize] = &[0, 1, 2, 3, 8, 9, 16, 17, 24, 256];

fn field(number: u32, data: &[u8], out: &mut Vec<u8>) {
    prost::encoding::encode_varint(u64::from(number) << 3 | 2, out);
    prost::encoding::encode_varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

fn input_for(raw: &[u8], case: &str) -> Vec<u8> {
    if REAL.contains(&case) && !matches!(case, "split" | "only") {
        return fixture(raw, case);
    }
    let mut m = peer::Large::decode(raw).unwrap();
    if case == "only" {
        for r in &mut m.records {
            *r = peer::Record {
                counts: std::mem::take(&mut r.counts),
                ..Default::default()
            };
        }
        return m.encode_to_vec();
    }
    let records = std::mem::take(&mut m.records);
    let blob = std::mem::take(&mut m.blob);
    let mut out = m.encode_to_vec();
    if case == "split" {
        for mut r in records {
            let values = std::mem::take(&mut r.counts);
            let end = peer::Record {
                r#where: r.r#where.take(),
                active: std::mem::take(&mut r.active),
                note: std::mem::take(&mut r.note),
                ..Default::default()
            };
            let mut bytes = r.encode_to_vec();
            let (a, b) = values.split_at(values.len() / 2);
            for run in [a, b] {
                let mut payload = Vec::new();
                for &value in run {
                    prost::encoding::encode_varint(u64::from(value), &mut payload);
                }
                field(5, &payload, &mut bytes);
            }
            end.encode(&mut bytes).unwrap();
            field(2, &bytes, &mut out);
        }
        field(3, &blob, &mut out);
    } else {
        // A real zero-length field is different from omitting it on the wire.
        let (position, width) = case.split_once('-').unwrap();
        let width = width.parse::<usize>().unwrap();
        assert!(LENGTHS.contains(&width));
        let mut payload = [0xac, 2].repeat(width / 2);
        if width % 2 == 1 {
            payload.push(0);
        }
        let mut r = Vec::new();
        field(5, &payload, &mut r);
        match position {
            "next" => r.extend_from_slice(&[7 << 3, 1]),
            "last" => {}
            _ => panic!("invalid field position"),
        }
        for _ in 0..32 {
            field(2, &r, &mut out);
        }
    }
    out
}

fn verify(raw: &[u8], case: &str) {
    let input = input_for(raw, case);
    if case == "split" {
        assert_eq!(
            peer::Large::decode(&input[..]).unwrap().encode_to_vec(),
            raw
        );
    }
    for shared in [false, true] {
        let owner = shared.then(|| Bytes::copy_from_slice(&input));
        let mut a = native::Large::parse_input(&input, owner.as_ref());
        let mut b = peer::Large::parse_input(&input, owner.as_ref());
        drop(owner);
        let copy = a.clone();
        let first = a.first().unwrap();
        let expected = b.first().unwrap().encode_to_vec();
        let canonical = b.encode_to_vec();
        assert_eq!(write_pbrs(&a), canonical);
        assert_eq!(a.records().len(), b.records.len());
        for (x, y) in a.records().iter().zip(&b.records) {
            assert!(x.counts().iter().eq(y.counts.iter().copied()));
        }
        assert_eq!(a.read(), b.read());
        assert_eq!(a.read(), b.read());
        edit_pbrs(&mut a);
        edit_prost(&mut b);
        assert_eq!(write_pbrs(&a), write_prost(&b));
        drop((a, b));
        assert_eq!(write_pbrs(&copy), canonical);
        drop(copy);
        let mut out = Vec::new();
        first.encode(&mut out).unwrap();
        assert_eq!(out, expected);
    }
}

fn verify_merge() {
    for size in [3, 8, 16, 17] {
        let mut prefix = Vec::new();
        let mut payload = vec![0x81, 0]; // Non-minimal 1, followed by zeroes.
        payload.resize(size, 0);
        field(5, &payload, &mut prefix);
        for shared in [false, true] {
            let mut a = if shared {
                native::Record::parse_bytes(Bytes::copy_from_slice(&prefix)).unwrap()
            } else {
                native::Record::parse(&prefix).unwrap()
            };
            let mut b = peer::Record::decode(&prefix[..]).unwrap();
            for more in [&[][..], &[42, 2, 7, 8], &[42, 1, 128]] {
                let ok = if shared {
                    a.merge_from_bytes_shared(Bytes::copy_from_slice(more))
                } else {
                    a.merge_from_bytes(more)
                };
                assert_eq!(ok.is_ok(), b.merge(more).is_ok());
                assert_eq!(ok.is_err(), more.last() == Some(&128));
                let mut out = Vec::new();
                a.encode(&mut out).unwrap();
                assert_eq!(out, b.encode_to_vec());
            }
        }
    }
}

trait Extra: Driver + Clone {
    fn output(&self) -> Vec<u8>;
    fn edit(&mut self);
}
impl Extra for native::Large {
    fn output(&self) -> Vec<u8> {
        write_pbrs(self)
    }
    fn edit(&mut self) {
        edit_pbrs(self)
    }
}
impl Extra for peer::Large {
    fn output(&self) -> Vec<u8> {
        write_prost(self)
    }
    fn edit(&mut self) {
        edit_prost(self)
    }
}

fn measure_counts<T: Extra>(input: &[u8], shared: bool, op: &str, n: usize) {
    let source = shared.then(|| Bytes::copy_from_slice(input));
    let owner = source.clone();
    let parse = || T::parse_input(black_box(input), black_box(owner.as_ref()));
    match op {
        "first" | "cached" => sample(
            n,
            1,
            || {
                let m = parse();
                if op == "cached" {
                    black_box(m.read());
                }
                m
            },
            |m| {
                black_box(m.read());
            },
        ),
        "clone" => sample(
            n,
            1,
            || (),
            |_| {
                let a = black_box(parse());
                let b = black_box(a.clone());
                drop(a);
                black_box(b.read());
            },
        ),
        "forward" => sample(
            n,
            1,
            || (),
            |_| {
                black_box(black_box(parse()).output());
            },
        ),
        "edit" => sample(
            n,
            1,
            || (),
            |_| {
                let mut m = black_box(parse());
                black_box(m.read());
                m.edit();
                black_box(m.output());
            },
        ),
        _ => exercise::<T>(input, shared, op, n),
    }
}

pub fn run() {
    let args: Vec<_> = env::args().collect();
    let load = |s| fs::read(PathBuf::from(&args[1]).join(s)).unwrap();
    let raw = load("large.pb");
    if args[2] == "check" {
        check_packed(&load("numbers.pb"), &raw);
        preflight(&raw);
        verify_merge();
        for case in REAL {
            verify(&raw, case);
        }
        for width in LENGTHS {
            for position in ["next", "last"] {
                verify(&raw, &format!("{position}-{width}"));
            }
        }
        return;
    }
    let input = input_for(&raw, &args[2]);
    let (source, op) = args[3].split_once('-').unwrap();
    assert!(matches!(source, "shared" | "slice"));
    let shared = source == "shared";
    let n = args[4].parse().unwrap();
    match args[5].as_str() {
        "pbrs" => measure_counts::<native::Large>(&input, shared, op, n),
        "prost" => measure_counts::<peer::Large>(&input, shared, op, n),
        _ => panic!("unknown peer"),
    }
}
