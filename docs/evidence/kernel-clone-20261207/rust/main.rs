use protobuf::{CopyFrom, Parse, Serialize};
use std::hint::black_box;
use std::time::Instant;

#[allow(nonstandard_style, unused, clippy::all)]
mod cases {
    mod generated { include!("cases.rs"); }
    pub use generated::*;
}

#[cfg(feature = "meter")]
mod meter;

const SCALARS: &[u8] = include_bytes!("wire.bin");
const NODE: &[u8] = include_bytes!("node4.bin");

fn name(history: bool) -> cases::Name {
    let mut message = cases::Name::new();
    for byte in (if history { b'a' } else { b'h' })..=b'h' {
        message.set_name(char::from(byte).to_string().repeat(1024));
    }
    message
}

fn check() {
    let wire = [&[10, 128, 8][..], &[b'h'; 1024]].concat();
    for history in [false, true] {
        let mut source = name(history);
        let owned = source.clone();
        let mut reused = cases::Name::new();
        reused.set_name("previous destination");
        reused.copy_from(source.as_view());
        source.set_name("changed source");
        drop(source);
        assert_eq!(owned.name().as_bytes(), &[b'h'; 1024]);
        assert_eq!(owned.serialize().unwrap(), wire);
        assert_eq!(reused.serialize().unwrap(), wire);
    }
    let mut original = cases::Node::parse(NODE).unwrap();
    let copy = original.clone();
    original.child_mut().set_n(42);
    drop(original);
    assert_eq!(copy.child().n(), 2);
    assert_eq!(copy.serialize().unwrap(), NODE);
    let original = cases::Scalars::parse(SCALARS).unwrap();
    assert_eq!(original.clone().serialize().unwrap(), SCALARS);
    assert!(cases::Empty::new().clone().serialize().unwrap().is_empty());
}

fn cpu_ns() -> u64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime receives writable storage of the declared type.
    assert_eq!(unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut now) }, 0);
    now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64
}

#[inline(never)]
fn copies<T: Clone>(source: &T, iterations: usize) {
    for _ in 0..iterations {
        drop(black_box(black_box(source).clone()));
    }
}

fn measure<T: Clone>(source: &T, iterations: usize) {
    #[cfg(not(feature = "meter"))] {
        copies(source, iterations / 8);
        let wall = Instant::now();
        let cpu = cpu_ns();
        copies(source, iterations);
        let cpu = cpu_ns() - cpu;
        println!("{cpu},{}", wall.elapsed().as_nanos());
    }
    #[cfg(feature = "meter")] {
        let counts = meter::count(|| copies(source, iterations));
        println!("{},{},{}", counts[0], counts[1], counts[2]);
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let case = args.next().expect("case or verify");
    if case == "verify" {
        check();
        return;
    }
    let iterations = args.next().expect("iterations").parse().unwrap();
    match case.as_str() {
        "empty" => measure(&cases::Empty::new(), iterations),
        "scalars" => measure(&cases::Scalars::parse(SCALARS).unwrap(), iterations),
        "name" | "name8" => measure(&name(case == "name8"), iterations),
        "node4" => measure(&cases::Node::parse(NODE).unwrap(), iterations),
        _ => panic!("unknown case {case}"),
    }
}
