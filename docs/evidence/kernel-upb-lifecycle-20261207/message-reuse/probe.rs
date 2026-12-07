use protobuf::{ClearAndParse, Parse, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused)]
mod cases {
    mod generated {
        include!("cases.rs");
    }
    pub use generated::*;
}
#[allow(nonstandard_style, unused)]
mod wide {
    mod generated {
        include!("wide.u.pb.rs");
    }
    pub use generated::*;
}
#[allow(nonstandard_style, unused)]
mod controls {
    mod generated {
        include!("controls.u.pb.rs");
    }
    pub use generated::*;
}

const SCALARS: &[u8] = include_bytes!("../wire.bin");
const WIDE: &[u8] = &[8, 1, 0x80, 4, 7];
const ONEOF: &[u8] = &[8, 1, 0x88, 4, 2, 0x90, 4, 7, 0xa0, 4, 3];
const CHILD: &[u8] = &[10, 4, 8, 7, 16, 3, 16, 5];
const MAP: &[u8] = b"\x0a\x0c\x0a\x01k\x12\x07abcdefg";

#[cfg(not(feature = "meter"))]
#[derive(Clone, Copy, Default)]
struct State;

#[cfg(feature = "meter")]
#[derive(Clone, Copy, Default)]
struct State {
    requests: u64,
    requested_bytes: u64,
    frees: u64,
    live_bytes: i64,
}

#[cfg(feature = "meter")]
mod counting {
    use super::State;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};
    struct Counting;
    static REQUESTS: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static FREES: AtomicU64 = AtomicU64::new(0);
    static LIVE: AtomicI64 = AtomicI64::new(0);
    fn request(new: usize, old: usize) {
        REQUESTS.fetch_add(1, Relaxed);
        BYTES.fetch_add(new as u64, Relaxed);
        LIVE.fetch_add(new as i64 - old as i64, Relaxed);
    }
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let p = System.alloc(l);
            if !p.is_null() {
                request(l.size(), 0);
            }
            p
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            let p = System.alloc_zeroed(l);
            if !p.is_null() {
                request(l.size(), 0);
            }
            p
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            let new = System.realloc(p, l, n);
            if !new.is_null() {
                request(n, l.size());
            }
            new
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            FREES.fetch_add(1, Relaxed);
            LIVE.fetch_sub(l.size() as i64, Relaxed);
            System.dealloc(p, l);
        }
    }
    #[global_allocator]
    static ALLOC: Counting = Counting;
    pub fn snapshot() -> State {
        State {
            requests: REQUESTS.load(Relaxed),
            requested_bytes: BYTES.load(Relaxed),
            frees: FREES.load(Relaxed),
            live_bytes: LIVE.load(Relaxed),
        }
    }
}

fn scalars(m: &cases::Scalars) -> u64 {
    m.id() as u64
        ^ ((m.seq() as u64) << 8)
        ^ ((m.ok() as u64) << 16)
        ^ ((i32::from(m.status()) as u64) << 24)
        ^ (m.ts() as u64)
        ^ m.lat().to_bits()
}

// One group owns exactly one message/arena. Group 1 always uses fresh parse.
// Return the getter digest, plus the last pre-drop snapshot in allocator mode.
#[inline(never)]
fn run<T: Parse + ClearAndParse>(
    data: &[u8],
    get: fn(&T) -> u64,
    groups: u64,
    batch: u64,
) -> (u64, State) {
    let get = black_box(get);
    let mut sum = 0u64;
    #[allow(unused_mut)]
    let mut before_drop = State::default();
    for _ in 0..groups {
        let mut m = T::parse(black_box(data)).unwrap();
        sum = sum.wrapping_add(black_box(get(&m)));
        for _ in 1..batch {
            m.clear_and_parse(black_box(data)).unwrap();
            sum = sum.wrapping_add(black_box(get(&m)));
        }
        #[cfg(feature = "meter")]
        {
            before_drop = counting::snapshot();
        }
        drop(m);
    }
    (sum, before_drop)
}

fn exercise(shape: &str, groups: u64, batch: u64) -> (u64, State) {
    let (expected, (sum, snapshot)) = match shape {
        "empty" => (
            0,
            run::<cases::Empty>(
                &[],
                |m| {
                    black_box(m);
                    0
                },
                groups,
                batch,
            ),
        ),
        "scalars" => (
            7 ^ (3 << 8) ^ (1 << 16) ^ (1 << 24) ^ 1_700_000_000 ^ 1.5_f64.to_bits(),
            run(SCALARS, scalars, groups, batch),
        ),
        "wide" => (
            8,
            run::<wide::Wide>(WIDE, |m| (m.id() + m.n64()) as u64, groups, batch),
        ),
        "oneof" => (
            11,
            run::<wide::Wide>(
                ONEOF,
                |m| (m.id() + m.b() + m.many().get(0).unwrap()) as u64,
                groups,
                batch,
            ),
        ),
        "child" => (
            15,
            run::<controls::Parent>(
                CHILD,
                |m| (m.child().number() + m.child().marker() + m.marker()) as u64,
                groups,
                batch,
            ),
        ),
        "map" => (
            8,
            run::<cases::Headers>(
                MAP,
                |m| {
                    let (k, v) = m.h().iter().next().unwrap();
                    u64::from(k.as_bytes() == b"k") + 7 * u64::from(v.as_bytes() == b"abcdefg")
                },
                groups,
                batch,
            ),
        ),
        _ => panic!("unknown shape"),
    };
    assert_eq!(sum, expected.wrapping_mul(groups * batch));
    (sum, snapshot)
}

fn verify() {
    for shape in ["empty", "scalars", "wide", "oneof", "child", "map"] {
        exercise(shape, 2, 16);
    }
    let mut s = cases::Scalars::parse(SCALARS).unwrap();
    s.clear_and_parse(&[8, 11]).unwrap();
    assert_eq!(
        (
            s.id(),
            s.seq(),
            s.ok(),
            i32::from(s.status()),
            s.ts(),
            s.lat()
        ),
        (11, 0, false, 0, 0, 0.0)
    );
    assert!(s.clear_and_parse(&[0x31, 5]).is_err());
    s.clear_and_parse(SCALARS).unwrap();
    assert_eq!(s.serialize().unwrap(), SCALARS);

    let mut w = wide::Wide::parse(ONEOF).unwrap();
    assert!(w.has_b() && !w.has_a() && w.many().len() == 1);
    w.clear_and_parse(WIDE).unwrap();
    assert!(w.has_n64() && !w.has_b() && w.many().is_empty());
    assert!(w.clear_and_parse(&[0x80, 4, 7]).is_err());
    let mut parent = controls::Parent::parse(CHILD).unwrap();
    assert!(parent.clear_and_parse(&[10, 2, 16, 3]).is_err());
    parent.clear_and_parse(&[16, 4]).unwrap();
    assert!(!parent.has_child() && parent.marker() == 4);

    let mut m = cases::Headers::parse(MAP).unwrap();
    m.clear_and_parse(b"\x0a\x06\x0a\x01x\x12\x01y").unwrap();
    assert_eq!(m.h().len(), 1);
    let (k, v) = m.h().iter().next().unwrap();
    assert_eq!((k.as_bytes(), v.as_bytes()), (&b"x"[..], &b"y"[..]));
}

#[cfg(not(feature = "meter"))]
fn cpu_ns() -> u64 {
    #[repr(C)]
    struct Timespec {
        sec: std::os::raw::c_long,
        nsec: std::os::raw::c_long,
    }
    extern "C" {
        fn clock_gettime(clock: i32, out: *mut Timespec) -> i32;
    }
    let mut t = Timespec { sec: 0, nsec: 0 };
    assert_eq!(unsafe { clock_gettime(2, &mut t) }, 0);
    t.sec as u64 * 1_000_000_000 + t.nsec as u64
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args == ["verify"] {
        verify();
        return;
    }
    let [shape, n, batch] = args.as_slice() else {
        panic!("expected shape operations group_size")
    };
    let n: u64 = n.parse().unwrap();
    let batch: u64 = batch.parse().unwrap();
    assert!(batch > 0 && n >= batch && n % batch == 0);
    exercise(shape, (4096 / batch).max(1), batch);
    #[cfg(feature = "meter")]
    {
        assert_eq!(n, batch); // out-of-group snapshots cover one complete lifecycle
        let start = counting::snapshot();
        let (sum, held) = exercise(shape, 1, batch);
        let end = counting::snapshot();
        assert_eq!(end.live_bytes, start.live_bytes);
        println!(
            "{},{},{},{},{},{}",
            end.requests - start.requests,
            end.requested_bytes - start.requested_bytes,
            end.frees - start.frees,
            held.live_bytes - start.live_bytes,
            end.live_bytes - start.live_bytes,
            sum
        );
    }
    #[cfg(not(feature = "meter"))]
    {
        let t = cpu_ns();
        let (sum, _) = exercise(shape, n / batch, batch);
        let cpu = cpu_ns() - t;
        println!("{cpu},{sum}");
    }
}
