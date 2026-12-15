// A public consumer. build.sh appends the shared process CPU clock.
use pbrs::{DescriptorPool, DynamicMessage, Serialize};
use prost::Message;
use prost_reflect::{DescriptorPool as OtherPool, DynamicMessage as Other};
use std::{fs, hint::black_box, sync::Arc};
#[cfg(feature = "measure-alloc")]
mod meter;

#[inline(never)]
fn batch(n: usize, action: &dyn Fn(usize)) {
    for i in 0..n {
        action(i);
    }
}

#[cfg(feature = "measure-alloc")]
fn measure(label: &str, mode: &str, readers: usize, read: impl Fn(usize, usize) + Sync) {
    assert_eq!((mode, readers), ("alloc", 1));
    let run = || batch(256, &|i| read(0, i));
    run();
    let (requests, bytes, freed) = meter::batch(run);
    assert_eq!((requests % 256, bytes % 256, freed), (0, 0, bytes));
    println!("{label} {} {}", requests / 256, bytes / 256);
}

#[cfg(not(feature = "measure-alloc"))]
fn measure(label: &str, mode: &str, readers: usize, read: impl Fn(usize, usize) + Sync) {
    use std::{sync::Barrier, thread, time::Instant};
    if mode == "cost" {
        assert_eq!(readers, 1);
        batch(256, &|i| read(0, i));
        println!("{label}");
        return;
    }
    assert_eq!(mode, "time");
    let n = if label.starts_with("words") {
        1024
    } else {
        16384
    };
    let ready = Barrier::new(readers);
    let worker = |id| {
        let action = |i| read(id, i);
        let mut samples = Vec::with_capacity(2048);
        batch(256, &action);
        ready.wait();
        let start = Instant::now();
        let cpu = clock();
        batch(n, &action);
        let end_cpu = clock();
        let end = Instant::now();
        ready.wait();
        for i in 0..2048 {
            let t = Instant::now();
            action(i);
            samples.push(t.elapsed().as_nanos());
        }
        (start, end, cpu, end_cpu, samples)
    };
    let runs = thread::scope(|scope| {
        let threads: Vec<_> = (0..readers)
            .map(|id| scope.spawn(move || worker(id)))
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    // The process clock covers all workers. Count their union once.
    let cpu = runs.iter().map(|r| r.3).max().unwrap() - runs.iter().map(|r| r.2).min().unwrap();
    let wall = runs.iter().map(|r| r.1).max().unwrap() - runs.iter().map(|r| r.0).min().unwrap();
    let mut samples: Vec<_> = runs.into_iter().flat_map(|r| r.4).collect();
    samples.sort_unstable();
    let p = |q: usize| samples[(q * samples.len()).div_ceil(100) - 1];
    println!(
        "{label} {} {cpu} {} {} {}",
        n * readers,
        wall.as_nanos(),
        p(50),
        p(99)
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let (mode, side) = (args[1].as_str(), args[2].as_str());
    let readers: usize = args[3].parse().unwrap();
    let fds = fs::read("mix.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    let other = OtherPool::decode(fds.as_slice()).unwrap();
    let native: Vec<_> = (0..64)
        .map(|i| pool.get_message(&format!("study.Type{i}")).unwrap())
        .collect();
    let peer: Vec<_> = (0..64)
        .map(|i| {
            other
                .get_message_by_name(&format!("study.Type{i}"))
                .unwrap()
        })
        .collect();
    let wrappers: Vec<_> = (0..readers).map(|_| Arc::new((*pool).clone())).collect();
    for wrapper in &wrappers {
        assert!(!Arc::ptr_eq(&pool, wrapper));
        assert!(Arc::ptr_eq(
            &native[1],
            &wrapper.get_message("study.Type1").unwrap()
        ));
    }
    // Warm all 64 types in a fixed order. Both readers must match protoc's
    // canonical encoding before we time the owned parse and drop.
    let mut cases: Vec<_> = ["one", "scalar", "nested", "words"]
        .map(|name| {
            let bytes = fs::read(format!("{name}.bin")).unwrap();
            let expected = fs::read(format!("{name}.expected")).unwrap();
            for (a, b) in native.iter().zip(&peer) {
                let msg =
                    DynamicMessage::parse_with_pool(a.clone(), Some(pool.clone()), &bytes).unwrap();
                assert_eq!(msg.serialize().unwrap(), expected);
                assert_eq!(
                    Other::decode(b.clone(), bytes.as_slice())
                        .unwrap()
                        .encode_to_vec(),
                    expected
                );
            }
            (name, bytes)
        })
        .into_iter()
        .flat_map(|(name, data)| {
            [
                ("first", 0, 1),
                ("second", 1, 1),
                ("2", 0, 2),
                ("8", 0, 8),
                ("64", 0, 64),
            ]
            .map(|(kind, base, width)| (format!("{name}.{kind}"), data.clone(), base, width))
        })
        .collect();
    if args[4] == "reverse" {
        cases.reverse();
    }
    for (label, bytes, base, width) in cases {
        let index = |id: usize, i: usize| base + ((i + id) & (width - 1));
        let wire = bytes.as_slice();
        match side {
            "native" | "wrapper" => {
                let handles: Vec<_> = (0..readers)
                    .map(|id| {
                        if side == "wrapper" {
                            &wrappers[id]
                        } else {
                            &pool
                        }
                    })
                    .collect();
                measure(&label, mode, readers, |id, i| {
                    let msg = DynamicMessage::parse_with_pool(
                        native[index(id, i)].clone(),
                        Some(handles[id].clone()),
                        black_box(wire),
                    )
                    .unwrap();
                    drop(black_box(msg));
                });
            }
            "peer" => measure(&label, mode, readers, |id, i| {
                let msg = Other::decode(peer[index(id, i)].clone(), black_box(wire)).unwrap();
                drop(black_box(msg));
            }),
            _ => panic!("unknown reader"),
        }
    }
}
