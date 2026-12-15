// prepare.sh supplies the generated messages, field checks and sample().
fn many(case: &str) -> bool {
    matches!(case, "dense" | "mixed" | "sparse" | "strings")
}

fn wire(data: &std::path::Path, case: &str) -> Vec<u8> {
    if case == "strings" {
        return fs::read(data.join("strings.pb")).unwrap();
    }
    if many(case) {
        let n = if case == "mixed" { 16 } else { 32 };
        let values = (0..n)
            .map(|i| {
                let len = if case == "dense" || i % 2 == 0 {
                    25
                } else {
                    80
                };
                char::from(b'a' + i % 26).to_string().repeat(len)
            })
            .collect();
        return peer::Strings { values }.encode_to_vec();
    }
    let original = fs::read(data.join("small.pb")).unwrap();
    let mut m = peer::Small::decode(original.as_slice()).unwrap();
    let n = case[1..].parse::<usize>().unwrap();
    m.message.truncate(n);
    while m.message.len() < n {
        m.message.push('x');
    }
    if case.starts_with('u') {
        m.message.replace_range(n - 3.., "東");
    }
    let result = m.encode_to_vec();
    if case == "s25" {
        assert_eq!(result, original);
    }
    result
}

fn strings(m: &native::Strings) -> u64 {
    sum(m.values().iter().map(|s| checksum(s.as_bytes())))
}

fn validate(data: &std::path::Path) {
    preflight(&wire(data, "s25"));
    check_packed(
        &fs::read(data.join("numbers.pb")).unwrap(),
        &fs::read(data.join("large.pb")).unwrap(),
    );
    for case in [
        "s0", "s3", "s23", "s24", "s25", "s26", "s27", "s30", "s31", "s80", "u25", "u27", "dense",
        "mixed", "sparse", "strings",
    ] {
        let input = wire(data, case);
        let owner = Bytes::copy_from_slice(&input);
        let mut out = Vec::new();
        if many(case) {
            let (a, b) = check::<native::Strings, peer::Strings>(&input);
            let shared = native::Strings::parse_bytes(owner.clone()).unwrap();
            drop(owner);
            assert_eq!(a, shared);
            assert_eq!(
                strings(&a),
                sum(b.values.iter().map(|s| checksum(s.as_bytes())))
            );
            assert_eq!(shared.values().len(), b.values.len());
            for (value, expected) in shared.values().iter().zip(&b.values) {
                assert_eq!(value.as_bytes(), expected.as_bytes());
            }
            let mut edited = shared.clone();
            edited.values_mut().clear();
            assert_eq!(edited.values().len(), 0);
            shared.encode(&mut out).unwrap();
        } else {
            let (a, b) = check::<native::Small, peer::Small>(&input);
            let shared = native::Small::parse_bytes(owner.clone()).unwrap();
            drop(owner);
            assert_eq!(a, shared);
            assert_eq!(read_pbrs(&a), read_prost(&b));
            let mut edited = shared.clone();
            edited.set_message("different");
            assert_ne!(edited.message().as_bytes(), shared.message().as_bytes());
            shared.encode(&mut out).unwrap();
        }
        assert_eq!(out, input);
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let data = PathBuf::from(&args[1]);
    if args[2] == "check" {
        validate(&data);
        return;
    }
    let case = args[2].as_str();
    let (source, mode) = args[3].split_once('-').unwrap();
    let repeats = args[4].parse().unwrap();
    let batch = args[5].parse().unwrap();
    let input = wire(&data, case);
    let owner = Bytes::copy_from_slice(&input);
    let shared = owner.clone();
    macro_rules! bench {
        ($ty:ty, $read:ident) => {{
            let parse = || match source {
                "slice" => <$ty>::parse(black_box(input.as_slice())).unwrap(),
                "shared" => <$ty>::parse_bytes(black_box(&shared).clone()).unwrap(),
                _ => panic!("unknown input"),
            };
            let m = parse();
            let mut out = Vec::with_capacity(input.len());
            m.encode(&mut out).unwrap();
            assert_eq!(out, input);
            match mode {
                "drop" => sample(
                    repeats,
                    batch,
                    || (),
                    |_| {
                        black_box(parse());
                    },
                ),
                "read" => sample(
                    repeats,
                    batch,
                    || (),
                    |_| {
                        let msg = black_box(parse());
                        black_box($read(&msg));
                    },
                ),
                "clone" => sample(
                    repeats,
                    batch,
                    || (),
                    |_| {
                        black_box(black_box(&m).clone());
                    },
                ),
                "write" => sample(
                    repeats,
                    batch,
                    || (),
                    |_| {
                        out.clear();
                        black_box(&m).encode(&mut out).unwrap();
                        black_box(&out);
                    },
                ),
                _ => panic!("unknown operation"),
            }
            assert_eq!(out, input);
        }};
    }
    if many(case) {
        bench!(native::Strings, strings);
    } else {
        bench!(native::Small, read_pbrs);
    }
    drop(owner);
}
