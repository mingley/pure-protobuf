// Appended to the proof consumer's two generated modules and measurement helpers.
#[allow(unused, nonstandard_style)]
mod control {
    include!(concat!(env!("OUT_DIR"), "/pbrs/control.rs"));
}
#[allow(unused)]
mod google {
    pub mod protobuf {
        include!(concat!(env!("OUT_DIR"), "/prost/google.protobuf.rs"));
    }
}
#[allow(unused)]
mod grpc {
    pub mod testing {
        include!(concat!(env!("OUT_DIR"), "/prost/grpc.testing.rs"));
    }
}

fn fixture(case: &str) -> (Vec<u8>, i64) {
    let mut bytes = vec![];
    let mut expected = 0;
    match case {
        "empty0" | "client1" | "server1" | "workers2" => {
            for (tag, child_tag, value) in [(26, 17, 3), (34, 9, 7)] {
                if case == "workers2"
                    || case == "client1" && tag == 26
                    || case == "server1" && tag == 34
                {
                    bytes.extend([tag, 9, child_tag]);
                    bytes.extend((value as f64).to_le_bytes());
                    expected += value;
                }
            }
        }
        _ => {
            if !case.starts_with("other") {
                for i in 1..=16u8 {
                    bytes.extend([10, 2, 8, i]);
                    expected += i64::from(i);
                }
            }
            if case.starts_with("other") || case.starts_with("both") {
                bytes.extend([18, 4, 3, 5, 7, 9]);
                expected += 24;
            }
        }
    }
    (bytes, expected)
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = args[1].as_str();
    let n = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|v| v == "tails");
    if peer == "clock" {
        return sample(n, tails, || black_box(()));
    }
    let case = if tails {
        args[2].clone()
    } else {
        format!("{}{}", args[2], args[3])
    };
    let (wire, expected) = fixture(&case);
    macro_rules! check {
        ($p:ty, $r:ty, $msg:ident, $left:expr, $right:expr) => {{
            let ours = |data: &[u8]| {
                let $msg = <$p>::parse(data).unwrap();
                $left
            };
            let other = |data: &[u8]| {
                let $msg = <$r>::decode(data).unwrap();
                $right
            };
            let left = <$p>::parse(&wire).unwrap().serialize().unwrap();
            let right = <$r>::decode(wire.as_slice()).unwrap().encode_to_vec();
            assert_eq!(left, wire);
            assert_eq!(right, wire);
            assert_eq!(ours(&right), expected);
            assert_eq!(other(&left), expected);
            let mut extra = wire.clone();
            extra.extend([0xa0, 0x06, 0x7b]); // Unknown field 100, varint 123.
            assert_eq!(<$p>::parse(&extra).unwrap().serialize().unwrap(), extra);
            assert_eq!(ours(&extra), expected);
            match peer {
                "verify" => println!(
                    "{case} {} {} {expected} {wire:02x?}",
                    std::mem::size_of::<$p>(),
                    std::mem::size_of::<$r>()
                ),
                "pbrs" => sample(n, tails, || {
                    black_box(ours(black_box(wire.as_slice())));
                }),
                "prost" => sample(n, tails, || {
                    black_box(other(black_box(wire.as_slice())));
                }),
                _ => panic!("unknown peer"),
            }
        }};
    }
    macro_rules! run {
        ($ty:ident, $child:ident $(, $sibling:ident)?) => {{
            check!(
                p::$ty, r::$ty, m,
                m.$child().iter().map(|c| i64::from(c.id())).sum::<i64>()
                    $(+ m.$sibling().iter().sum::<i64>())?,
                m.$child.iter().map(|c| i64::from(c.id)).sum::<i64>()
                    $(+ m.$sibling.iter().copied().sum::<i64>())?
            )
        }};
    }
    match case.as_str() {
        "named5" => run!(NestedFive, repeated_nested_message, a),
        "named6" => run!(NestedSix, repeated_nested_message, a),
        "renamed0" => run!(Readings, readings_nested_message),
        "renamed5" | "otherrenamed5" | "bothrenamed5" => {
            run!(ReadingsFive, readings_nested_message, a)
        }
        "renamed6" | "otherrenamed6" | "bothrenamed6" => {
            run!(ReadingsSix, readings_nested_message, a)
        }
        "empty0" | "client1" | "server1" | "workers2" => check!(
            control::ScenarioResult,
            grpc::testing::ScenarioResult,
            m,
            m.client_stats()
                .iter()
                .map(|c| c.time_elapsed() as i64)
                .sum::<i64>()
                + m.server_stats()
                    .iter()
                    .map(|c| c.time_elapsed() as i64)
                    .sum::<i64>(),
            m.client_stats
                .iter()
                .map(|c| c.time_elapsed as i64)
                .sum::<i64>()
                + m.server_stats
                    .iter()
                    .map(|c| c.time_elapsed as i64)
                    .sum::<i64>()
        ),
        _ => panic!("unknown case"),
    }
}
