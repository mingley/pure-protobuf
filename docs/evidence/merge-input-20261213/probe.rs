// Both peers use the same row stride, order, index and output observation.
struct Row {
    native: p::Id,
    prost: r::Id,
    wire: Vec<u8>,
}

fn inputs(mut seed: u32) -> [Row; 100] {
    let mut rows = std::array::from_fn(|i| {
        let mut prost = id_of_width((i % 10 + 1) as u32);
        prost.id ^= ((i / 10) as i64) << 3;
        let wire = prost.encode_to_vec();
        assert_eq!(wire.len(), 2 + i % 10);
        let native = p::Id::parse(&wire).unwrap();
        assert_eq!(native.id(), prost.id);
        assert_eq!(native.serialize().unwrap(), wire);
        Row {
            native,
            prost,
            wire,
        }
    });
    for i in (1..rows.len()).rev() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        rows.swap(i, seed as usize % (i + 1));
    }
    rows
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    let mode = args[2].as_str();
    let rows = inputs(args[3].parse().unwrap());
    let n = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|v| v == "tails");
    let mut i = 0;
    let mut buf = Vec::with_capacity(11);
    let mut native = p::Id::new();
    let mut prost = r::Id::default();

    macro_rules! cycle {
        ($row:ident, $work:block) => {
            sample(n, tails, || {
                i = (i + 1) % rows.len();
                let $row = black_box(&rows[i]);
                $work
            })
        };
    }

    macro_rules! emit {
        ($source:expr) => {{
            buf.clear();
            $source.encode(&mut buf).unwrap();
            black_box(buf.as_slice());
        }};
    }

    macro_rules! bytes {
        ($message:ident, $merge:ident) => {{
            match mode {
                "encode" => cycle!(row, {
                    emit!(row.$message);
                }),
                "read" => cycle!(row, {
                    black_box(&mut $message)
                        .$merge(row.wire.as_slice())
                        .unwrap();
                }),
                // Only the merged value escapes each iteration here.
                "relay" => cycle!(row, {
                    buf.clear();
                    row.$message.encode(&mut buf).unwrap();
                    black_box(&mut $message).$merge(buf.as_slice()).unwrap();
                }),
                "fresh" => cycle!(row, {
                    emit!(row.$message);
                    black_box(&mut $message).$merge(buf.as_slice()).unwrap();
                }),
                "split" => cycle!(row, {
                    emit!(row.$message);
                    black_box(&mut $message)
                        .$merge(row.wire.as_slice())
                        .unwrap();
                }),
                _ => panic!("unknown operation"),
            }
        }};
    }

    match peer {
        "clock" => return sample(n, tails, || black_box(())),
        "pbrs" if mode == "typed" => cycle!(row, {
            emit!(row.native);
            black_box(&mut native).merge_from(row.native.as_view());
        }),
        "pbrs" => bytes!(native, merge_from_bytes),
        "prost" => bytes!(prost, merge),
        _ => panic!("unknown peer"),
    }

    assert_eq!(i, (2048 + n as usize) % rows.len());
    if mode != "read" {
        assert_eq!(buf, rows[i].wire);
    }
    if mode != "encode" {
        if peer == "pbrs" {
            assert_eq!(native.id(), rows[i].prost.id);
            assert_eq!(native.serialized_len(), rows[i].wire.len());
            assert_eq!(native.serialize().unwrap(), rows[i].wire);
        } else {
            assert_eq!(prost, rows[i].prost);
            assert_eq!(prost.encode_to_vec(), rows[i].wire);
        }
    }
}
