// replay.sh prefixes the proof consumer's counting allocator.
use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3 as Msg};
use std::hint::black_box;

fn input(n: usize) -> Vec<u8> {
    let mut data = Vec::new();
    if n > 0 {
        data.extend([0xda, 4]); // packed_int32, field 75
        match n {
            16 => data.push(16),
            4096 => data.extend([0x80, 0x20]),
            _ => unreachable!(),
        }
        data.extend(std::iter::repeat_n(1, n));
    }
    data.extend([0x8a, 5, 4, 42, 0, 0, 0]); // packed_fixed32, field 81
    data
}

fn main() {
    println!("length,action,discard_calls,discard_bytes,refill_calls,refill_bytes");
    for n in [0, 16, 4096] {
        let wire = input(n);
        for action in ["clear", "replace", "check", "skip"] {
            if action == "skip" && n != 0 {
                continue;
            }
            let mut msg = Msg::parse(&wire).unwrap();
            count::start();
            let m = black_box(&mut msg);
            match action {
                "clear" => m.packed_int32_mut().clear(),
                "replace" => m.set_packed_int32([]),
                "check" => {
                    if !m.packed_int32().is_empty() {
                        m.packed_int32_mut().clear();
                    }
                }
                "skip" => {}
                _ => unreachable!(),
            }
            let (calls, bytes) = count::stop();
            assert_eq!(msg.serialize().unwrap(), input(0));
            count::start();
            black_box(&mut msg).packed_int32_mut().push(9);
            let (refill, size) = count::stop();
            assert_eq!(
                msg.serialize().unwrap(),
                [0xda, 4, 1, 9, 0x8a, 5, 4, 42, 0, 0, 0]
            );
            println!("{n},{action},{calls},{bytes},{refill},{size}");
        }
    }
}
