// Use the original shuffled rows. Copy from a separate allocation so the
// reference slice is never the input to the write in this iteration.
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    let mode = args[2].as_str();
    let rows = inputs(args[3].parse().unwrap()).map(|row| {
        let source = row.wire.clone();
        assert_ne!(source.as_ptr(), row.wire.as_ptr());
        (row, source)
    });
    let n = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|v| v == "tails");
    let mut i = 0;
    let mut buf = Vec::with_capacity(11);
    let mut native = p::Id::new();
    let mut prost = r::Id::default();

    // Dispatch before timing. The three literal flags fold away in each arm.
    macro_rules! run {
        ($message:ident, $merge:ident, $copy:literal, $observe:literal, $reference:literal) => {
            sample(n, tails, || {
                i = (i + 1) % rows.len();
                let (row, source) = black_box(&rows[i]);
                buf.clear();
                if $copy {
                    buf.extend_from_slice(source);
                } else {
                    row.$message.encode(&mut buf).unwrap();
                }
                if $observe {
                    black_box(buf.as_slice());
                }
                let input = if $reference { &row.wire } else { &buf };
                black_box(&mut $message).$merge(input.as_slice()).unwrap();
            })
        };
    }

    macro_rules! cases {
        ($m:ident, $merge:ident) => {
            match mode {
                "encode" => run!($m, $merge, false, true, false),
                "encoderef" => run!($m, $merge, false, true, true),
                "copy" => run!($m, $merge, true, true, false),
                "copyref" => run!($m, $merge, true, true, true),
                "quietencode" => run!($m, $merge, false, false, false),
                "quietencoderef" => run!($m, $merge, false, false, true),
                "quietcopy" => run!($m, $merge, true, false, false),
                "quietcopyref" => run!($m, $merge, true, false, true),
                "read" => sample(n, tails, || {
                    i = (i + 1) % rows.len();
                    let (row, _) = black_box(&rows[i]);
                    black_box(&mut $m).$merge(row.wire.as_slice()).unwrap();
                }),
                _ => panic!("unknown operation"),
            }
        };
    }

    match peer {
        "clock" => return sample(n, tails, || black_box(())),
        // Retain the within-pbrs caller control. Its input is already valid.
        "pbrs" if mode == "typed" => sample(n, tails, || {
            i = (i + 1) % rows.len();
            let (row, _) = black_box(&rows[i]);
            buf.clear();
            row.native.encode(&mut buf).unwrap();
            black_box(buf.as_slice());
            black_box(&mut native).merge_from(row.native.as_view());
        }),
        "pbrs" => cases!(native, merge_from_bytes),
        "prost" => cases!(prost, merge),
        _ => panic!("unknown peer"),
    }

    assert_eq!(i, (2048 + n as usize) % rows.len());
    let (row, source) = &rows[i];
    assert_eq!(*source, row.wire);
    if mode != "read" {
        assert_eq!(buf, row.wire);
    }
    if peer == "pbrs" {
        assert_eq!(native.id(), row.prost.id);
        assert_eq!(native.serialized_len(), row.wire.len());
        assert_eq!(native.serialize().unwrap(), row.wire);
    } else {
        assert_eq!(prost, row.prost);
        assert_eq!(prost.encode_to_vec(), row.wire);
    }
}
