// Appended to the locked generated ID consumer after input() and measure().
fn main() {
    use pbrs::rt::{PackedI64, Wire};

    let args: Vec<_> = std::env::args().collect();
    let op = args[1].as_str();
    let offset: usize = args[3].parse().unwrap();
    let count = args[4].parse().unwrap();
    let mut expected = input("blend", 256);
    match args[2].as_str() {
        "blend" => {}
        "shift" => expected.ids.rotate_left(1),
        "group" => expected.ids.sort_by_key(|&n| n >= 0),
        "scatter" => {
            let mut state = 937_u32;
            for i in (1..expected.ids.len()).rev() {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                expected
                    .ids
                    .swap(i, ((u64::from(state) * (i + 1) as u64) >> 32) as usize);
            }
        }
        _ => panic!("unknown layout"),
    }
    assert_eq!(expected.ids.iter().filter(|&&n| n < 0).count(), 64);
    let wire = expected.encode_to_vec();
    let header = 3;
    assert_eq!(wire[0], 10);
    assert_eq!(
        (wire[1] & 127) as usize + ((wire[2] as usize) << 7),
        wire.len() - header
    );
    assert!(offset < 64);
    let mut storage = vec![0; wire.len() + 63];
    let start = (offset + 64 - ((storage.as_ptr() as usize + header) % 64)) % 64;
    let bytes = &mut storage[start..start + wire.len()];
    bytes.copy_from_slice(&wire);
    let bytes: &[u8] = bytes;
    let payload = &bytes[header..];
    assert_eq!(payload.as_ptr() as usize % 64, offset);
    PackedI64::validate_bytes(payload).unwrap();
    assert!(PackedI64::validate_bytes(&[0x80; 10]).is_err());
    let p = p::Ids::parse(bytes).unwrap();
    let r = r::Ids::decode(bytes).unwrap();
    assert_eq!(p.ids().iter().collect::<Vec<_>>(), expected.ids);
    assert_eq!(r.ids, expected.ids);
    assert_eq!(p.serialize().unwrap(), wire);
    assert_eq!(r.encode_to_vec(), wire);

    match op {
        "validate" => measure(count, || {
            PackedI64::validate_bytes(black_box(payload)).unwrap()
        }),
        "message" => measure(count, || Wire::from_slice(black_box(bytes))),
        "payload" => measure(count, || Wire::from_slice(black_box(payload))),
        "parse" => measure(count, || p::Ids::parse(black_box(bytes)).unwrap()),
        "prost" => measure(count, || r::Ids::decode(black_box(bytes)).unwrap()),
        _ => panic!("unknown operation"),
    }
}
