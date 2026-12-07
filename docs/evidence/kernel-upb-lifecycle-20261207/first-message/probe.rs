use protobuf::{Parse, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused, clippy::all)]
mod cases {
    mod generated {
        include!("cases.rs");
    }
    pub use generated::*;
}

extern "C" {
    fn process_ns() -> u64;
    fn initialize_c(desc: *const u8, len: usize);
    fn finish_c();
    fn verify_stage(stage: i32, data: *const u8, len: usize);
    fn run_c(data: *const u8, len: usize, iterations: usize);
    fn run_c_new(is_empty: i32, iterations: usize);
}
#[link(name = "node", kind = "static")]
extern "C" {
    fn node_init(desc: *const u8, len: usize);
    fn node_done();
    fn node_check(owned: i32, depth: i32, data: *const u8, len: usize);
    fn node_run(owned: i32, depth: i32, data: *const u8, len: usize, iterations: usize);
    fn arena_only(n: usize);
}

const STAGES: [&str; 9] = ["arena_only", "new_empty", "new_scalars", "parse_full",
    "parse_node2", "parse_node4", "parse_node8", "fuse_node2", "fuse_node8"];
const ITERATIONS: [usize; 9] = [250_000, 250_000, 200_000, 80_000, 50_000, 28_000, 14_000, 40_000, 8_000];
const FULL: &[u8] = include_bytes!("../wire.bin");

fn node_case(stage: usize) -> (i32, &'static [u8]) {
    match stage {
        4 | 7 => (2, include_bytes!("../node2.bin")),
        5 => (4, include_bytes!("../node4.bin")),
        6 | 8 => (8, include_bytes!("../node8.bin")),
        _ => unreachable!(),
    }
}
fn owned(depth: i32) -> cases::Node {
    let mut child = cases::Node::new();
    child.set_n(depth);
    for number in (1..depth).rev() {
        let mut parent = cases::Node::new();
        parent.set_n(number);
        parent.set_child(child);
        child = parent;
    }
    child
}
fn setup() {
    let scalars = include_bytes!("../mini.txt");
    let node = include_bytes!("../node.mini");
    unsafe { initialize_c(scalars.as_ptr(), scalars.len()); node_init(node.as_ptr(), node.len()); }
}
fn close() { unsafe { node_done(); finish_c(); } }

fn checks() {
    assert!(cases::Empty::new().serialize().unwrap().is_empty());
    assert!(cases::Scalars::new().serialize().unwrap().is_empty());
    let s = cases::Scalars::parse(FULL).unwrap();
    assert_eq!((s.id(), s.seq(), s.ok(), i32::from(s.status()), s.ts(), s.lat()),
               (7, 3, true, 1, 1_700_000_000, 1.5));
    assert_eq!(s.serialize().unwrap(), FULL);
    assert!(cases::Scalars::parse(&[0x31, 0x05]).is_err());
    for stage in [0, 1, 5] {
        let data = if stage == 5 { FULL } else { &[] };
        unsafe { verify_stage(stage, data.as_ptr(), data.len()); }
    }
    for stage in 4..STAGES.len() {
        let (depth, data) = node_case(stage);
        let fuse = stage >= 7;
        let m = if fuse { owned(depth) } else { cases::Node::parse(data).unwrap() };
        let mut view = m.as_view();
        for number in 1..=depth {
            assert_eq!(view.n(), number);
            assert_eq!(view.has_child(), number < depth);
            if number < depth { view = view.child(); }
        }
        assert_eq!(m.serialize().unwrap(), data);
        unsafe { node_check(i32::from(fuse), depth, data.as_ptr(), data.len()); }
    }
}
#[inline(never)]
fn batch<T>(n: usize, mut operation: impl FnMut() -> T) {
    for _ in 0..n {
        let message = operation();
        black_box(&message);
        drop(message);
    }
}
fn run(stage: usize, rust: bool, n: usize) {
    if rust {
        match stage {
            0 => batch(n, protobuf::__internal::runtime::Arena::new),
            1 => batch(n, cases::Empty::new),
            2 => batch(n, cases::Scalars::new),
            3 => batch(n, || cases::Scalars::parse(black_box(FULL)).unwrap()),
            4..=6 => {
                let (_, data) = node_case(stage);
                batch(n, || cases::Node::parse(black_box(data)).unwrap());
            }
            7..=8 => {
                let (depth, _) = node_case(stage);
                batch(n, || owned(black_box(depth)));
            }
            _ => unreachable!(),
        }
    } else {
        unsafe { match stage {
            0 => arena_only(n),
            1 => run_c_new(1, n),
            2 => run_c_new(0, n),
            3 => run_c(FULL.as_ptr(), FULL.len(), n),
            _ => { let (depth, data) = node_case(stage); node_run(i32::from(stage >= 7), depth, data.as_ptr(), data.len(), n); }
        } }
    }
}

#[cfg(feature = "meter")]
mod meter;
fn main() {
    setup();
    checks();
    #[cfg(feature = "meter")]
    meter::measure();
    #[cfg(not(feature = "meter"))]
    if let Some(mode) = std::env::args().nth(1) {
        if mode != "verify" {
            let rust = match mode.as_str() { "rust" => true, "c" => false, _ => panic!("expected rust, c or verify") };
            let pair: usize = std::env::args().nth(2).unwrap().parse().unwrap();
            for stage in 0..STAGES.len() { run(stage, rust, ITERATIONS[stage]/8); }
            for position in 0..STAGES.len() {
                let stage = (position + pair) % STAGES.len();
                let start = unsafe { process_ns() };
                run(stage, rust, ITERATIONS[stage]);
                let cpu = unsafe { process_ns() } - start;
                println!("{},{},{},{}", position, STAGES[stage], ITERATIONS[stage], cpu);
            }
        }
    }
    checks();
    close();
}
