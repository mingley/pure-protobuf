// Use the same clock, allocator and batching as the full consumer.
include!("shared.rs");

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

    for case in ["one", "words-9", "double-9", "words", "double"] {
        let wire = std::fs::read(format!("{case}.bin")).unwrap();
        let native =
            DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &wire).unwrap();
        let reflected = Peer::decode(other.clone(), &*wire).unwrap();
        assert_eq!(native.serialized_len(), wire.len());
        assert_eq!(reflected.encoded_len(), wire.len());
        assert_eq!(native.serialize().unwrap(), wire);
        assert_eq!(reflected.encode_to_vec(), wire);

        if case == "one" {
            assert_eq!(wire, [10, 1, 1]);
            let mut buffer = Vec::with_capacity(wire.len());
            if peer {
                measure("one/reuse", mode, wire.len(), || {
                    buffer.clear();
                    black_box(&reflected)
                        .encode(black_box(&mut buffer))
                        .unwrap();
                    black_box(&buffer);
                });
            } else {
                measure("one/reuse", mode, wire.len(), || {
                    buffer.clear();
                    black_box(&native).encode(black_box(&mut buffer)).unwrap();
                    black_box(&buffer);
                });
            }
            assert_eq!(buffer, wire);
        } else {
            let key = format!("{case}/length");
            if peer {
                measure(&key, mode, wire.len(), || {
                    black_box(black_box(&reflected).encoded_len());
                });
            } else {
                measure(&key, mode, wire.len(), || {
                    black_box(black_box(&native).serialized_len());
                });
            }
        }
    }
}
