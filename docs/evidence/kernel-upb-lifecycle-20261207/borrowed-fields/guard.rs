use protobuf::{ClearAndParse, MergeFrom, Parse, Serialize};
#[allow(nonstandard_style, unused)]
mod generated;
use generated::Wide;
#[allow(nonstandard_style, unused)]
mod cases {
    mod generated {
        include!("../../../stages/src/cases.rs");
    }
    pub use generated::*;
}
fn varint(wire: &mut Vec<u8>, mut n: u32) {
    while n >= 128 {
        wire.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    wire.push(n as u8);
}
fn fields(items: &[(u32, u32)]) -> Vec<u8> {
    let mut out = vec![];
    for &(field, n) in items {
        varint(&mut out, field << 3);
        varint(&mut out, n);
    }
    out
}
fn verify() {
    let unknown = fields(&[(100, 12)]);
    let wire = fields(&[
        (1, 1),
        (63, 6),
        (64, 0),
        (65, 8),
        (66, 9),
        (67, 0),
        (68, 1),
        (68, 2),
        (100, 12),
    ]);
    let message = Wide::parse(&wire).unwrap();
    assert!(message.has_n63() && message.n63() == 6);
    assert!(message.has_n64() && message.n64() == 0);
    assert!(!message.has_a() && message.has_b() && message.b() == 9);
    assert!(message.has_last() && message.last() == 0);
    assert_eq!(message.many().iter().collect::<Vec<_>>(), [1, 2]);
    let mut copy = message.clone();
    let mut src = Wide::new();
    src.set_id(2);
    src.set_a(0);
    copy.merge_from(src.as_view());
    assert!(copy.has_a() && copy.a() == 0 && !copy.has_b() && copy.has_n64());
    assert!(copy.serialize().unwrap().ends_with(&unknown));
    copy.clear_and_parse(&fields(&[(1, 7)])).unwrap();
    assert!(!copy.has_n64() && !copy.has_b() && !copy.has_last());
    assert!(Wide::parse(&fields(&[(65, 8)])).is_err());
    assert!(Wide::parse_dont_enforce_required(&fields(&[(65, 8)]))
        .unwrap()
        .has_a());
}

fn consume(stage: &str, wire: &[u8]) -> (i32, i32) {
    if stage == "map" {
        let msg = cases::Headers::parse(std::hint::black_box(wire)).unwrap();
        let (k, v) = msg.h().iter().next().unwrap();
        (i32::from(k.as_bytes() == b"k"), i32::from(v.as_bytes() == b"abcdefg") * 7)
    } else if stage == "packed" {
        let msg = cases::Ids::parse(std::hint::black_box(wire)).unwrap();
        (msg.ids().get(0).unwrap() as i32, msg.ids().get(1).unwrap() as i32)
    } else if stage == "child" {
        let msg = cases::Node::parse(std::hint::black_box(wire)).unwrap();
        (msg.n(), msg.child().n())
    } else if stage == "sparse_high_tag" {
        let msg = generated::Sparse::parse(std::hint::black_box(wire)).unwrap();
        (msg.id(), msg.far())
    } else {
        let msg = Wide::parse(std::hint::black_box(wire)).unwrap();
        let value = if stage == "wide_oneof" {
            msg.b()
        } else {
            msg.n64()
        };
        (msg.id(), value)
    }
}

fn cpu_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) },
        0
    );
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}
fn main() {
    verify();
    let Some(stage) = std::env::args().nth(1) else {
        return;
    };
    let wire = match stage.as_str() {
        "map" => b"\x0a\x0c\x0a\x01k\x12\x07abcdefg".to_vec(),
        "packed" => vec![10,2,1,7],
        "child" => vec![8,1,18,2,8,7],
        "wide_near" => fields(&[(1, 1), (64, 7)]),
        "wide_oneof" => fields(&[(1, 1), (64, 8), (65, 2), (66, 7), (68, 3)]),
        "sparse_high_tag" => fields(&[(1, 1), (4095, 7)]),
        _ => panic!("unknown stage"),
    };
    let run = |n| {
        let mut sum = 0;
        for _ in 0..n {
            let (a, b) = consume(&stage, &wire);
            sum += i64::from(a + b);
        }
        assert_eq!(sum, i64::from(n) * 8);
    };
    let n = 80_000;
    run(n / 8);
    let start = cpu_ns();
    run(n);
    println!("{n},{}", cpu_ns() - start);
}
