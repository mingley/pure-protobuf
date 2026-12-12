#![no_std]

extern crate alloc;
mod list;
use alloc::vec::Vec;
use list::List;
use wire::{Parse, Serialize};

pub fn check_setters() {
    let mut msg = List::parse(&[10, 1, 42]).unwrap();
    assert_eq!(msg.serialize().unwrap(), [10, 1, 42]);
    msg.set_a(alloc::vec![0]);
    msg.set_b([0]);
    msg.set_c([0]);
    msg.set_d([0]);
    msg.set_e([0]);
    msg.set_f([0]);
    msg.set_g([false]);
    msg.set_h([0]);
    msg.set_i([0]);
    msg.set_j([0]);
    msg.set_k([0.0]);
    msg.set_l([0]);
    msg.set_m([0]);
    msg.set_n([0.0]);

    // Repeated fields retain explicit default elements, including the enum.
    let mut expected = Vec::new();
    for field in 1..=14_u8 {
        let width = match field {
            1..=8 => 1,
            9..=11 => 4,
            _ => 8,
        };
        expected.extend([field << 3 | 2, width]);
        expected.resize(expected.len() + usize::from(width), 0);
    }
    assert_eq!(msg.serialized_len(), expected.len());
    assert_eq!(msg.serialize().unwrap(), expected);
    let mut output = alloc::vec![0x55];
    msg.encode(&mut output).unwrap();
    assert_eq!(output[0], 0x55);
    assert_eq!(&output[1..], expected);
    msg.set_a([]);
    assert_eq!(msg.serialize().unwrap(), &expected[3..]);
}
