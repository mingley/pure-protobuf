// Append to h2_backend/codec/framed_read.rs in disposable benchmark trees.
#[cfg(test)]
mod rollover_probe {
    use super::{FramedRead, INITIAL_READ_BUFFER_CAPACITY as NORMAL};
    use bytes::BytesMut;
    use std::hint::black_box;
    use std::pin::Pin;
    use std::task::{Context, Poll, Waker};
    use tokio::io::{AsyncRead, ReadBuf};

    const WIDTH: usize = 68;

    struct Source<'a, const TRACE: bool> {
        wire: &'a [u8],
        pos: usize,
        pause: bool,
        reads: usize,
        destination: *const u8,
        read_len: usize,
    }

    impl<const TRACE: bool> AsyncRead for Source<'_, TRACE> {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            dst: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            if self.pause && self.pos == NORMAL {
                self.pause = false;
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            let n = dst.remaining().min(self.wire.len() - self.pos);
            dst.put_slice(&self.wire[self.pos..self.pos + n]);
            if TRACE {
                self.reads += 1;
                self.destination = dst.filled().as_ptr();
                self.read_len = n;
            }
            self.pos += n;
            Poll::Ready(Ok(()))
        }
    }

    fn reader<const TRACE: bool>(wire: &[u8], pause: bool) -> FramedRead<Source<'_, TRACE>> {
        FramedRead::new(Source {
            wire,
            pos: 0,
            pause,
            reads: 0,
            destination: std::ptr::null(),
            read_len: 0,
        })
    }

    fn next<const TRACE: bool>(r: &mut FramedRead<Source<'_, TRACE>>) -> BytesMut {
        match r.poll_frame(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(Ok(Some(b))) => {
                if TRACE {
                    let end = r.inner.pos - r.buf.len();
                    assert_eq!(b.as_ref(), &r.inner.wire[end - b.len()..end]);
                }
                b
            }
            other => panic!("expected a complete frame, got {other:?}"),
        }
    }

    fn data(size: usize, stream: u8) -> Vec<u8> {
        let mut b = vec![42; size];
        b[..3].copy_from_slice(&((size - 9) as u32).to_be_bytes()[1..]);
        b[3..9].copy_from_slice(&[0, 0, 0, 0, 0, stream]);
        b
    }

    // Pad only the last frame to vary the split separately from frame width.
    fn batch(wire: &mut Vec<u8>, bytes: usize) -> usize {
        let count = bytes / WIDTH;
        for i in 0..count {
            let pad = if i + 1 == count { bytes % WIDTH } else { 0 };
            wire.extend(data(WIDTH + pad, (2 * (i % 128) + 1) as u8));
        }
        count
    }

    fn replacement_window() -> usize {
        // Observe the actual allocator class after a shared rollover.
        let mut wire = data(NORMAL - WIDTH, 1);
        wire.extend(data(WIDTH, 3));
        wire.extend(data(WIDTH, 5));
        let mut r = reader::<false>(&wire, false);
        drop(next(&mut r));
        let held = next(&mut r);
        let first = next(&mut r);
        drop(held);
        first.len() + r.buf.capacity()
    }

    struct Fixture {
        wire: Vec<u8>,
        first: usize,
        second: usize,
        pause: bool,
        hold: bool,
        split: usize,
        width: usize,
        window: usize,
    }

    impl Fixture {
        fn new(mode: &str, width: usize, split: usize) -> Self {
            assert!(split < width);
            let pause = mode == "pending";
            let hold = mode == "held";
            let mut wire = Vec::new();
            let (first, second, window) = match mode {
                "cold" => (0, 0, NORMAL),
                "pending" | "held" | "released" => {
                    let window = if pause { NORMAL } else { replacement_window() };
                    let first = batch(&mut wire, NORMAL);
                    let second = batch(&mut wire, window - split);
                    (first, second, window)
                }
                _ => panic!("unknown mode"),
            };
            let mut payload = data(width, 9);
            payload[9..].fill(0xab);
            wire.extend(payload);
            Self {
                wire,
                first,
                second,
                pause,
                hold,
                split,
                width,
                window,
            }
        }

        fn replay<const TRACE: bool>(&self) {
            let mut r = reader::<TRACE>(&self.wire, self.pause);
            let mut scratch = 0;
            let mut owner = None;
            let mut base = r.buf.as_ptr();
            if self.first > 0 {
                for _ in 1..self.first {
                    black_box(next(&mut r));
                }
                let old = next(&mut r);
                let first = if self.pause {
                    assert!(
                        r.poll_frame(&mut Context::from_waker(Waker::noop()))
                            .is_pending()
                    );
                    drop(old);
                    next(&mut r)
                } else {
                    let first = next(&mut r);
                    drop(old);
                    first
                };
                base = first.as_ptr();
                if TRACE {
                    assert_eq!(first.len() + r.buf.capacity(), self.window);
                    if r.inner.destination != base {
                        scratch = r.inner.read_len;
                    }
                }
                owner = self.hold.then_some(first.freeze());
                for _ in 1..self.second {
                    black_box(next(&mut r));
                }
            }
            let prefix = r.buf.as_ptr();
            if TRACE {
                assert_eq!(r.buf.len(), self.split);
            }
            let frame = black_box(next(&mut r));
            if TRACE {
                assert_eq!(&frame[..], &self.wire[self.wire.len() - self.width..]);
                assert!(r.buf.is_empty());
                assert_eq!(r.inner.pos, self.wire.len());
                if let Some(ref held) = owner {
                    assert_eq!(&held[..], &self.wire[NORMAL..NORMAL + WIDTH]);
                }
                let at = frame.as_ptr();
                drop(frame);
                drop(owner);
                // A hidden prefix can make visible capacity understate retention.
                let grew = r.buf.try_reclaim(self.window + 1);
                let moved = at != prefix && self.split != 0;
                // A live owner forces detachment. A return to the same base
                // without growth is an in-place compaction. Do not attribute
                // other address changes to copies inside the allocator.
                let copied = moved && (self.hold || (at == base && !grew));
                println!(
                    "\nRX13 {} {} {} {} {} {} {} {}",
                    self.first + self.second + 1,
                    self.wire.len(),
                    self.window,
                    r.inner.reads,
                    scratch,
                    if copied { self.split } else { 0 },
                    if moved && !copied { self.split } else { 0 },
                    u8::from(grew)
                );
            }
        }
    }

    #[test]
    #[ignore = "RX-13 isolated decoder measurement"]
    fn measure() {
        let arg = |k| std::env::var(k).unwrap().parse::<usize>().unwrap();
        let fixture = Fixture::new(
            &std::env::var("RX13_MODE").unwrap(),
            arg("RX13_WIDTH"),
            arg("RX13_SPLIT"),
        );
        fixture.replay::<true>();
        for _ in 0..arg("RX13_CYCLES") {
            black_box(&fixture).replay::<false>();
        }
    }
}
