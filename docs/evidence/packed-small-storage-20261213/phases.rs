use pbrs::rt::Bytes;

fn measure<T>(f: impl FnOnce() -> T) -> (T, u64, u64) {
    count::start();
    let value = black_box(f());
    let (calls, bytes) = count::stop();
    (value, calls, bytes)
}

fn trace<M>(
    peer: &str,
    input: &str,
    values: &[i64],
    parse: impl Fn() -> M,
    read: impl Fn(&M) -> i64,
    encode: impl Fn(&M) -> Vec<u8>,
    canonical: &[u8],
) {
    assert_eq!(encode(&parse()), canonical);
    let (message, pc, pb) = measure(parse);
    let (first, fc, fb) = measure(|| read(black_box(&message)));
    let (second, sc, sb) = measure(|| read(black_box(&message)));
    let (_, dc, db) = measure(|| drop(black_box(message)));
    assert_eq!(first, values.iter().sum::<i64>());
    assert_eq!(first, second);
    println!(
        "{peer},{input},{},{pc},{pb},{fc},{fb},{sc},{sb},{dc},{db}",
        values.len()
    );
}

fn main() {
    println!(
        "peer,input,ids,parse_calls,parse_bytes,first_calls,first_bytes,second_calls,second_bytes,drop_calls,drop_bytes"
    );
    eprintln!(
        "Size of pbrs Ids / packed field / Prost Ids in bytes: {} / {} / {}",
        size_of::<p::Ids>(),
        size_of::<pbrs::rt::PackedI64>(),
        size_of::<r::Ids>()
    );
    for n in [0, 1, 4, 9, 15, 16, 17] {
        // Use the same one-byte values as the generated full-read workload.
        let mut state = 42u32;
        let ids = (0..n)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                i64::from((state >> 24) & 127)
            })
            .collect();
        let expected = r::Ids { ids };
        let canonical = expected.encode_to_vec();
        for trailing in [false, true] {
            let mut bytes = canonical.clone();
            if trailing {
                // The first occurrence no longer ends at the input boundary.
                bytes.extend([10, 0]);
            }
            let input = Bytes::from(bytes);
            let shared = input.clone();
            let a = |m: &p::Ids| m.ids().iter().sum();
            let b = |m: &r::Ids| m.ids.iter().copied().sum();
            let s = if trailing { "slice-extra" } else { "slice" };
            let h = if trailing { "shared-extra" } else { "shared" };
            let av = |m: &p::Ids| m.serialize().unwrap();
            let bv = |m: &r::Ids| m.encode_to_vec();
            trace(
                "pbrs",
                s,
                &expected.ids,
                || p::Ids::parse(black_box(input.as_ref())).unwrap(),
                a,
                av,
                &canonical,
            );
            trace(
                "prost",
                s,
                &expected.ids,
                || r::Ids::decode(black_box(input.as_ref())).unwrap(),
                b,
                bv,
                &canonical,
            );
            trace(
                "pbrs",
                h,
                &expected.ids,
                || p::Ids::parse_bytes(black_box(shared.clone())).unwrap(),
                a,
                av,
                &canonical,
            );
            trace(
                "prost",
                h,
                &expected.ids,
                || r::Ids::decode(black_box(shared.clone())).unwrap(),
                b,
                bv,
                &canonical,
            );
        }
    }
}
