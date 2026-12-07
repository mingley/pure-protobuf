use entry::{ClientHeader, EventType, GrpcLogEntry, Logger, Payload, ServerHeader, Trailer};
use std::hint::black_box;
use std::io::Write;
use std::time::{Duration, Instant, SystemTime};
#[cfg(meter)]
mod meter {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    pub static COUNTS: AtomicU64 = AtomicU64::new(0);
    pub static BYTES: AtomicU64 = AtomicU64::new(0);
    pub struct Meter;
    unsafe impl GlobalAlloc for Meter {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            COUNTS.fetch_add(1, Relaxed);
            BYTES.fetch_add(l.size() as u64, Relaxed);
            unsafe { System.alloc(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            COUNTS.fetch_add(1, Relaxed);
            BYTES.fetch_add(n as u64, Relaxed);
            unsafe { System.realloc(p, l, n) }
        }
    }
    pub fn totals() -> (u64, u64) {
        (COUNTS.load(Relaxed), BYTES.load(Relaxed))
    }
}
#[cfg(meter)]
#[global_allocator]
static GLOBAL: meter::Meter = meter::Meter;

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
unsafe extern "C" {
    fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
}
fn cpu() -> u64 {
    let mut t = Timespec { sec: 0, nsec: 0 };
    assert_eq!(unsafe { clock_gettime(2, &mut t) }, 0);
    (t.sec * 1_000_000_000 + t.nsec) as u64
}
fn fixture(kind: &str, shape: &str) -> GrpcLogEntry {
    let mut md: Vec<(String, Vec<u8>)> = match shape {
        "empty" => vec![],
        "present" => vec![(String::new(), Vec::new())],
        "ascii" => vec![("x-id".into(), b"r305".to_vec())],
        "four" => vec![
            ("x-id".into(), b"305".to_vec()),
            ("x-name".into(), b"session".to_vec()),
            ("details-bin".into(), vec![0, 255, 0, 128]),
            ("x-nil".into(), vec![]),
        ],
        "sixteen" => (0..16)
            .map(|i| (format!("x-{i}-bin"), vec![i; 13]))
            .collect(),
        "binary" => vec![(
            "data-bin".into(),
            (0..16_384).map(|x| (x % 256) as u8).collect(),
        )],
        "unicode" => vec![
            ("région☃".into(), vec![0, 255, 128]),
            ("β".repeat(64), vec![]),
            (String::new(), vec![]),
        ],
        other => {
            let spec: Vec<_> = other
                .split(',')
                .map(|x| x.parse::<usize>().unwrap())
                .collect();
            spec.chunks_exact(2)
                .enumerate()
                .map(|(i, len)| {
                    (
                        "k".repeat(len[0]),
                        (0..len[1]).map(|j| ((j + i) % 256) as u8).collect(),
                    )
                })
                .collect()
        }
    };
    let (event, payload) = match kind {
        "client" => (
            EventType::ClientHeader,
            Payload::ClientHeader(ClientHeader {
                metadata: std::mem::take(&mut md),
                method_name: "/demo.Echo/Call".into(),
                authority: "localhost".into(),
                timeout: Some(Duration::from_millis(250)),
            }),
        ),
        "server" => (
            EventType::ServerHeader,
            Payload::ServerHeader(ServerHeader { metadata: md }),
        ),
        "trailer" => (
            EventType::ServerTrailer,
            Payload::Trailer(Trailer {
                metadata: md,
                status_code: 14,
                status_message: "retry later".into(),
                status_details: vec![0, 1, 128],
            }),
        ),
        _ => panic!("unknown event"),
    };
    GrpcLogEntry {
        timestamp: SystemTime::UNIX_EPOCH + Duration::new(123, 456),
        call_id: 1,
        sequence_id_within_call: 2,
        event,
        logger: Logger::Client,
        payload: Some(payload),
        payload_truncated: false,
        peer: None,
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let entry = fixture(&args[1], &args[2]);
    let f = || black_box(black_box(&entry).encode());
    if args[3] == "dump" {
        std::io::stdout().write_all(&f()).unwrap();
        return;
    }
    let n = args[3].parse::<u32>().unwrap();
    for _ in 0..100 {
        drop(f());
    }
    let start = Instant::now();
    let cpu0 = cpu();
    #[cfg(meter)]
    let b = meter::totals();
    for _ in 0..n {
        drop(f());
    }
    #[cfg(meter)]
    let a = meter::totals();
    let cpu_ns = cpu() - cpu0;
    let wall = start.elapsed().as_nanos();
    #[cfg(meter)]
    {
        println!("{} {}", a.0 - b.0, a.1 - b.1);
    }
    #[cfg(not(meter))]
    {
        println!("{cpu_ns} {wall}");
    }
    black_box((cpu_ns, wall));
}
