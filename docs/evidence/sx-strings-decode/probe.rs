// The build script supplies both generated modules, check(), the counter and sample().
use pbrs::{
    ProtoString, Repeated,
    rt::{Bytes, LazyStr},
};

const CASES: [&str; 7] = [
    "sx", "ascii", "utf8", "dense", "sparse", "dense-u", "sparse-u",
];

fn fixture(data: &std::path::Path, case: &str) -> Vec<u8> {
    let mut msg = if matches!(case, "sx" | "ascii" | "utf8") {
        let bytes = fs::read(data.join("strings.pb")).unwrap();
        if case == "sx" {
            return bytes;
        }
        peer::Strings::decode(bytes.as_slice()).unwrap()
    } else {
        assert!(CASES.contains(&case));
        let mut values = vec!["x".repeat(25); 36];
        values.push("y".repeat(if case.starts_with("dense") { 50 } else { 51 }));
        peer::Strings { values }
    };
    for value in &mut msg.values {
        let n = value.len();
        *value = "a".repeat(n);
        if (case == "utf8" || case.ends_with("-u")) && n >= 3 {
            value.replace_range(n - 3.., "東");
        }
    }
    msg.encode_to_vec()
}

trait Driver: Clone {
    type Saved;
    fn parse_input(raw: &[u8], shared: Option<&Bytes>) -> Self;
    fn sum_bytes(&self) -> u64;
    fn write(&self, out: &mut Vec<u8>);
    fn replace(&mut self, i: usize, value: &str);
    fn save(&self) -> Self::Saved;
}
impl Driver for native::Strings {
    type Saved = ProtoString;
    fn parse_input(raw: &[u8], shared: Option<&Bytes>) -> Self {
        match shared {
            None => Self::parse(raw).unwrap(),
            Some(b) => Self::parse_bytes(b.clone()).unwrap(),
        }
    }
    fn sum_bytes(&self) -> u64 {
        sum(self.values().iter().map(|s| checksum(s.as_bytes())))
    }
    fn write(&self, out: &mut Vec<u8>) {
        self.encode(out).unwrap()
    }
    fn replace(&mut self, i: usize, value: &str) {
        self.values_mut().set(i, value)
    }
    fn save(&self) -> Self::Saved {
        ProtoString::from_bytes(self.values().get(0).unwrap().as_bytes())
    }
}
impl Driver for peer::Strings {
    type Saved = String;
    fn parse_input(raw: &[u8], shared: Option<&Bytes>) -> Self {
        match shared {
            None => Self::decode(raw).unwrap(),
            Some(b) => Self::decode(b.clone()).unwrap(),
        }
    }
    fn sum_bytes(&self) -> u64 {
        sum(self.values.iter().map(|s| checksum(s.as_bytes())))
    }
    fn write(&self, out: &mut Vec<u8>) {
        self.encode(out).unwrap()
    }
    fn replace(&mut self, i: usize, value: &str) {
        if value.is_empty() {
            self.values[i] = String::new();
            return;
        }
        self.values[i].clear();
        self.values[i].push_str(value);
    }
    fn save(&self) -> Self::Saved {
        self.values[0].clone()
    }
}

fn checksum(data: &[u8]) -> u64 {
    data.iter().copied().map(u64::from).sum()
}

fn preflight(data: &std::path::Path) {
    check_packed(
        &fs::read(data.join("numbers.pb")).unwrap(),
        &fs::read(data.join("large.pb")).unwrap(),
    );
    for case in CASES {
        let input = fixture(data, case);
        let (p, r) = check::<native::Strings, peer::Strings>(&input);
        assert_eq!(
            input.len(),
            match case {
                "dense" | "dense-u" => 1024,
                "sparse" | "sparse-u" => 1025,
                _ => 4523,
            }
        );
        assert_eq!(p.values().len(), r.values.len());
        assert!(pbrs::rt::require_utf8(&input[2..]).is_ok());
        for shared in [false, true] {
            let owner = shared.then(|| Bytes::copy_from_slice(&input));
            let a = native::Strings::parse_input(&input, owner.as_ref());
            let b = peer::Strings::parse_input(&input, owner.as_ref());
            drop(owner);
            assert_eq!(a, p);
            assert_eq!(b, r);
            assert_eq!(a.sum_bytes(), b.sum_bytes());
            for (x, y) in a.values().iter().zip(&b.values) {
                assert_eq!(x.as_bytes(), y.as_bytes());
            }
            let (mut x, mut y) = (a.clone(), b.clone());
            x.replace(0, "updated");
            y.replace(0, "updated");
            let (mut left, mut right) = (Vec::new(), Vec::new());
            x.write(&mut left);
            y.write(&mut right);
            assert_ne!(left, input);
            assert_eq!(left, right);
            let (sx, sy) = (a.save(), b.save());
            drop((x, y, a, b));
            assert_eq!(sx.as_bytes(), r.values[0].as_bytes());
            assert_eq!(sy, r.values[0]);
        }
        // Each fixture uses a one-byte field tag and a one-byte length.
        let mut start = 0;
        let mut invalid = input.clone();
        for field in &r.values {
            let end = start + 2 + field.len();
            assert_eq!(&input[start..start + 2], &[10, field.len() as u8]);
            assert!((1..128).contains(&field.len()));
            invalid[end - 1] = 0xff;
            assert!(pbrs::rt::require_utf8(&invalid[2..]).is_err());
            assert!(native::Strings::parse(&invalid).is_err());
            assert!(peer::Strings::decode(invalid.as_slice()).is_err());
            let bytes = Bytes::copy_from_slice(&invalid);
            assert!(native::Strings::parse_bytes(bytes.clone()).is_err());
            assert!(peer::Strings::decode(bytes).is_err());
            invalid[end - 1] = input[end - 1];
            start = end;
        }
        assert_eq!(start, input.len());
    }
    // Separating tag and length bytes must remain in a batched check.
    for input in [
        b"\x0a\x01\xc2\x0a\x01\x80".as_slice(),
        b"\x0a\x00\x0a\x00\x0a\x01x",
    ] {
        let ok = pbrs::rt::require_utf8(&input[2..]).is_ok();
        assert_eq!(native::Strings::parse(input).is_ok(), ok);
        assert_eq!(peer::Strings::decode(input).is_ok(), ok);
    }
}

#[cfg(feature = "allocations")]
fn retention<T: Driver>(input: &[u8], n: usize, shared: bool) {
    use std::sync::atomic::Ordering::SeqCst;
    let live = || {
        count::BYTES
            .load(SeqCst)
            .checked_sub(count::FREED.load(SeqCst))
            .unwrap()
    };
    count::start();
    let mut msg = {
        // Charge any retained caller buffer and reference metadata as well.
        let owner = shared.then(|| Bytes::copy_from_slice(input));
        T::parse_input(input, owner.as_ref())
    };
    let full = live();
    for i in 1..n {
        msg.replace(i, "");
    }
    let cleared = live();
    let keep = black_box(msg.save());
    drop(msg);
    let saved = live();
    drop(keep);
    assert_eq!(live(), 0);
    count::stop();
    println!("{full} {cleared} {saved}");
}

fn exercise<T: Driver>(input: &[u8], shared: bool, op: &str, n: usize, batch: usize) {
    #[cfg(feature = "allocations")]
    if op == "live" {
        return retention::<T>(
            input,
            peer::Strings::decode(input).unwrap().values.len(),
            shared,
        );
    }
    let owner = Bytes::copy_from_slice(input);
    let bytes = shared.then(|| owner.clone());
    let parse = || T::parse_input(black_box(input), black_box(bytes.as_ref()));
    let original = parse();
    let mut out = Vec::with_capacity(input.len());
    original.write(&mut out);
    assert_eq!(out, input);
    match op {
        "drop" => sample(n, batch, || (), |_| drop(black_box(parse()))),
        "read" => sample(
            n,
            batch,
            || (),
            |_| {
                black_box(black_box(parse()).sum_bytes());
            },
        ),
        "clone" => sample(
            n,
            batch,
            || (),
            |_| drop(black_box(black_box(&original).clone())),
        ),
        "keep" => sample(
            n,
            batch,
            || (),
            |_| {
                let m = black_box(parse());
                let saved = m.save();
                drop(m);
                drop(black_box(saved));
            },
        ),
        "write" => sample(
            n,
            batch,
            || (),
            |_| {
                out.clear();
                black_box(&original).write(&mut out);
                black_box(&out);
            },
        ),
        "edit" => sample(
            n,
            batch,
            || (),
            |_| {
                let mut m = black_box(parse());
                m.replace(0, "updated");
                out.clear();
                black_box(&m).write(&mut out);
                black_box(&out);
            },
        ),
        _ => panic!("unknown operation"),
    }
    drop(owner);
}

// Isolated work on the SX length distribution. Keep the source bytes contiguous.
fn parts(input: &[u8], pbrs: bool, op: &str, n: usize, batch: usize) {
    let mut fields = Vec::new();
    let mut rest = input;
    while !rest.is_empty() {
        assert_eq!(rest[0], 10);
        assert!(rest[1] < 128);
        let end = 2 + usize::from(rest[1]);
        fields.push(&rest[2..end]);
        rest = &rest[end..];
    }
    let mut copied = Vec::with_capacity(fields.len());
    match op {
        // The preflight verified every intervening separator is ASCII.
        // This isolates validation only, without changing either decoder.
        "run" => sample(
            n,
            batch,
            || (),
            |_| {
                let bytes = black_box(&input[2..]);
                if pbrs {
                    pbrs::rt::require_utf8(bytes).unwrap();
                } else {
                    std::str::from_utf8(bytes).unwrap();
                }
            },
        ),
        "validate" => sample(
            n,
            batch,
            || (),
            |_| {
                for &bytes in black_box(&fields) {
                    if pbrs {
                        if bytes.len() > 23 || !bytes.is_ascii() {
                            pbrs::rt::require_utf8(bytes).unwrap();
                        }
                    } else {
                        std::str::from_utf8(bytes).unwrap();
                    }
                }
            },
        ),
        "slots" => sample(
            n,
            batch,
            || (),
            |_| {
                let count = black_box(fields.len());
                if pbrs {
                    let mut values = Repeated::new();
                    values.reserve(count);
                    for _ in 0..count {
                        values.push(black_box(LazyStr::Empty));
                    }
                    drop(black_box(values));
                } else {
                    let mut values = Vec::new();
                    for _ in 0..count {
                        values.push(black_box(String::new()));
                    }
                    drop(black_box(values));
                }
            },
        ),
        "copies" => sample(
            n,
            batch,
            || (),
            |_| {
                for &bytes in black_box(&fields) {
                    if pbrs {
                        if bytes.len() > 23 {
                            copied.push(bytes.to_vec());
                        }
                    } else {
                        let mut buf = Vec::new();
                        buf.extend_from_slice(bytes);
                        copied.push(buf);
                    }
                }
                black_box(&copied);
                copied.clear();
            },
        ),
        _ => panic!("unknown control"),
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let data = PathBuf::from(&args[1]);
    if args[2] == "check" {
        preflight(&data);
        return;
    }
    let input = fixture(&data, &args[2]);
    let (source, op) = args[3].split_once('-').unwrap();
    let n = args[4].parse().unwrap();
    let batch = args[5].parse().unwrap();
    let pbrs = match args[6].as_str() {
        "pbrs" => true,
        "prost" => false,
        _ => panic!("unknown driver"),
    };
    let shared = match source {
        "parts" => return parts(&input, pbrs, op, n, batch),
        "slice" => false,
        "shared" => true,
        _ => panic!("unknown input"),
    };
    if pbrs {
        exercise::<native::Strings>(&input, shared, op, n, batch)
    } else {
        exercise::<peer::Strings>(&input, shared, op, n, batch)
    }
}
