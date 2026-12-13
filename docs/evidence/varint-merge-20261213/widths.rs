fn id_of_width(n: u32) -> r::Id {
    assert!((1..=10).contains(&n));
    let id = match n {
        4 => 123456789,
        10 => -1,
        _ => (1_i64 << (7 * (n - 1))) | 3,
    };
    let src = r::Id { id };
    assert_eq!(src.encoded_len(), 1 + n as usize);
    src
}

// One message with 80 occurrences of the same field in varying order.
// Both consumers must validate every occurrence and retain the last value.
fn mixed() -> Vec<u8> {
    let mut order: Vec<_> = (1..=10).cycle().take(80).collect();
    let mut seed = 193u32;
    for i in (1..order.len()).rev() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        order.swap(i, seed as usize % (i + 1));
    }
    order
        .into_iter()
        .flat_map(|n| id_of_width(n).encode_to_vec())
        .collect()
}
