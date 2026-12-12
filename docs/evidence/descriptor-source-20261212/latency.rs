// Exercise the same uncached construction and drop one operation at a time.
use pbrs::DescriptorPool;
use prost_reflect::DescriptorPool as Peer;
use std::{hint::black_box, sync::Arc, time::Instant};

#[allow(dead_code)]
mod loader {
    include!("../main.rs");

    pub fn occupy_slot(bytes: &[u8]) {
        occupy(slot(bytes));
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [file, name, mode] = args.as_slice() else {
        panic!("expected file, message name and mode")
    };
    let input = std::fs::read(file).unwrap();
    let bytes = &input[..];
    let native = || DescriptorPool::from_file_descriptor_set(black_box(bytes)).unwrap();
    let peer = || Peer::decode(black_box(bytes)).unwrap();
    match mode.as_str() {
        "collision" => {
            loader::occupy_slot(bytes);
            let first = native().get_message(name).unwrap();
            let second = native().get_message(name).unwrap();
            assert!(!Arc::ptr_eq(&first, &second));
        }
        "peer" => assert!(peer().get_message_by_name(name).is_some()),
        _ => panic!("unexpected mode"),
    }
    let run = || {
        if mode == "peer" {
            drop(black_box(peer()));
        } else {
            drop(black_box(native()));
        }
    };
    for _ in 0..16 {
        run();
    }
    let mut ns = [0u64; 1024];
    for t in &mut ns {
        let start = Instant::now();
        run();
        *t = start.elapsed().as_nanos() as u64;
    }
    ns.sort_unstable();
    // Nearest rank, one-based.
    println!(
        "{},{},{}",
        ns.len(),
        ns[ns.len() / 2 - 1],
        ns[(99 * ns.len()).div_ceil(100) - 1]
    );
}
