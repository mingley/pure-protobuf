// prepare.sh supplies the generated modules, proof counter and sampler.
#[cfg(feature = "allocations")]
use libc as _;
use pbrs::rt::Bytes;

const CASES: &[&str] = &[
    "zero",
    "one",
    "eight",
    "64",
    "256",
    "sx",
    "no-name",
    "no-note",
    "no-counts",
    "no-leaf",
    "no-blob",
    "4095",
    "4096",
    "4097",
    "64k",
    "scalars",
    "empty",
];

fn fixture(original: &[u8], case: &str) -> Vec<u8> {
    let mut m = peer::Large::decode(original).unwrap();
    assert_eq!(m.records.len(), 1000);
    assert_eq!(m.blob.len(), 16_384);
    match case {
        "sx" => return original.to_vec(),
        "zero" => m.records.clear(),
        "one" => m.records.truncate(1),
        "eight" => m.records.truncate(8),
        "64" => m.records.truncate(64),
        "256" => m.records.truncate(256),
        "no-blob" => m.blob.clear(),
        "4095" | "4096" | "4097" => m.blob.truncate(case.parse().unwrap()),
        "64k" => {
            m.records.clear();
            m.blob = m.blob.repeat(4);
        }
        other => {
            for r in &mut m.records {
                match other {
                    "no-name" => r.name.clear(),
                    "no-note" => r.note.clear(),
                    "no-counts" => r.counts.clear(),
                    "no-leaf" => r.r#where = None,
                    "scalars" => {
                        r.name.clear();
                        r.note.clear();
                        r.counts.clear();
                        r.r#where = None;
                    }
                    "empty" => *r = peer::Record::default(),
                    _ => panic!("unknown case"),
                }
            }
        }
    }
    m.encode_to_vec()
}

fn bytes(s: &[u8]) -> u64 {
    sum(s.iter().map(|&x| u64::from(x)))
}

trait Driver: Sized {
    type Record;
    fn parse_input(input: &[u8], owner: Option<&Bytes>) -> Self;
    fn read(&self) -> u64;
    fn first(&self) -> Option<Self::Record>;
}

impl Driver for native::Large {
    type Record = native::Record;

    fn parse_input(input: &[u8], owner: Option<&Bytes>) -> Self {
        match owner {
            Some(b) => Self::parse_bytes(b.clone()).unwrap(),
            None => Self::parse(input).unwrap(),
        }
    }

    fn read(&self) -> u64 {
        let h = self.header_opt().unwrap();
        let mut total = bytes(self.blob())
            ^ bytes(h.message().as_bytes())
            ^ h.code() as u64
            ^ h.id() as u64
            ^ h.ok() as u64
            ^ h.score().to_bits()
            ^ h.flags() as u64
            ^ i32::from(h.kind()) as u64;
        for r in self.records().iter() {
            let leaf = r
                .r#where_opt()
                .map_or(0, |v| v.x() as u64 ^ v.y() as u64 ^ v.on() as u64);
            total = total.wrapping_add(
                r.id()
                    ^ bytes(r.name().as_bytes())
                    ^ r.created() as u64
                    ^ r.weight().to_bits()
                    ^ r.counts().iter().map(u64::from).sum::<u64>()
                    ^ leaf
                    ^ r.active() as u64
                    ^ bytes(r.note().as_bytes()),
            );
        }
        total
    }

    fn first(&self) -> Option<Self::Record> {
        self.records().get(0).map(|r| native::Record::clone(&r))
    }
}

impl Driver for peer::Large {
    type Record = peer::Record;

    fn parse_input(input: &[u8], owner: Option<&Bytes>) -> Self {
        match owner {
            Some(b) => Self::decode(b.clone()).unwrap(),
            None => Self::decode(input).unwrap(),
        }
    }

    fn read(&self) -> u64 {
        let h = self.header.as_ref().unwrap();
        let mut total = bytes(&self.blob)
            ^ bytes(h.message.as_bytes())
            ^ h.code as u64
            ^ h.id as u64
            ^ h.ok as u64
            ^ h.score.to_bits()
            ^ h.flags as u64
            ^ h.kind as u64;
        for r in &self.records {
            let leaf = r
                .r#where
                .as_ref()
                .map_or(0, |v| v.x as u64 ^ v.y as u64 ^ v.on as u64);
            total = total.wrapping_add(
                r.id ^ bytes(r.name.as_bytes())
                    ^ r.created as u64
                    ^ r.weight.to_bits()
                    ^ r.counts.iter().copied().map(u64::from).sum::<u64>()
                    ^ leaf
                    ^ r.active as u64
                    ^ bytes(r.note.as_bytes()),
            );
        }
        total
    }

    fn first(&self) -> Option<Self::Record> {
        self.records.first().cloned()
    }
}

fn preflight(original: &[u8]) {
    for case in CASES {
        let input = fixture(original, case);
        let source = input.as_slice();
        for shared in [false, true] {
            let owner = shared.then(|| Bytes::copy_from_slice(source));
            let a = native::Large::parse_input(source, owner.as_ref());
            let b = peer::Large::parse_input(source, owner.as_ref());
            drop(owner);
            let first = a.first();
            let other = b.first();
            assert_eq!(a.records().len(), b.records.len());
            assert_eq!(a.blob(), b.blob);
            let mut out = Vec::new();
            a.encode(&mut out).unwrap();
            assert_eq!(out, input);
            assert_eq!(b.encode_to_vec(), input);
            for (x, y) in a.records().iter().zip(&b.records) {
                assert_eq!(x.id(), y.id);
                assert_eq!(x.created(), y.created);
                assert_eq!(x.weight().to_bits(), y.weight.to_bits());
                assert_eq!(x.active(), y.active);
                assert!(x.counts().iter().eq(y.counts.iter().copied()));
                assert_eq!(x.name().as_bytes(), y.name.as_bytes());
                assert_eq!(x.note().as_bytes(), y.note.as_bytes());
                assert_eq!(
                    x.r#where_opt().map(|v| (v.x(), v.y(), v.on())),
                    y.r#where.as_ref().map(|v| (v.x, v.y, v.on))
                );
            }
            assert_eq!(a.read(), b.read());
            drop((a, b));
            assert_eq!(
                first.map(|r| {
                    let mut out = Vec::new();
                    r.encode(&mut out).unwrap();
                    out
                }),
                other.map(|r| r.encode_to_vec())
            );
        }
    }
    // Require both parsers to reject invalid UTF-8 in either string.
    let m = peer::Large::decode(original).unwrap();
    let record = &m.records[0];
    for text in [&record.name, &record.note] {
        let mut input = original.to_vec();
        let i = input
            .windows(text.len())
            .position(|b| b == text.as_bytes())
            .unwrap();
        assert_eq!(
            input
                .windows(text.len())
                .filter(|x| *x == text.as_bytes())
                .count(),
            1
        );
        input[i] = 0xff;
        let shared = Bytes::copy_from_slice(&input);
        assert!(native::Large::parse(&input).is_err());
        assert!(native::Large::parse_bytes(shared.clone()).is_err());
        assert!(peer::Large::decode(&input[..]).is_err());
        assert!(peer::Large::decode(shared).is_err());
    }
}

#[cfg(feature = "allocations")]
fn retention<T: Driver>(input: &[u8], shared: bool) {
    use std::sync::atomic::Ordering::SeqCst;
    let live = || {
        count::BYTES
            .load(SeqCst)
            .checked_sub(count::FREED.load(SeqCst))
            .unwrap()
    };
    let parse = || {
        let owner = shared.then(|| Bytes::copy_from_slice(input));
        T::parse_input(input, owner.as_ref())
    };
    count::start();
    let m = parse();
    let full = live();
    let first = black_box(m.first());
    drop(m);
    let saved = live();
    drop(first);
    assert_eq!(live(), 0);
    let m = parse();
    black_box(m.read());
    let read = live();
    drop(m);
    assert_eq!(live(), 0);
    count::stop();
    println!("{} {full} {read} {saved}", input.len());
}

fn exercise<T: Driver>(input: &[u8], shared: bool, op: &str, n: usize) {
    #[cfg(feature = "allocations")]
    if op == "live" {
        return retention::<T>(input, shared);
    }
    let source = shared.then(|| Bytes::copy_from_slice(input));
    let owner = source.clone();
    let parse = || T::parse_input(black_box(input), black_box(owner.as_ref()));
    match op {
        "drop" => sample(n, 1, || (), |_| drop(black_box(parse()))),
        "read" => sample(
            n,
            1,
            || (),
            |_| {
                black_box(black_box(parse()).read());
            },
        ),
        "keep" => sample(
            n,
            1,
            || (),
            |_| {
                let m = black_box(parse());
                let first = m.first().unwrap();
                drop(m);
                drop(black_box(first));
            },
        ),
        _ => panic!("unknown operation"),
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let original = fs::read(PathBuf::from(&args[1]).join("large.pb")).unwrap();
    if args[2] == "check" {
        let numbers = fs::read(PathBuf::from(&args[1]).join("numbers.pb")).unwrap();
        check_packed(&numbers, &original);
        return preflight(&original);
    }
    let input = fixture(&original, &args[2]);
    let (source, op) = args[3].split_once('-').unwrap();
    let shared = match source {
        "slice" => false,
        "shared" => true,
        _ => panic!("unknown source"),
    };
    let n = args[4].parse().unwrap();
    match args[5].as_str() {
        "pbrs" => exercise::<native::Large>(&input, shared, op, n),
        "prost" => exercise::<peer::Large>(&input, shared, op, n),
        _ => panic!("unknown peer"),
    }
}
