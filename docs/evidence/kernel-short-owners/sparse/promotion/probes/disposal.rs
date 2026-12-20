// Parse and edit on the creator. The allocating thread keeps the outer
// vector. Only destruction of its eight messages is inside the clocks.
use super::{Batch, edit, timing};
use protobuf::{Parse, Serialize};
use std::sync::mpsc::sync_channel;
use std::time::Instant;

const COUNT: usize = 8;
const WARM: usize = 16;
const SAMPLES: usize = 128;

pub fn check(wire: &[u8], expected: &[u8], indices: &[usize]) {
    let detached = {
        let mut input = wire.to_vec();
        let donor = Batch::parse(expected).unwrap();
        let mut msg = Batch::parse(&input).unwrap();
        edit(&mut msg, &donor, indices);
        let independent = |a: &[u8], b: &[u8]| {
            assert_eq!(a, b);
            if !a.is_empty() {
                assert_ne!(a.as_ptr(), b.as_ptr());
            }
        };
        for i in 0..donor.values().len() {
            independent(msg.values().get(i).unwrap(), donor.values().get(i).unwrap());
        }
        for i in 0..donor.labels().len() {
            independent(
                msg.labels().get(i).unwrap().as_bytes(),
                donor.labels().get(i).unwrap().as_bytes(),
            );
        }
        input.fill(0);
        msg
    };
    std::thread::scope(|scope| {
        scope.spawn(move || {
            assert_eq!(detached.serialized_len(), expected.len());
            assert_eq!(detached.serialize().unwrap(), expected);
            drop(detached);
        });
    });
}

fn release(batch: &mut Vec<Batch>) -> (u64, u64) {
    let cpu = timing::cpu_ns();
    let wall = Instant::now();
    batch.clear();
    let elapsed = wall.elapsed().as_nanos() as u64;
    (timing::cpu_ns() - cpu, elapsed)
}

pub fn measure(remote: bool, prepare: impl Fn() -> Batch) {
    // Start the worker in both modes. Wait for completion of a whole
    // batch before preparing the next, even in remote mode.
    let (send, receive) = sync_channel::<Vec<Batch>>(0);
    let (reply, done) = sync_channel(0);
    let worker = std::thread::spawn(move || {
        while let Ok(mut batch) = receive.recv() {
            let elapsed = release(&mut batch);
            reply.send((batch, elapsed)).unwrap();
        }
    });
    let mut batch = Vec::with_capacity(COUNT);
    let mut samples = [0; SAMPLES];
    let mut total = 0;
    for i in 0..WARM + SAMPLES {
        batch.extend((0..COUNT).map(|_| prepare()));
        std::hint::black_box(&batch);
        let elapsed;
        if remote {
            send.send(batch).unwrap();
            (batch, elapsed) = done.recv().unwrap();
        } else {
            elapsed = release(&mut batch);
        }
        assert!(batch.is_empty());
        if i >= WARM {
            total += elapsed.0;
            samples[i - WARM] = elapsed.1;
        }
    }
    drop(send);
    worker.join().unwrap();
    samples.sort_unstable();
    println!("{total} {} {}", samples[63], samples[126]);
}
