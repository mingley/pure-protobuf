// Prepend the SX code, proof counters and sampling helper from PK-33.
fn main() {
    let args: Vec<_> = env::args().collect();
    let data = PathBuf::from(&args[1]);
    let load = |s: &str| fs::read(data.join(format!("{s}.pb"))).unwrap();
    let large = load("large");
    let numbers = load("numbers");
    let small = load("small");
    // Additional control with one long array, outside the official SX set.
    let mut long = peer::Large::decode(large.as_slice()).unwrap();
    long.records.truncate(1);
    long.records[0].counts = [0, 128, 1 << 14, 1 << 21, u32::MAX].repeat(512);
    let long = write_prost(&long);
    if args[2] == "check" {
        check::<native::Small, peer::Small>(&small);
        check_packed(&numbers, &large);
        for bytes in [&large, &long] {
            let shared = pbrs::rt::Bytes::copy_from_slice(bytes);
            for (mut a, mut b) in [
                (
                    native::Large::parse(bytes).unwrap(),
                    peer::Large::decode(bytes.as_slice()).unwrap(),
                ),
                (
                    native::Large::parse_bytes(shared.clone()).unwrap(),
                    peer::Large::decode(shared.clone()).unwrap(),
                ),
            ] {
                for _ in 0..2 {
                    assert_eq!(write_pbrs(&a), *bytes);
                    assert_eq!(write_prost(&b), *bytes);
                }
                assert_eq!(read_pbrs(&a), read_prost(&b));
                edit_pbrs(&mut a);
                edit_prost(&mut b);
                assert_eq!(write_pbrs(&a), write_prost(&b));
                assert_eq!(shared.as_ref(), bytes.as_slice());
            }
        }
        return;
    }
    let (shared, mode) = args[3]
        .strip_prefix("shared-")
        .map_or((false, &*args[3]), |s| (true, s));
    let n = args[4].parse().unwrap();
    let input = if mode == "long" { &long } else { &large };
    let owner = pbrs::rt::Bytes::copy_from_slice(input);
    // Promote Bytes once before timing. Both clients clone an already shared owner.
    let _other_owner = owner.clone();
    macro_rules! run {
        ($parse:expr, $from_bytes:expr, $read:ident, $write:ident, $edit:ident, $small:expr, $numbers:expr) => {{
            let parse = || {
                if shared {
                    $from_bytes(black_box(owner.clone()))
                } else {
                    $parse(black_box(input.as_slice()))
                }
            };
            match mode {
                "parse" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box(parse());
                    },
                ),
                "read" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box($read(&parse()));
                    },
                ),
                "first" => sample(n, 1, parse, |m| {
                    black_box($write(m));
                }),
                "again" => sample(
                    n,
                    1,
                    || {
                        let m = parse();
                        black_box($write(&m));
                        m
                    },
                    |m| {
                        black_box($write(m));
                    },
                ),
                "forward" | "long" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box($write(&parse()));
                    },
                ),
                "edit" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        let mut m = parse();
                        black_box($read(&m));
                        $edit(&mut m);
                        black_box($write(&m));
                    },
                ),
                "small" => sample(
                    n,
                    256,
                    || (),
                    |_| {
                        black_box($small(black_box(small.as_slice())));
                    },
                ),
                "numbers" => sample(
                    n,
                    16,
                    || (),
                    |_| {
                        black_box($numbers(black_box(numbers.as_slice())));
                    },
                ),
                _ => panic!("unknown operation"),
            }
        }};
    }
    match args[2].as_str() {
        "pbrs" => run!(
            |b| native::Large::parse(b).unwrap(),
            |b| native::Large::parse_bytes(b).unwrap(),
            read_pbrs,
            write_pbrs,
            edit_pbrs,
            |b| native::Small::parse(b).unwrap(),
            |b| native::Numbers::parse(b).unwrap()
        ),
        "prost" => run!(
            |b| peer::Large::decode(b).unwrap(),
            |b| peer::Large::decode(b).unwrap(),
            read_prost,
            write_prost,
            edit_prost,
            |b| peer::Small::decode(b).unwrap(),
            |b| peer::Numbers::decode(b).unwrap()
        ),
        _ => panic!("unknown library"),
    }
}
