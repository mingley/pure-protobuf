// All layouts encode the same sequence. Field 1 admits both wire forms.
fn segments(ids: &[i64], layout: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let packed = |slice: &[i64], out: &mut Vec<u8>| {
        r::Ids {
            ids: slice.to_vec(),
        }
        .encode(out)
        .unwrap();
    };
    match layout {
        "single" => packed(ids, &mut out),
        "mixed" | "pair" | "unpacked" => {
            let (start, end) = match layout {
                "mixed" => (ids.len() / 2, ids.len() / 2 + 1),
                "pair" => (ids.len() / 2, ids.len() / 2 + 2),
                _ => (0, ids.len()),
            };
            packed(&ids[..start], &mut out);
            for &id in &ids[start..end] {
                out.push(8);
                pbrs::rt::encode_varint(&mut out, id as u64);
            }
            packed(&ids[end..], &mut out);
        }
        _ => panic!("unknown layout"),
    }
    out
}

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let peer = args[1].as_str();
    let case = args[2].as_str();
    let n: usize = args[3].parse().unwrap();
    let iters: u64 = args[4].parse().unwrap();
    let op = ["parse", "read", "append"]
        .into_iter()
        .find(|prefix| case.starts_with(prefix))
        .unwrap();
    let expected = input("blend", n);
    let bytes = segments(&expected.ids, &case[op.len()..]);
    let canonical = expected.encode_to_vec();
    let mut p = p::Ids::parse(&bytes).unwrap();
    let mut r = r::Ids::decode(bytes.as_slice()).unwrap();
    assert_eq!(p.ids().iter().collect::<Vec<_>>(), expected.ids);
    assert_eq!(r.ids, expected.ids);
    assert_eq!(p.serialize().unwrap(), canonical);
    assert_eq!(r.encode_to_vec(), canonical);
    for id in [99, -7] {
        p.ids_mut().push(id);
        r.ids.push(id);
        assert_eq!(p.serialize().unwrap(), r.encode_to_vec());
    }
    // A later field cannot complete a varint within the preceding field.
    let mut invalid = bytes.clone();
    invalid.extend_from_slice(&[10, 1, 128, 10, 1, 1]);
    assert!(p::Ids::parse(&invalid).is_err());
    assert!(r::Ids::decode(invalid.as_slice()).is_err());

    match (op, peer) {
        ("parse", "pbrs") => measure(iters, || p::Ids::parse(black_box(&bytes)).unwrap()),
        ("parse", "prost") => measure(iters, || {
            r::Ids::decode(black_box(bytes.as_slice())).unwrap()
        }),
        ("read", "pbrs") => measure(iters, || {
            p::Ids::parse(black_box(&bytes))
                .unwrap()
                .ids()
                .iter()
                .sum::<i64>()
        }),
        ("read", "prost") => measure(iters, || {
            r::Ids::decode(black_box(bytes.as_slice()))
                .unwrap()
                .ids
                .iter()
                .sum::<i64>()
        }),
        ("append", "pbrs") => measure(iters, || {
            let mut m = p::Ids::parse(black_box(&bytes)).unwrap();
            black_box(m.ids().iter().sum::<i64>());
            m.ids_mut().push(99);
            m.ids_mut().push(-7);
            m
        }),
        ("append", "prost") => measure(iters, || {
            let mut m = r::Ids::decode(black_box(bytes.as_slice())).unwrap();
            black_box(m.ids.iter().sum::<i64>());
            m.ids.push(99);
            m.ids.push(-7);
            m
        }),
        _ => panic!("unknown operation"),
    }
}
