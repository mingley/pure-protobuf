// prepare.sh supplies the generated SX modules, check(), and sample().
use pbrs::rt::Bytes;

fn fixture(raw: &[u8], case: &str) -> Vec<u8> {
    let original = peer::Small::decode(raw).unwrap();
    assert_eq!(original.message, "the request was not found");
    let mut msg = original;
    match case {
        "sx" => assert_eq!(msg.encode_to_vec(), raw),
        "len23" => msg.message.truncate(23),
        "len24" => msg.message.truncate(24),
        "frame33" | "frame34" => {
            msg = peer::Small {
                code: msg.code,
                message: msg.message,
                id: if case == "frame33" { 1 << 14 } else { 1 << 21 },
                ..Default::default()
            };
            assert_eq!(msg.encoded_len(), if case == "frame33" { 33 } else { 34 });
        }
        "unicode" => msg.message = "é東京".repeat(4),
        _ => panic!("unknown fixture"),
    }
    msg.encode_to_vec()
}

type Fields = (i32, u64, i64, bool, u64, u32, i32);

fn checksum(s: &[u8]) -> u64 {
    s.iter().copied().map(u64::from).sum()
}

fn read_pbrs(m: &native::Small) -> Fields {
    (
        m.code(),
        checksum(m.message().as_bytes()),
        m.id(),
        m.ok(),
        m.score().to_bits(),
        m.flags(),
        m.kind().0,
    )
}

fn read_prost(m: &peer::Small) -> Fields {
    (
        m.code,
        checksum(m.message.as_bytes()),
        m.id,
        m.ok,
        m.score.to_bits(),
        m.flags,
        m.kind,
    )
}

fn preflight(raw: &[u8]) {
    for case in ["sx", "len23", "len24", "frame33", "frame34", "unicode"] {
        let data = fixture(raw, case);
        let (p, r) = check::<native::Small, peer::Small>(&data);
        assert_eq!(p.message().as_bytes(), r.message.as_bytes());
        assert_eq!(read_pbrs(&p), read_prost(&r));
        let owner = Bytes::copy_from_slice(&data);
        let shared = native::Small::parse_bytes(owner.clone()).unwrap();
        let other = peer::Small::decode(owner.clone()).unwrap();
        drop(owner);
        assert_eq!(read_pbrs(&shared), read_prost(&r));
        assert_eq!(shared.message().as_bytes(), r.message.as_bytes());
        assert_eq!(other, r);
        let mut out = Vec::new();
        shared.encode(&mut out).unwrap();
        assert_eq!(out, data);
        assert_eq!(other.encode_to_vec(), data);
        if case != "unicode" {
            reject_invalid(&data, r.message.len());
        }
    }
}

fn reject_invalid(raw: &[u8], len: usize) {
    // Keep the field length and every scalar intact, including for a
    // truncated final codepoint. Both ownership paths must validate.
    assert_eq!(&raw[2..4], &[0x12, len as u8]);
    for suffix in [
        &[0xff][..],
        &[0xc0, 0x80],
        &[0xed, 0xa0, 0x80],
        &[0xe2, 0x82],
    ] {
        let mut bad = raw.to_vec();
        bad[4 + len - suffix.len()..4 + len].copy_from_slice(suffix);
        assert!(native::Small::parse(&bad).is_err());
        assert!(peer::Small::decode(bad.as_slice()).is_err());
        let owner = Bytes::from(bad);
        assert!(native::Small::parse_bytes(owner.clone()).is_err());
        assert!(peer::Small::decode(owner).is_err());
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let data = PathBuf::from(&args[1]);
    let raw = fs::read(data.join("small.pb")).unwrap();
    if args[2] == "check" {
        preflight(&raw);
        check_packed(
            &fs::read(data.join("numbers.pb")).unwrap(),
            &fs::read(data.join("large.pb")).unwrap(),
        );
        return;
    }
    let n = args[4].parse().unwrap();
    let input = fixture(&raw, &args[5]);
    let owner = Bytes::copy_from_slice(&input);
    // Promote the backing once before timing a clone per shared-input call.
    let shared = owner.clone();
    macro_rules! bench {
        ($parse:expr, $read:ident) => {{
            let run = |read: bool| {
                sample(
                    n,
                    256,
                    || (),
                    |_| {
                        let m = black_box($parse.unwrap());
                        if read {
                            black_box($read(&m));
                        }
                    },
                );
            };
            match args[3].as_str() {
                "slice-drop" | "shared-drop" => run(false),
                "slice-read" | "shared-read" => run(true),
                _ => panic!("unknown operation"),
            }
        }};
    }
    match (args[2].as_str(), args[3].split_once('-').unwrap().0) {
        ("pbrs", "slice") => bench!(native::Small::parse(black_box(input.as_slice())), read_pbrs),
        ("prost", "slice") => bench!(peer::Small::decode(black_box(input.as_slice())), read_prost),
        ("pbrs", "shared") => bench!(
            native::Small::parse_bytes(black_box(&shared).clone()),
            read_pbrs
        ),
        ("prost", "shared") => bench!(peer::Small::decode(black_box(&shared).clone()), read_prost),
        _ => panic!("unknown library or ownership"),
    }
    drop(owner);
}
