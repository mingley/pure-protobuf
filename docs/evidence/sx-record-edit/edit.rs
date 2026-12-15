// prepare.sh supplies the SX modules and sampling helpers.
fn main() {
    use pbrs::rt::{Bytes, PackedCodec, VarintI32, VarintU32};
    let args: Vec<_> = env::args().collect();
    let large = fs::read(PathBuf::from(&args[1]).join("large.pb")).unwrap();
    let fixture = |n, counts: &[u32]| {
        let mut m = peer::Large::decode(large.as_slice()).unwrap();
        m.records.truncate(n);
        for r in &mut m.records {
            r.counts = counts.to_vec();
        }
        write_prost(&m)
    };
    let widths = [0, 128, 1 << 14, 1 << 21, u32::MAX];
    let mixed = fixture(1000, &widths);
    let long = fixture(1, &widths.repeat(512));
    let singles = fixture(1000, &[1, 2, 3, 4]);
    let unsigned = widths.repeat(128);
    let signed = [0, -1, 128, 1 << 21, i32::MIN].repeat(128);
    let control = |out: &mut Vec<u8>, neg: bool, native: bool| match (neg, native) {
        (true, true) => VarintI32::encode(black_box(&signed), out),
        (false, true) => VarintU32::encode(black_box(&unsigned), out),
        (true, false) => {
            for &x in black_box(&signed) {
                prost::encoding::encode_varint(x as u64, out);
            }
        }
        (false, false) => {
            for &x in black_box(&unsigned) {
                prost::encoding::encode_varint(u64::from(x), out);
            }
        }
    };
    if args[2] == "check" {
        for bytes in [&large, &mixed, &long, &singles] {
            let shared = Bytes::copy_from_slice(bytes);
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
                assert_eq!(read_pbrs(&a), read_prost(&b));
                assert_eq!(write_pbrs(&a), *bytes);
                assert_eq!(write_prost(&b), *bytes);
                edit_pbrs(&mut a);
                edit_prost(&mut b);
                for _ in 0..2 {
                    assert_eq!(write_pbrs(&a), write_prost(&b));
                }
                assert_eq!(read_pbrs(&a), read_prost(&b));
                assert_eq!(shared.as_ref(), bytes.as_slice());
            }
        }
        for neg in [true, false] {
            let (mut a, mut b) = (vec![1, 2, 3], vec![1, 2, 3]);
            control(&mut a, neg, true);
            control(&mut b, neg, false);
            assert_eq!(a, b);
        }
        return;
    }
    let native = match args[2].as_str() {
        "pbrs" => true,
        "prost" => false,
        _ => panic!("unknown library"),
    };
    let (shared, mode) = args[3]
        .strip_prefix("shared-")
        .map_or((false, &*args[3]), |s| (true, s));
    let n = args[4].parse().unwrap();
    if matches!(mode, "signed" | "prefilled") {
        sample(
            n,
            1,
            || {
                let mut out = Vec::with_capacity(4096);
                out.extend([1, 2, 3]);
                out
            },
            |out| {
                control(out, mode == "signed", native);
                black_box(out);
            },
        );
        return;
    }
    let bytes = match mode {
        "long" => &long,
        "mixed" => &mixed,
        "singles" => &singles,
        _ => &large,
    };
    let owner = Bytes::copy_from_slice(bytes);
    let _other = owner.clone();
    macro_rules! run {
        ($slice:expr, $owner:expr, $read:ident, $append:ident, $write:ident) => {{
            let parse = || {
                if shared {
                    $owner(black_box(owner.clone()))
                } else {
                    $slice(black_box(bytes.as_slice()))
                }
            };
            let read = || {
                let m = parse();
                black_box($read(&m));
                m
            };
            let edited = || {
                let mut m = read();
                $append(&mut m);
                m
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
                "read" => sample(n, 1, parse, |m| {
                    black_box($read(m));
                }),
                "append" => sample(n, 1, read, |m| $append(m)),
                "first" | "again" | "write" | "rewrite" => sample(
                    n,
                    1,
                    || {
                        let m = if matches!(mode, "write" | "rewrite") {
                            edited()
                        } else {
                            parse()
                        };
                        if matches!(mode, "again" | "rewrite") {
                            black_box($write(&m));
                        }
                        m
                    },
                    |m| {
                        black_box($write(m));
                    },
                ),
                "forward" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box($write(&parse()));
                    },
                ),
                "edit" | "mixed" | "long" | "singles" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box($write(&edited()));
                    },
                ),
                _ => panic!("unknown operation"),
            }
        }};
    }
    if native {
        run!(
            |b| native::Large::parse(b).unwrap(),
            |b| native::Large::parse_bytes(b).unwrap(),
            read_pbrs,
            edit_pbrs,
            write_pbrs
        );
    } else {
        run!(
            |b| peer::Large::decode(b).unwrap(),
            |b| peer::Large::decode(b).unwrap(),
            read_prost,
            edit_prost,
            write_prost
        );
    }
}
