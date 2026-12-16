use pbrs::rt::{Bytes, Packed, PackedCodec, PackedS64, PackedU32, PackedU64, Wire, encode_varint};
use std::hint::black_box;

#[inline(never)]
fn record_window(lookup: &mut dyn FnMut()) {
    for _ in 0..1024 {
        lookup();
    }
}

fn replay<C: PackedCodec>(field: Packed<C>, expected: &[u8]) {
    let bytes = field.packed_bytes().unwrap_or_default();
    assert_eq!(bytes, expected);
    let mut dst = Vec::with_capacity(bytes.len());
    record_window(&mut || {
        dst.clear();
        if let Some(run) = black_box(&field).packed_bytes() {
            dst.extend_from_slice(run);
        }
        black_box(&dst);
    });
    assert_eq!(dst, expected);
    assert_eq!(
        field.packed_bytes().unwrap_or_default().as_ptr(),
        bytes.as_ptr()
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let n: usize = args[2].parse().unwrap();
    if args[1] == "empty-zigzag" {
        return replay(PackedS64::new(), &[]);
    }
    let mut payload = Vec::new();
    if args[1] == "wide" {
        let mut ids = PackedU64::new();
        for i in 0..n as u64 {
            ids.push(u64::MAX - i);
            encode_varint(&mut payload, u64::MAX - i);
        }
        return replay(ids, &payload);
    }
    let edited = args[1].starts_with("edited");
    let count = n - usize::from(edited);
    for _ in 0..count / 2 {
        encode_varint(&mut payload, 128);
    }
    if count % 2 == 1 {
        payload.push(1);
    }
    let mut ids = PackedU32::new();
    if args[1].ends_with("-shared") {
        ids.append_wire(Wire::from_bytes(Bytes::copy_from_slice(&payload)))
            .unwrap();
    } else {
        ids.append_bytes(&payload).unwrap();
    }
    if edited {
        assert_eq!(ids.packed_bytes().unwrap(), payload);
        ids.push(42);
        payload.push(42);
    }
    assert_eq!(payload.len(), n);
    replay(ids, &payload);
}
