// Compile as an example in the same locked consumer as the timed reads.
#[path = "../src/meter.rs"]
mod meter;
use pbrs::{ClearAndParse, DescriptorPool, DynamicMessage, Serialize};
use prost::Message;
use prost_reflect::{DescriptorPool as PeerPool, DynamicMessage as Peer};
use std::{fs, sync::Arc};

fn measure<T>(build: impl FnOnce() -> T, encode: impl FnOnce(&T) -> Vec<u8>) -> (String, Vec<u8>) {
    let mut value = None;
    let (requests, bytes, returned) = meter::batch(|| value = Some(build()));
    let held = bytes - returned;
    let encoded = encode(value.as_ref().unwrap());
    assert_eq!(meter::batch(|| drop(value)), (0, 0, held));
    (format!("{requests},{bytes},{held}"), encoded)
}

fn main() {
    let fds = fs::read("cases.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    let desc = pool.get_message("study.Samples").unwrap();
    let peer = PeerPool::decode(fds.as_slice())
        .unwrap()
        .get_message_by_name("study.Samples")
        .unwrap();
    let native =
        |b: &[u8]| DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), b).unwrap();
    let other = |b: &[u8]| Peer::decode(peer.clone(), b).unwrap();
    drop((native(&[]), other(&[])));

    println!("case,requests,bytes,held,peer_requests,peer_bytes,peer_held");
    for (field, width, name) in [(2, 4, "words"), (3, 8, "double")] {
        let run = |n: usize| {
            let mut buf = vec![((field << 3) | 2) as u8];
            prost::encoding::encode_varint((n * width) as u64, &mut buf);
            buf.resize(buf.len() + n * width, 0);
            buf
        };
        let check = |key: String, runs: &[usize]| {
            let wire: Vec<_> = runs.iter().copied().flat_map(run).collect();
            let (left, a) = measure(
                || native(&wire),
                |msg| {
                    assert_eq!(
                        msg.get_repeated(field).unwrap_or_default().len(),
                        runs.iter().sum::<usize>()
                    );
                    msg.serialize().unwrap()
                },
            );
            let (right, b) = measure(|| other(&wire), |msg| msg.encode_to_vec());
            assert_eq!(a, b);
            println!("{name}_{key},{left},{right}");
            if runs.len() > 1 {
                fs::write(format!("segments/{name}_{key}.bin"), wire).unwrap();
            }
        };
        for n in [
            0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256,
            257, 4096,
        ] {
            check(n.to_string(), &[n]);
        }
        for size in [1, 2, 4, 5, 8, 16, 64] {
            check(
                format!("runs_of_{size}"),
                &vec![size; 256_usize.div_ceil(size)],
            );
        }
        check("129_plus_1".into(), &[129, 1]);
        check("255_plus_1".into(), &[255, 1]);
        check("mixed".into(), &[0, 1, 10, 2, 3, 18, 0, 222]);
        // Cloning a short list can leave a non-power-of-two capacity.
        let seed = native(&run(3));
        let other_seed = other(&run(3));
        let extra = run(16);
        let (left, a) = measure(
            || {
                let mut msg = seed.clone();
                msg.merge_from_bytes(&extra).unwrap();
                msg
            },
            |msg| msg.serialize().unwrap(),
        );
        let (right, b) = measure(
            || {
                let mut msg = other_seed.clone();
                msg.merge(extra.as_slice()).unwrap();
                msg
            },
            |msg| msg.encode_to_vec(),
        );
        assert_eq!(a, run(19));
        assert_eq!(a, b);
        println!("{name}_clone_3_plus_16,{left},{right}");
        let mut partial = native(&run(129));
        let tail = run(127);
        assert_eq!(
            meter::batch(|| partial.merge_from_bytes(&tail).unwrap()),
            (0, 0, 0)
        );
        assert_eq!(partial.serialize().unwrap(), run(256));
    }
}
