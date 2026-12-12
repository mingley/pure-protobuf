mod generated {
    include!("packet.rs");
}

use generated::Id;
use pbrs::Serialize;
use std::hint::black_box;
use std::time::Instant;

#[inline(never)]
fn update_and_size(message: &mut Id, mut value: i64, count: usize) {
    for _ in 0..count {
        value ^= 1;
        message.set_id(black_box(value));
        black_box(message.serialized_len());
    }
}

fn main() {
    let mut message = Id::new();
    let value = std::env::args().nth(1).unwrap().parse().unwrap();
    update_and_size(&mut message, value, 1024);
    let start = Instant::now();
    update_and_size(&mut message, value, 4_000_000);
    println!("{}", start.elapsed().as_nanos());
    assert_eq!(message.id(), value);
    assert_eq!(message.serialized_len(), message.serialize().unwrap().len());
}
