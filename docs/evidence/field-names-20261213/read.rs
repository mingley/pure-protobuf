// Appended to the proof crate's generated modules and measurement helpers.
fn input(kind: &str) -> (Vec<u8>, i64) {
    let mut data = Vec::new();
    let mut sum = 0;
    if kind == "fixed" || kind == "bothfixed" {
        data.extend([10, 64]);
        for i in 1u32..=16 {
            data.extend(i.to_le_bytes());
            sum += i64::from(i);
        }
    } else if kind == "nested" || kind == "bothnested" {
        for i in 1u8..=16 {
            data.extend([10, 2, 8, i]);
            sum += i64::from(i);
        }
    }
    if kind.starts_with("other") || kind.starts_with("both") {
        data.extend([18, 4, 3, 5, 7, 9]);
        sum += 24;
    }
    (data, sum)
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    let n = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|v| v == "tails");
    if peer == "clock" {
        return sample(n, tails, || black_box(()));
    }
    let kind = args[2].trim_end_matches(|c: char| c.is_ascii_digit());
    let count = if tails {
        &args[2][kind.len()..]
    } else {
        &args[3]
    };
    let (wire, expected) = input(kind);

    // Touch every scalar in the target and every populated sibling. The
    // checksum crosses the optimization barrier. Both objects then drop.
    macro_rules! run {
        ($ty:ident, $field:ident, $p:expr, $r:expr $(, $other:ident)?) => {{
            let native = |data: &[u8]| {
                let msg = p::$ty::parse(data).unwrap();
                let sum = msg.$field().iter().map($p).sum::<i64>();
                sum $(+ msg.$other().iter().sum::<i64>())?
            };
            let prost = |data: &[u8]| {
                let msg = r::$ty::decode(data).unwrap();
                let sum = msg.$field.iter().map($r).sum::<i64>();
                sum $(+ msg.$other.iter().copied().sum::<i64>())?
            };
            let left = p::$ty::parse(&wire).unwrap().serialize().unwrap();
            let right = r::$ty::decode(wire.as_slice()).unwrap().encode_to_vec();
            assert_eq!(left, wire);
            assert_eq!(right, wire);
            assert_eq!(native(&right), expected);
            assert_eq!(prost(&left), expected);
            match peer {
                "verify" => println!("{kind}{count} {} {} {expected} {wire:02x?}",
                    std::mem::size_of::<p::$ty>(), std::mem::size_of::<r::$ty>()),
                "pbrs" => sample(n, tails, || { black_box(native(black_box(wire.as_slice()))); }),
                "prost" => sample(n, tails, || { black_box(prost(black_box(wire.as_slice()))); }),
                _ => panic!("unknown peer"),
            }
        }};
    }
    match (kind, count) {
        ("fixed", "0") => run!(Fixed, packed_fixed32, i64::from, |x| i64::from(*x)),
        ("nested", "0") => run!(
            Nested,
            repeated_nested_message,
            |x| i64::from(x.id()),
            |x| i64::from(x.id)
        ),
        ("fixed" | "otherfixed" | "bothfixed", "5") => {
            run!(FixedFive, packed_fixed32, i64::from, |x| i64::from(*x), a)
        }
        ("fixed" | "otherfixed" | "bothfixed", "6") => {
            run!(FixedSix, packed_fixed32, i64::from, |x| i64::from(*x), a)
        }
        ("nested" | "othernested" | "bothnested", "5") => {
            run!(
                NestedFive,
                repeated_nested_message,
                |x| i64::from(x.id()),
                |x| i64::from(x.id),
                a
            )
        }
        ("nested" | "othernested" | "bothnested", "6") => {
            run!(
                NestedSix,
                repeated_nested_message,
                |x| i64::from(x.id()),
                |x| i64::from(x.id),
                a
            )
        }
        _ => panic!("unknown case"),
    }
}
