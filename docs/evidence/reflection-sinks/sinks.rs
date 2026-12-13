// replay.sh prepends PK-18c's measurement routines and appends its clock.
use prost::bytes::BufMut;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let peer = match args[1].as_str() {
        "native" => false,
        "peer" => true,
        _ => panic!("invalid implementation"),
    };
    let mode = &args[2];
    let fds = std::fs::read("cases.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    let desc = pool.get_message("study.Samples").unwrap();
    let other = PeerPool::decode(&*fds)
        .unwrap()
        .get_message_by_name("study.Samples")
        .unwrap();
    for (kind, width) in [("fixed32", 4), ("double", 8)] {
        for n in [1, 16, 32, 256] {
            let wire = std::fs::read(format!("{kind}-{n}.bin")).unwrap();
            let native =
                DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &wire).unwrap();
            let reflected = Peer::decode(other.clone(), &*wire).unwrap();
            assert_eq!(native.serialized_len(), wire.len());
            assert_eq!(reflected.encoded_len(), wire.len());
            let header = wire.len() - n * width;
            let split = header + (n / 2) * width + width / 2;
            for (label, cut) in [("slice", None), ("chain", Some(split))] {
                let key = format!("{kind}/{n}/{label}");
                let mut data: Vec<u8> = wire.iter().map(|b| !b).collect();
                let mut remaining = usize::MAX;
                macro_rules! run {
                    ($message:expr, $sink:expr) => {{
                        let mut action = || {
                            let mut sink = $sink;
                            black_box(&$message).encode(black_box(&mut sink)).unwrap();
                            remaining = black_box(sink.remaining_mut());
                        };
                        if mode == "trace" {
                            eprintln!("BEGIN {key} {}", wire.len());
                            action();
                            eprintln!("END");
                        } else {
                            measure(&key, mode, wire.len(), &mut action);
                        }
                    }};
                }
                // Select the message and output types outside the timed batch.
                macro_rules! send {
                    ($message:expr) => {
                        if let Some(mid) = cut {
                            run!($message, {
                                let (first, second) = data.split_at_mut(mid);
                                first.chain_mut(second)
                            });
                        } else {
                            run!($message, data.as_mut_slice());
                        }
                    };
                }
                if peer {
                    send!(reflected);
                } else {
                    send!(native);
                }
                assert_eq!(remaining, 0, "{key}");
                assert_eq!(data, wire, "{key}");
            }
        }
    }
}
