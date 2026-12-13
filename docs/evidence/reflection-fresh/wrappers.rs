// Compare two dynamic Rust writers with the C++ encoder in wrappers.py.
use pbrs::{DescriptorPool, DynamicMessage, Serialize};
use prost::Message;
use prost_reflect::{DescriptorPool as PeerPool, DynamicMessage as Peer};
use std::{fs, sync::Arc};

fn main() {
    let fds = fs::read("wrappers.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    let desc = pool.get_message("fresh.Envelope").unwrap();
    let other = PeerPool::decode(&*fds)
        .unwrap()
        .get_message_by_name("fresh.Envelope")
        .unwrap();
    let mut reused = Vec::new();
    for n in [16379, 124, 0] {
        let wire = fs::read(format!("siblings-{n}.wire")).unwrap();
        let message =
            DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &wire).unwrap();
        assert!(message.has(16) && message.has(17) && message.has(18));
        assert_eq!(message.serialized_len(), wire.len());
        assert_eq!(message.serialize().unwrap(), wire);
        reused.clear();
        message.encode(&mut reused).unwrap();
        assert_eq!(reused, wire);

        let peer = Peer::decode(other.clone(), &*wire).unwrap();
        assert_eq!(peer.encoded_len(), wire.len());
        assert_eq!(peer.encode_to_vec(), wire);
        reused.clear();
        peer.encode(&mut reused).unwrap();
        assert_eq!(reused, wire);
    }
}
