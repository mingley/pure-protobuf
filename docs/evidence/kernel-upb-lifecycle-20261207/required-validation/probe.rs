use protobuf::{Parse, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused)]
mod cases {
    mod generated {
        include!("cases.rs");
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
const REQUIRED: &[u8] = &[8, 7, 16, 3];
const PARENT: &[u8] = &[10, 4, 8, 7, 16, 3, 16, 5];

#[inline]
fn read<T: Parse, const STRICT: bool>(data: &[u8]) -> Result<T, protobuf::ParseError> {
    if STRICT {
        T::parse(data)
    } else {
        T::parse_dont_enforce_required(data)
    }
}

fn scalar_digest(message: &cases::Scalars) -> u64 {
    message.id() as u64
        ^ ((message.seq() as u64) << 8)
        ^ ((message.ok() as u64) << 16)
        ^ ((i32::from(message.status()) as u64) << 24)
        ^ (message.ts() as u64)
        ^ message.lat().to_bits()
}

fn controls<const STRICT: bool>() {
    let scalar = read::<cases::Scalars, STRICT>(SCALARS).unwrap();
    assert_eq!(
        (
            scalar.id(),
            scalar.seq(),
            scalar.ok(),
            i32::from(scalar.status()),
            scalar.ts(),
            scalar.lat()
        ),
        (7, 3, true, 1, 1_700_000_000, 1.5)
    );
    assert_eq!(scalar.serialize().unwrap(), SCALARS);
    assert!(read::<cases::Scalars, STRICT>(&[0x31, 5]).is_err());

    let required = read::<controls::Required, STRICT>(REQUIRED).unwrap();
    assert!(required.has_number());
    assert_eq!((required.number(), required.marker()), (7, 3));
    assert_eq!(required.serialize().unwrap(), REQUIRED);
    let missing = read::<controls::Required, STRICT>(&[16, 3]);
    if STRICT {
        assert!(missing.is_err());
    } else {
        let message = missing.unwrap();
        assert!(!message.has_number());
        assert_eq!(message.marker(), 3);
    }
    assert!(read::<controls::Required, STRICT>(&[8, 0x80]).is_err());

    let nested = read::<controls::Parent, STRICT>(PARENT).unwrap();
    assert!(nested.has_child() && nested.child().has_number());
    assert_eq!(
        (
            nested.child().number(),
            nested.child().marker(),
            nested.marker()
        ),
        (7, 3, 5)
    );
    assert_eq!(nested.serialize().unwrap(), PARENT);
    let absent_child = read::<controls::Parent, STRICT>(&[16, 5]).unwrap();
    assert!(!absent_child.has_child());
    assert_eq!(absent_child.marker(), 5);
    for wire in [&[10, 0][..], &[10, 2, 16, 3][..]] {
        let missing = read::<controls::Parent, STRICT>(wire);
        if STRICT {
            assert!(missing.is_err());
        } else {
            let parent = missing.unwrap();
            assert!(parent.has_child() && !parent.child().has_number());
        }
    }
    // The later occurrence supplies the same singular child's required field.
    let joined = read::<controls::Parent, STRICT>(&[10, 2, 16, 3, 10, 2, 8, 7]).unwrap();
    assert_eq!((joined.child().number(), joined.child().marker()), (7, 3));
    assert!(read::<controls::Parent, STRICT>(&[10, 2, 8, 0x80]).is_err());
}

// The same emitted loop handles both public parse entry points. Pick the
// operation outside that loop, hide input/return values from constant folding.
#[inline(never)]
fn run(data: &[u8], n: u64, operation: fn(&[u8]) -> u64) -> u64 {
    let operation = black_box(operation);
    let mut sum = 0u64;
    for _ in 0..n {
        sum = sum.wrapping_add(black_box(operation(black_box(data))));
    }
    sum
}

type Op = fn(&[u8]) -> u64;
fn fixture<const STRICT: bool>(name: &str) -> (&'static [u8], Op, u64) {
    match name {
        "scalars" => (
            SCALARS,
            |data| scalar_digest(&read::<cases::Scalars, STRICT>(data).unwrap()),
            7u64 ^ (3 << 8) ^ (1 << 16) ^ (1 << 24) ^ 1_700_000_000 ^ 1.5_f64.to_bits(),
        ),
        "required" => (
            REQUIRED,
            |data| {
                let m = read::<controls::Required, STRICT>(data).unwrap();
                m.number() as u64 ^ ((m.marker() as u64) << 8)
            },
            7 ^ (3 << 8),
        ),
        "nested" => (
            PARENT,
            |data| {
                let m = read::<controls::Parent, STRICT>(data).unwrap();
                m.child().number() as u64
                    ^ ((m.child().marker() as u64) << 8)
                    ^ ((m.marker() as u64) << 16)
            },
            7 ^ (3 << 8) ^ (5 << 16),
        ),
        _ => panic!("unknown fixture"),
    }
}

#[cfg(feature = "meter")]
mod meter {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static REQUESTS: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static FREES: AtomicU64 = AtomicU64::new(0);
    struct Count;
    fn request(n: usize) {
        REQUESTS.fetch_add(1, Relaxed);
        BYTES.fetch_add(n as u64, Relaxed);
    }
    unsafe impl GlobalAlloc for Count {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            request(layout.size());
            System.alloc(layout)
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            request(layout.size());
            System.alloc_zeroed(layout)
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            request(size);
            System.realloc(ptr, layout, size)
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            FREES.fetch_add(1, Relaxed);
            System.dealloc(ptr, layout);
        }
    }
    #[global_allocator]
    static ALLOC: Count = Count;
    pub fn snapshot() -> [u64; 3] {
        [
            REQUESTS.load(Relaxed),
            BYTES.load(Relaxed),
            FREES.load(Relaxed),
        ]
    }
}

#[cfg(not(feature = "meter"))]
fn process_cpu_ns() -> u64 {
    #[repr(C)]
    struct Timespec {
        sec: std::os::raw::c_long,
        nsec: std::os::raw::c_long,
    }
    extern "C" {
        fn clock_gettime(clock: i32, now: *mut Timespec) -> i32;
    }
    let mut t = Timespec { sec: 0, nsec: 0 };
    // Linux CLOCK_PROCESS_CPUTIME_ID, with writable native timespec.
    assert_eq!(unsafe { clock_gettime(2, &mut t) }, 0);
    t.sec as u64 * 1_000_000_000 + t.nsec as u64
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args == ["verify"] {
        controls::<true>();
        controls::<false>();
        return;
    }
    let [mode, shape, iterations] = args.as_slice() else {
        panic!("expected mode shape iterations")
    };
    let (data, operation, digest) = match mode.as_str() {
        "strict" => fixture::<true>(shape),
        "partial" => fixture::<false>(shape),
        _ => panic!("unknown mode"),
    };
    let iterations: u64 = iterations.parse().unwrap();
    assert_eq!(run(data, 20_000, operation), digest.wrapping_mul(20_000));
    #[cfg(feature = "meter")]
    {
        let start = meter::snapshot();
        let sum = run(data, iterations, operation);
        let end = meter::snapshot();
        assert_eq!(sum, digest.wrapping_mul(iterations));
        println!(
            "{iterations},{},{},{},{sum}",
            end[0] - start[0],
            end[1] - start[1],
            end[2] - start[2]
        );
    }
    #[cfg(not(feature = "meter"))]
    {
        let wall = std::time::Instant::now();
        let start = process_cpu_ns();
        let sum = run(data, iterations, operation);
        let cpu = process_cpu_ns() - start;
        let wall = wall.elapsed().as_nanos();
        assert_eq!(sum, digest.wrapping_mul(iterations));
        println!("{iterations},{cpu},{wall},{sum}");
    }
}
