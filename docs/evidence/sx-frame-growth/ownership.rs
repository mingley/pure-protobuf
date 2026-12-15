#[cfg(test)]
mod rx13 {
    use super::{H2FrameDecoder, INITIAL_READ_BUFFER_CAPACITY};
    use bytes::BytesMut;
    use tokio_util::codec::Decoder;

    fn data(size: usize, stream: u32) -> Vec<u8> {
        let mut frame = vec![stream as u8; size + 9];
        frame[..3].copy_from_slice(&(size as u32).to_be_bytes()[1..]);
        frame[3..5].fill(0);
        frame[5..9].copy_from_slice(&stream.to_be_bytes());
        frame
    }

    #[test]
    fn exact_tail_with_and_without_earlier_owners() {
        for size in [0, 55, 58, 59, 60, 119, 16_383, 16_384] {
            let msg = data(size, 127);
            for leading in [1, 2, 3, 9, msg.len(), 32_768] {
                for keep in [false, true] {
                    let mut d = H2FrameDecoder::new(16_384);
                    let mut b = BytesMut::with_capacity(leading + msg.len());
                    b.resize(leading, 222);
                    let prior = keep.then_some(b.split_to(leading));
                    b.extend_from_slice(&msg);
                    let out = d.decode(&mut b).unwrap().unwrap();
                    assert!(b.is_empty());
                    if keep {
                        assert_eq!(b.capacity(), 0);
                    }
                    b.reserve(1);
                    b.extend_from_slice(&data(10, 129));
                    assert_eq!(d.decode(&mut b).unwrap().unwrap()[..], data(10, 129));
                    assert_eq!(out[..], msg);
                    if let Some(old) = prior {
                        assert!(old.iter().all(|&v| v == 222));
                    }
                }
            }
        }
    }

    #[test]
    fn partial_and_batched_data() {
        let mut wire = Vec::new();
        for stream in (1..256).step_by(2) {
            wire.extend_from_slice(&data(59, stream));
        }
        for cut in [0, 1, 2, 3, 8, 9, 10, 67, 68, 69, 135, 136, wire.len()] {
            let mut d = H2FrameDecoder::new(16_384);
            let mut b = BytesMut::with_capacity(INITIAL_READ_BUFFER_CAPACITY);
            let mut held = Vec::new();
            for part in [&wire[..cut], &wire[cut..]] {
                b.extend_from_slice(part);
                while let Some(f) = d.decode(&mut b).unwrap() {
                    held.push(f);
                }
            }
            assert!(b.is_empty());
            assert_eq!(held.len(), 128);
            for (i, f) in held.iter().enumerate() {
                assert_eq!(f[..], data(59, 2 * i as u32 + 1));
            }
        }
    }

    #[test]
    fn count_full_handoffs() {
        for size in [55, 58, 59, 60, 119] {
            let wire = data(size, 1);
            for offset in [0, 1, 2, 3, 9, 128, 133] {
                let mut d = H2FrameDecoder::new(16_384);
                let mut b = BytesMut::with_capacity(INITIAL_READ_BUFFER_CAPACITY);
                b.resize(offset, 0);
                drop(b.split_to(offset));
                let mut events = 0;
                for _ in 0..30_000 {
                    let mut src = &wire[..];
                    let out = loop {
                        b.reserve(1);
                        let step = src.len().min(b.capacity() - b.len());
                        assert!(step > 0);
                        b.extend_from_slice(&src[..step]);
                        src = &src[step..];
                        if let Some(out) = d.decode(&mut b).unwrap() {
                            break out;
                        }
                    };
                    assert!(src.is_empty() && b.is_empty());
                    events += usize::from(b.capacity() == 0);
                    b.reserve(1);
                    assert_eq!(out[..], wire);
                }
                println!("width={} offset={offset} full={events}", wire.len());
            }
        }
    }
}
