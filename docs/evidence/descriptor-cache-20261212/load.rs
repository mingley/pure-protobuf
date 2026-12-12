// The replay script appends the existing process clock and supplies meter.rs.
use pbrs::DescriptorPool;
use prost_reflect::DescriptorPool as Peer;
use std::{hint::black_box, sync::Arc};

#[cfg(feature = "measure-alloc")]
mod meter {
    include!("meter.rs");
}

fn slot(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0usize, |h, &b| h.wrapping_mul(31).wrapping_add(b.into()))
        % 64
}

fn occupy(target: usize) {
    // A valid FileDescriptorSet with a distinct file name and no messages.
    let mut file = *b"\x0a\x0a\x0a\x08aa.proto";
    for a in b'a'..=b'z' {
        for b in b'a'..=b'z' {
            file[4] = a;
            file[5] = b;
            if slot(&file) == target {
                assert!(
                    DescriptorPool::from_file_descriptor_set(&file)
                        .unwrap()
                        .collect_names()
                        .is_empty()
                );
                return;
            }
        }
    }
    panic!("unreachable slot {target}");
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [path, name, mode, count] = args.as_slice() else {
        panic!("expected fds path, message name, operation and iterations")
    };
    let input = std::fs::read(path).unwrap();
    let bytes = &input[..];
    let n: usize = count.parse().unwrap();
    assert!(n > 0);
    let native = || DescriptorPool::from_file_descriptor_set(black_box(bytes)).unwrap();
    let peer = || Peer::decode(black_box(bytes)).unwrap();
    match mode.as_str() {
        "cold" | "peer-cold" => assert_eq!(n, 1),
        "hit" | "collision" => {
            if mode == "collision" {
                occupy(slot(bytes));
            }
            let first = native().get_message(name).unwrap();
            let next = native().get_message(name).unwrap();
            assert_eq!(Arc::ptr_eq(&first, &next), mode == "hit");
        }
        "peer" => assert!(peer().get_message_by_name(name).is_some()),
        _ => panic!("unknown operation"),
    }
    let run = || {
        if mode == "peer" || mode == "peer-cold" {
            for _ in 0..n {
                drop(black_box(peer()));
            }
        } else {
            for _ in 0..n {
                drop(black_box(native()));
            }
        }
    };
    #[cfg(feature = "measure-alloc")]
    {
        let (calls, requested, returned) = meter::batch(run);
        println!("{calls},{requested},{returned}");
    }
    #[cfg(not(feature = "measure-alloc"))]
    {
        let start = clock();
        let wall = std::time::Instant::now();
        run();
        let elapsed = wall.elapsed().as_nanos();
        let cpu = clock() - start;
        println!("{cpu},{elapsed}");
    }
    if mode == "cold" {
        assert!(native().get_message(name).is_some());
    } else if mode == "peer-cold" {
        assert!(peer().get_message_by_name(name).is_some());
    }
}
