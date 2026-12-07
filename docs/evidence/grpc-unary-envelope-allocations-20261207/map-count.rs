#[allow(unsafe_code)]
mod counters {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering};
    pub struct Counter;
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static BYTES: AtomicUsize = AtomicUsize::new(0);
    unsafe impl GlobalAlloc for Counter {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            CALLS.fetch_add(1, Ordering::Relaxed);
            BYTES.fetch_add(layout.size(), Ordering::Relaxed);
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }
    pub fn snapshot() -> (usize, usize) {
        (CALLS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed))
    }
}
#[global_allocator]
static ALLOC: counters::Counter = counters::Counter;
fn main() {
    let peer = "127.0.0.1:12345".parse().unwrap();
    for mode in ["unread", "read", "split", "local", "user", "override"] {
        let req = || {
            let mut request = Request::from_metadata(
                3u8,
                Metadata::new(),
                (mode != "local").then_some(peer),
                None,
                None,
            );
            if mode == "user" {
                request.extensions_mut().insert(321u16);
            }
            if mode == "override" {
                request.extensions_mut().insert(TcpConnectInfo::default());
            }
            request
        };
        let mut total = (0, 0);
        for _ in 0..1024 {
            let request = std::hint::black_box(req());
            let start = counters::snapshot();
            let mapped = std::hint::black_box(request.map(i16::from));
            assert_eq!(*mapped.get_ref(), 3);
            if matches!(mode, "read" | "user" | "override") {
                let remote = mapped
                    .extensions()
                    .get::<TcpConnectInfo>()
                    .unwrap()
                    .remote_addr();
                assert_eq!(remote, (mode != "override").then_some(peer));
                if mode == "user" {
                    assert_eq!(mapped.extensions().get::<u16>(), Some(&321));
                }
            }
            if mode == "split" {
                let (_, parts) = mapped.into_message_and_parts();
                assert_eq!(
                    parts
                        .extensions()
                        .get::<TcpConnectInfo>()
                        .unwrap()
                        .remote_addr(),
                    Some(peer)
                );
            }
            let end = counters::snapshot();
            total.0 += end.0 - start.0;
            total.1 += end.1 - start.1;
        }
        println!("{mode} 1024 {} {}", total.0, total.1);
    }
}
