// Every timing sample consumes the entire mixed() message. Precompute
// borrowed slices so no per-field boundary scan is charged to either peer.
use pbrs::ClearAndParse;
use std::io::Write;

const GROUPS: [usize; 6] = [1, 2, 4, 8, 16, 80];

fn check(p: &p::Id, r: &r::Id, expected: i64) {
    assert_eq!((p.id(), r.id), (expected, expected));
    assert_eq!(p.serialized_len(), r.encoded_len());
    assert_eq!(p.serialize().unwrap(), r.encode_to_vec());
}

fn splits<'a>(bytes: &'a [u8], ends: &[usize], group: usize) -> Vec<&'a [u8]> {
    assert!(GROUPS.contains(&group));
    (0..80)
        .step_by(group)
        .map(|i| &bytes[ends[i]..ends[i + group]])
        .collect()
}

fn initial() -> (p::Id, r::Id) {
    let prost = r::Id { id: 5 };
    (p::Id::parse(&prost.encode_to_vec()).unwrap(), prost)
}

fn verify(bytes: &[u8], ends: &[usize], values: &[i64]) {
    let (mut complete, mut incomplete) = (0, 0);
    for group in GROUPS {
        let (mut native, mut prost) = initial();
        for (i, chunk) in splits(bytes, ends, group).iter().copied().enumerate() {
            let start = i * group;
            let end = start + group;
            // Keep the last tag. Try every incomplete payload, including zero bytes.
            for cut in ends[end - 1] + 1..ends[end] {
                let mut p = p::Id::parse(&native.serialize().unwrap()).unwrap();
                let mut r = prost.clone();
                check(&p, &r, values[start]);
                let partial = &bytes[ends[start]..cut];
                assert!(p.merge_from_bytes(partial).is_err());
                assert!(r.merge(partial).is_err());
                check(&p, &r, values[end - 1]);
                // Resume at the last incomplete field, without replaying earlier fields.
                let last = &bytes[ends[end - 1]..ends[end]];
                p.merge_from_bytes(last).unwrap();
                r.merge(last).unwrap();
                check(&p, &r, values[end]);
                incomplete += 1;
            }
            native.merge_from_bytes(chunk).unwrap();
            prost.merge(chunk).unwrap();
            check(&native, &prost, values[end]);
            complete += 1;
        }
    }
    assert_eq!((complete, incomplete), (156, 860));
    eprintln!("{complete} complete calls, {incomplete} truncated calls and recoveries matched");
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let bytes = mixed();
    assert_eq!(bytes.len(), 520);
    let mut ends = vec![0];
    let mut values = vec![5];
    while *ends.last().unwrap() < bytes.len() {
        let start = *ends.last().unwrap();
        assert_eq!(bytes[start], 8);
        let mut end = start + 1;
        while bytes[end] >= 128 {
            end += 1;
        }
        let src = id_of_width((end - start) as u32);
        assert_eq!(src.encode_to_vec(), &bytes[start..=end]);
        values.push(src.id);
        ends.push(end + 1);
    }
    assert_eq!(ends.len(), 81);
    if args[1] == "verify" {
        verify(&bytes, &ends, &values);
        std::io::stdout().write_all(&bytes).unwrap();
        return;
    }
    let n = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|v| v == "tails");
    if args[1] == "clock" {
        return sample(n, tails, || black_box(()));
    }
    let count = if tails {
        args[2].strip_prefix("split").unwrap()
    } else {
        assert_eq!(args[2], "split");
        args[3].as_str()
    };
    let chunks = splits(&bytes, &ends, count.parse().unwrap());
    let (mut native, mut prost) = initial();
    // Same two barriers per 520 bytes, independent of the number of calls.
    macro_rules! run {
        ($dst:ident, $merge:ident) => {
            sample(n, tails, || {
                let dst = black_box(&mut $dst);
                for &chunk in black_box(chunks.as_slice()) {
                    dst.$merge(chunk).unwrap();
                }
            })
        };
    }
    match args[1].as_str() {
        "pbrs" => run!(native, merge_from_bytes),
        "prost" => run!(prost, merge),
        _ => panic!("unknown peer"),
    }
    let expected = id_of_width((ends[80] - ends[79] - 1) as u32);
    if args[1] == "pbrs" {
        check(&native, &expected, values[80]);
    } else {
        assert_eq!(prost, expected);
    }
}
