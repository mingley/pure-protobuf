pub fn varint_len(value: u64) -> u64 {
    if value < 0x80 {
        return 1;
    }
    // Each byte carries seven bits. For 1..=64 significant bits, the
    // number of extra bytes is floor(9 * bits / 64). For a k+1 byte
    // varint, 7k+1 <= bits <= 7k+7 and k <= 9, so 64k <= 9*bits < 64(k+1).
    let bits = u64::BITS - value.leading_zeros();
    1 + u64::from((bits * 9) >> 6)
}
