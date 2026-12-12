mod generated {
    include!("packet.rs");
}

use generated::Id;
use pbrs::Serialize;
use std::hint::black_box;
use std::time::Instant;

#[inline(never)]
fn update_and_write<const OWNED: bool>(
    message: &mut Id,
    buf: &mut Vec<u8>,
    mut value: i64,
    count: usize,
) {
    for _ in 0..count {
        value ^= 1;
        message.set_id(black_box(value));
        if OWNED {
            drop(black_box(message.serialize().unwrap()));
        } else {
            buf.clear();
            message.encode(buf).unwrap();
            black_box(buf.as_slice());
        }
    }
}

fn run<const OWNED: bool>(value: i64) {
    let mut message = Id::new();
    let mut buf = Vec::with_capacity(11);
    update_and_write::<OWNED>(&mut message, &mut buf, value, 1024);
    let start = Instant::now();
    update_and_write::<OWNED>(&mut message, &mut buf, value, 600_000);
    let elapsed = start.elapsed().as_nanos();
    assert_eq!(message.id(), value);
    assert_eq!(message.serialized_len(), message.serialize().unwrap().len());
    if !OWNED {
        assert_eq!(buf, message.serialize().unwrap());
    }
    println!("{elapsed}");
}

fn main() {
    let value = std::env::args().nth(1).unwrap().parse().unwrap();
    match std::env::args().nth(2).unwrap().as_str() {
        "owned" => run::<true>(value),
        "reused" => run::<false>(value),
        _ => panic!("expected owned or reused"),
    }
}
