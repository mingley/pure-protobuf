// One parsed message per operation. Match ownership and output reuse on both sides.
use pbrs::{DescriptorPool, DynamicMessage, Serialize};
use prost::Message;
use prost_reflect::{DescriptorPool as PeerPool, DynamicMessage as Peer};
use std::{hint::black_box, sync::Arc};
#[cfg(feature = "measure-alloc")]
mod meter;

#[inline(never)]
fn batch(n: usize, action: &mut dyn FnMut()) {
    for _ in 0..n {
        action();
    }
}

fn measure(key: &str, mode: &str, size: usize, mut action: impl FnMut()) {
    for _ in 0..32 {
        action();
    }
    #[cfg(feature = "measure-alloc")]
    {
        assert_eq!(mode, "alloc");
        let (count, bytes, released) = meter::batch(|| batch(64, &mut action));
        assert_eq!(bytes, released);
        assert_eq!((count % 64, bytes % 64), (0, 0));
        println!("{key} {size} {} {}", count / 64, bytes / 64);
    }
    #[cfg(not(feature = "measure-alloc"))]
    match mode {
        "cost" => {
            batch(256, &mut action);
            println!("{key} {size}");
        }
        "time" => {
            use std::time::Instant;
            let n = (3_000_000 / (size + 32)).clamp(2000, 60_000);
            let start = Instant::now();
            let cpu = clock();
            batch(n, &mut action);
            let cpu = clock() - cpu;
            let elapsed = start.elapsed().as_nanos();
            let mut times = Vec::with_capacity(4096);
            for _ in 0..4096 {
                let begin = Instant::now();
                action();
                times.push(begin.elapsed().as_nanos());
            }
            times.sort_unstable();
            println!(
                "{key} {size} {n} {cpu} {elapsed} {} {}",
                times[2047], times[4055]
            );
        }
        _ => panic!("invalid mode"),
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = match args[1].as_str() {
        "native" => false,
        "peer" => true,
        _ => panic!("invalid implementation"),
    };
    let fds = std::fs::read("cases.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    let desc = pool.get_message("study.Samples").unwrap();
    let other = PeerPool::decode(&*fds)
        .unwrap()
        .get_message_by_name("study.Samples")
        .unwrap();
    for case in [
        "empty", "one", "short", "ids", "mixed", "wide", "words", "double", "sint", "bool",
        "expanded", "scalar", "several", "nested",
    ] {
        let wire = std::fs::read(format!("{case}.bin")).unwrap();
        let native =
            DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &wire).unwrap();
        let reflected = Peer::decode(other.clone(), &*wire).unwrap();
        assert_eq!(native.serialized_len(), wire.len());
        assert_eq!(reflected.encoded_len(), wire.len());
        assert_eq!(native.serialize().unwrap(), wire);
        assert_eq!(reflected.encode_to_vec(), wire);
        let mut buffer = Vec::with_capacity(wire.len());
        let fresh = format!("{case}/fresh");
        let reuse = format!("{case}/reuse");
        let mode = &args[2];
        if peer {
            measure(&fresh, mode, wire.len(), || {
                black_box(black_box(&reflected).encode_to_vec());
            });
            measure(&reuse, mode, wire.len(), || {
                buffer.clear();
                black_box(&reflected)
                    .encode(black_box(&mut buffer))
                    .unwrap();
                black_box(&buffer);
            });
        } else {
            measure(&fresh, mode, wire.len(), || {
                black_box(black_box(&native).serialize().unwrap());
            });
            measure(&reuse, mode, wire.len(), || {
                buffer.clear();
                black_box(&native).encode(black_box(&mut buffer)).unwrap();
                black_box(&buffer);
            });
        }
        assert_eq!(buffer, wire);
    }
}
