// Linux x86_64. The two threads and all blocking I/O run in the measured process.
use std::{env, fs::File, io::Read, os::fd::FromRawFd, os::unix::net::UnixDatagram, thread};

const STEP: u64 = 250_000;
const N: usize = 10_064; // first 64 ticks warm the receiver
const MONOTONIC: i32 = 1;
const PROCESS_CPU: i32 = 2;
const THREAD_CPU: i32 = 3;
const ABSOLUTE: i32 = 1;

#[repr(C)]
#[derive(Default)]
struct Time {
    sec: i64,
    nsec: i64,
}
fn time(ns: u64) -> Time {
    Time {
        sec: (ns / 1_000_000_000) as i64,
        nsec: (ns % 1_000_000_000) as i64,
    }
}
unsafe extern "C" {
    fn clock_gettime(id: i32, t: *mut Time) -> i32;
    fn sched_setaffinity(pid: i32, len: usize, mask: *const u64) -> i32;
    fn sched_getaffinity(pid: i32, len: usize, mask: *mut u64) -> i32;
    fn timerfd_create(id: i32, flags: i32) -> i32;
    fn timerfd_settime(fd: i32, flags: i32, new: *const [Time; 2], old: *mut [Time; 2]) -> i32;
}
fn clock(id: i32) -> u64 {
    let mut t = Time::default();
    // SAFETY: caller supplies one writable Linux timespec.
    assert_eq!(unsafe { clock_gettime(id, &mut t) }, 0);
    t.sec as u64 * 1_000_000_000 + t.nsec as u64
}
fn pin(cpu: usize) {
    let mut mask = [0u64; 16];
    mask[cpu / 64] |= 1 << (cpu % 64);
    // SAFETY: pid 0 means this thread. The supplied mask has the stated size.
    assert_eq!(
        unsafe { sched_setaffinity(0, size_of_val(&mask), mask.as_ptr()) },
        0
    );
}
fn verify(cpu: usize) {
    let mut mask = [0u64; 16];
    // SAFETY: pid 0 means this thread. We supply a writable CPU set.
    assert_eq!(
        unsafe { sched_getaffinity(0, size_of_val(&mask), mask.as_mut_ptr()) },
        0
    );
    let mut expected = [0u64; 16];
    expected[cpu / 64] |= 1 << (cpu % 64);
    assert_eq!(expected, mask);
}
fn timer(start: u64) -> File {
    // SAFETY: a successful call returns a new fd owned by this thread.
    let fd = unsafe { timerfd_create(MONOTONIC, 0) };
    assert!(fd >= 0);
    let spec = [time(STEP), time(start)];
    // SAFETY: itimerspec is two adjacent timespecs. We do not request the old value.
    assert_eq!(
        unsafe { timerfd_settime(fd, ABSOLUTE, &spec, std::ptr::null_mut()) },
        0
    );
    // SAFETY: take unique ownership of fd and close it on drop.
    unsafe { File::from_raw_fd(fd) }
}
fn main() {
    let args: Vec<_> = env::args().collect();
    let guard = match args[1].as_str() {
        "timerfd" => 0,
        "guard" => 80_000,
        _ => panic!("unknown mode"),
    };
    let receiver = args[3].parse().unwrap();
    pin(receiver);
    verify(receiver);
    let sender = args[2].parse().unwrap();
    let (tx, rx) = UnixDatagram::pair().unwrap();
    tx.set_nonblocking(true).unwrap();
    let mut admitted = Vec::with_capacity(N);
    let cpu = clock(PROCESS_CPU);
    let recv_cpu = clock(THREAD_CPU);
    let worker = thread::spawn(move || {
        let send_cpu = clock(THREAD_CPU);
        pin(sender);
        verify(sender);
        let mut wake = Vec::with_capacity(N);
        let mut opened = Vec::with_capacity(N);
        let start = clock(MONOTONIC) + 1_000_000;
        let mut fd = timer(start - guard);
        while wake.len() < N {
            let mut buf = [0; 8];
            fd.read_exact(&mut buf).unwrap();
            let read = clock(MONOTONIC);
            let count = u64::from_ne_bytes(buf) as usize;
            assert!(count > 0);
            for _ in 0..count.min(N - wake.len()) {
                let due = start + wake.len() as u64 * STEP;
                let mut now = clock(MONOTONIC);
                assert!(read + guard >= due);
                while now < due {
                    std::hint::spin_loop();
                    now = clock(MONOTONIC);
                }
                let msg = wake.len().to_ne_bytes();
                assert_eq!(tx.send(&msg).unwrap(), msg.len());
                wake.push(now);
                opened.push(read);
            }
        }
        verify(sender);
        (start, wake, opened, clock(THREAD_CPU) - send_cpu)
    });
    for i in 0..N {
        let mut buf = [0; 8];
        assert_eq!(rx.recv(&mut buf).unwrap(), buf.len());
        admitted.push(clock(MONOTONIC));
        assert_eq!(usize::from_ne_bytes(buf), i);
    }
    let (start, wake, opened, send_cpu) = worker.join().unwrap();
    verify(receiver);
    let recv_cpu = clock(THREAD_CPU) - recv_cpu;
    let cpu = clock(PROCESS_CPU) - cpu;
    println!("{cpu} {send_cpu} {recv_cpu}");
    for i in 0..N {
        let due = start + i as u64 * STEP;
        assert!(due <= wake[i] && wake[i] <= admitted[i]);
        println!(
            "{} {} {}",
            opened[i] + guard - due,
            wake[i] - due,
            admitted[i] - due
        );
    }
}
