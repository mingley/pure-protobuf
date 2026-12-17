// Compiled outside the workspace by replay.py with the real read_total and decoder.
use bytes::BytesMut;
use std::{fmt, io};

mod frame {
    pub const HEADER_LEN: usize = 9;
}
trait Decoder {
    type Item;
    type Error;
    fn decode(&mut self, bytes: &mut BytesMut) -> io::Result<Option<BytesMut>>;
}
include!("decoder.rs");

#[cfg(meter)]
include!("meter.rs");

#[derive(Default)]
struct Stats {
    requests: [u64; 3],
    bytes: [u64; 3],
    moved: usize,
    reads: usize,
}

#[cfg(meter)]
impl Stats {
    fn record(&mut self, site: usize) {
        self.requests[site] += REQ.swap(0, Relaxed);
        self.bytes[site] += BYTES.swap(0, Relaxed);
    }
}

#[unsafe(no_mangle)]
#[inline(never)]
fn replay(width: usize, offset: usize, split: usize, held: usize, frames: usize) -> Stats {
    let mut dec = H2FrameDecoder::new(65_536);
    let mut b = BytesMut::with_capacity(INITIAL_READ_BUFFER_CAPACITY);
    b.resize(offset, 0);
    drop(b.split_to(offset));
    let mut wire = vec![42u8; width];
    wire[..3].copy_from_slice(&((width - 9) as u32).to_be_bytes()[1..]);
    wire[3..8].fill(0);
    wire[8] = 1;
    let mut pending = vec![None; held];
    let mut stats = Stats::default();
    #[cfg(meter)]
    ON.store(true, Relaxed);

    for i in 0..frames {
        let mut src = &wire[..];
        let out = loop {
            b.reserve(1);
            #[cfg(meter)]
            stats.record(0);
            let limit = if split > 0 && b.is_empty() {
                split
            } else {
                src.len()
            };
            let take = (b.capacity() - b.len()).min(limit);
            assert!(take > 0);
            stats.reads += 1;
            b.extend_from_slice(&src[..take]);
            src = &src[take..];
            #[cfg(meter)]
            let (ptr, len) = (b.as_ptr(), b.len());
            let out = dec.decode(&mut b).unwrap();
            #[cfg(meter)]
            {
                if out.is_none() && ptr != b.as_ptr() && REQ.load(Relaxed) == 0 {
                    stats.moved += len;
                }
                stats.record(if out.is_some() { 2 } else { 1 });
            }
            if let Some(out) = out {
                break out;
            }
        };
        assert!(b.is_empty() && src.is_empty());
        assert_eq!(out[..], wire);
        if held == 0 {
            drop(out);
        } else {
            pending[i % held] = Some(out);
        }
        // Emulate the reserve just before Tokio tries another read.
        b.reserve(1);
        #[cfg(meter)]
        stats.record(0);
        if held == 1 {
            assert_eq!(pending[0].take().unwrap()[..], wire);
        }
    }
    #[cfg(meter)]
    ON.store(false, Relaxed);
    for out in pending.into_iter().flatten() {
        assert_eq!(out[..], wire);
    }
    stats
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let [width, offset, split, held, frames] = args[..] else {
        panic!("expected five arguments")
    };
    let r = replay(width, offset, split, held, frames);
    for i in 0..3 {
        print!("{},{},", r.requests[i], r.bytes[i]);
    }
    println!("{},{}", r.moved, r.reads);
}

#[test]
fn preserve_frame_limit() {
    let mut dec = H2FrameDecoder::new(16_384);
    let mut b = BytesMut::from(&b"\x00\x40\x01"[..]);
    assert_eq!(
        dec.decode(&mut b).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(b.len(), 3);
}
