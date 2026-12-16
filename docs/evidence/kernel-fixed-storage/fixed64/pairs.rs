// Read adjacent unsigned lanes together, but keep signed edits independent.
// A single extend includes the odd tail, with no intermediate byte buffer.
#[inline(never)]
fn append_fixed64_pairs(items: &[FieldKind], out: &mut Vec<u8>) {
    #[cold]
    fn mixed(a: FieldKind, b: FieldKind) -> (u64, u64) {
        (slot_u64(a), slot_u64(b))
    }

    let pairs = items.chunks_exact(2);
    let tail = pairs.remainder();
    let blocks = pairs.flat_map(|pair| {
        let &[a, b] = pair.first_chunk::<2>().expect("pair has two slots");
        let (lo, hi) = match (a, b) {
            (FieldKind::U64(lo), FieldKind::U64(hi)) => (lo, hi),
            _ => mixed(a, b),
        };
        (u128::from(lo) | (u128::from(hi) << 64)).to_le_bytes()
    });
    out.extend(blocks.chain(tail.iter().flat_map(|&item| slot_u64(item).to_le_bytes())));
}
