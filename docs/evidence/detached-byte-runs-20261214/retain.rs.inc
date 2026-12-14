use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static FREED: AtomicUsize = AtomicUsize::new(0);

fn released(replace: impl FnOnce()) -> usize {
    FREED.store(0, Relaxed);
    count::start();
    replace();
    assert_eq!(count::stop(), (0, 0));
    FREED.load(Relaxed)
}

fn input(widths: &[usize]) -> Arc<[u8]> {
    let mut v = Vec::new();
    for (i, width) in widths.iter().enumerate() {
        encode_len_field(&mut v, 45, &vec![i as u8; *width]);
    }
    encode_len_field(&mut v, 9, &[0xaa; 4096]);
    v.into()
}

fn check(widths: &[usize], cloned: bool) {
    let frame = input(widths);
    let owner = Arc::downgrade(&frame);
    let reference = r::Batch::decode(&frame[..]).unwrap();
    let expected = reference.encode_to_vec();
    let original = p::Batch::parse_bytes(Bytes::from_owner(frame)).unwrap();
    assert_eq!(original.serialize().unwrap(), expected);
    let mut msg = if cloned {
        let mut copy = original.clone();
        copy.chunks_mut().set(1, vec![3, 4]);
        assert_eq!(original.serialize().unwrap(), expected);
        drop(original);
        copy
    } else {
        original
    };
    msg.set_extra(Bytes::new());
    for i in 1..widths.len() {
        msg.chunks_mut().set(i, Bytes::new());
    }
    let pinned = owner.upgrade().is_some();
    assert_eq!(pinned, widths[0] >= 4096);
    drop(owner);
    assert_eq!(msg.chunks().get(0).unwrap().as_bytes(), vec![0; widths[0]]);
    let freed = released(|| msg.chunks_mut().set(0, Bytes::new()));
    assert_eq!(msg.chunks().get(0).unwrap().len(), 0);

    let frame = input(widths);
    let peer_owner = Arc::downgrade(&frame);
    let original = r::Batch::decode(Bytes::from_owner(frame)).unwrap();
    assert_eq!(original, reference);
    let mut peer = if cloned {
        let copy = original.clone();
        drop(original);
        copy
    } else {
        original
    };
    peer.extra = Bytes::new();
    for item in &mut peer.chunks[1..] {
        *item = Bytes::new();
    }
    let peer_pinned = peer_owner.upgrade().is_some();
    drop(peer_owner);
    let peer_freed = released(|| peer.chunks[0] = Bytes::new());
    assert_eq!(msg.serialize().unwrap(), peer.encode_to_vec());

    println!(
        "{},{},{},{cloned},{pinned},{freed},{peer_pinned},{peer_freed}",
        widths.len(),
        widths[0],
        widths.iter().sum::<usize>()
    );
}

fn main() {
    println!("count,first,payload,clone,pbrs_pins,pbrs_freed,prost_pins,prost_freed");
    for widths in [
        vec![0; 32],
        vec![1; 32],
        vec![2; 2],
        vec![2; 4],
        vec![2; 32],
        vec![2; 128],
        vec![23; 32],
        vec![127; 32],
        vec![127; 33],
        vec![4095; 3],
        vec![4096; 3],
        vec![2, 3, 128, 17],
        vec![2, 0, 1, 4095, 4096],
        vec![2, 2000, 2093],
        vec![2, 2000, 2094],
    ] {
        for cloned in [false, true] {
            check(&widths, cloned);
        }
    }
    let mut partial = Vec::new();
    for _ in 0..4 {
        encode_len_field(&mut partial, 45, &[7, 8]);
    }
    encode_len_field(&mut partial, 45, &[1, 2, 3]);
    partial.pop();
    assert!(p::Batch::parse_bytes(Bytes::copy_from_slice(&partial)).is_err());
    assert!(p::Batch::parse(&partial).is_err());
    assert!(r::Batch::decode(&partial[..]).is_err());
}
