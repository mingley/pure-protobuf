// Process one official wire fixture through both public Rust parsers.
use pbrs::gencode::TestAllTypesProto3;
use pbrs::{Parse, Serialize};
use std::io::{self, Read, Write};

fn main() {
    let index: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut wire = Vec::new();
    io::stdin().read_to_end(&mut wire).unwrap();
    let borrowed = TestAllTypesProto3::parse(&wire);
    let shared = TestAllTypesProto3::parse_bytes(wire.clone().into());
    if borrowed.is_err() && shared.is_err() {
        std::process::exit(2);
    }
    let mut borrowed = borrowed.unwrap();
    let mut shared = shared.unwrap();
    for message in [&mut borrowed, &mut shared] {
        // Force decoding and re-encoding rather than forwarding the input.
        let mut rebuilt = TestAllTypesProto3::new();
        rebuilt.set_packed_int64(message.packed_int64().iter());
        assert_eq!(rebuilt.serialize().unwrap(), wire);
        message.packed_int64_mut().set(index, -1);
    }
    let edited = borrowed.serialize().unwrap();
    assert_eq!(edited, shared.serialize().unwrap());
    io::stdout().write_all(&edited).unwrap();
}
