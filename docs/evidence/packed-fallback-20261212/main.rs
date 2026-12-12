mod list;
use list::List;
use pbrs::{Parse, Serialize};

fn check(msg: &List, expected: &[u8]) {
    assert_eq!(msg.serialized_len(), expected.len());
    let mut out = Vec::with_capacity(expected.len() + 1);
    out.push(0x55);
    msg.encode(&mut out).unwrap();
    assert_eq!(out[0], 0x55);
    assert_eq!(&out[1..], expected);
    assert_eq!(msg.serialize().unwrap(), expected);
    assert_eq!(
        List::parse(expected).unwrap().serialize().unwrap(),
        expected
    );
}

fn main() {
    let mut input = Vec::new();
    let mut expected = Vec::new();
    for field in 1..=14u8 {
        let (wire, width) = match field {
            1..=8 => (0, 1),
            9..=11 => (5, 4),
            _ => (1, 8),
        };
        let packed = field << 3 | 2;
        input.extend([packed, 0, packed]);
        if width == 1 {
            input.extend([2, 0x81, 0]);
        } else {
            input.extend([width, 1]);
            input.resize(input.len() + usize::from(width) - 1, 0);
        }
        input.push(field << 3 | wire);
        input.resize(input.len() + usize::from(width), 0);
        expected.extend([packed, width * 2, 1]);
        expected.resize(expected.len() + usize::from(width * 2) - 1, 0);
    }
    let mut msg = List::parse(&input).unwrap();
    check(&msg, &expected);
    msg.a_mut().clear();
    msg.b_mut().clear();
    msg.c_mut().clear();
    msg.d_mut().clear();
    msg.e_mut().clear();
    msg.f_mut().clear();
    msg.g_mut().clear();
    msg.h_mut().clear();
    msg.i_mut().clear();
    msg.j_mut().clear();
    msg.k_mut().clear();
    msg.l_mut().clear();
    msg.m_mut().clear();
    msg.n_mut().clear();
    check(&msg, &[]);
    msg.h_mut().push(1);
    msg.i_mut().push(42);
    check(&msg, &[66, 1, 1, 74, 4, 42, 0, 0, 0]);
}
