// Track whether a clone outlives the Arc backing a frame. The byte count
// describes the original allocation, even for a smaller Bytes view.
fn retention32(case: &str, n: usize) {
    let frame = match case {
        "frame" => envelope(n),
        "view" => envelope(1024),
        "run" => {
            // A 64 KiB frame with a final packed run at the sharing threshold.
            let mut data = vec![8, 1].repeat((65536 - n - 3) / 2);
            if (65536 - n - 3) % 2 != 0 {
                data.pop();
                data.extend([128, 1]);
            }
            data.extend([50, (n as u8) | 128, (n >> 7) as u8]);
            data.extend(std::iter::repeat_n(7, n));
            assert_eq!(data.len(), 65536);
            data
        }
        _ => panic!("unknown frame type"),
    };
    let source = || {
        let mut data = frame.clone();
        if case == "view" {
            data.resize(n, 0);
        }
        let owner: Arc<[u8]> = data.into();
        let weak = Arc::downgrade(&owner);
        (Bytes::from_owner(owner).slice(..frame.len()), weak)
    };
    let (bytes, owner) = source();
    let peer = r::Rpc32::decode(bytes).unwrap();
    assert!(owner.upgrade().is_none());
    let canonical = peer.encode_to_vec();
    assert_eq!(peer.ids, vec![7; if case == "run" { n } else { 1 }]);
    let live = ["unread", "read", "serialized"].map(|state| {
        let (bytes, owner) = source();
        let msg = p::Rpc32::parse_bytes(bytes).unwrap();
        let parsed = owner.upgrade().is_some();
        match state {
            "read" => assert!(msg.ids().iter().eq(peer.ids.iter().copied())),
            "serialized" => assert_eq!(msg.serialize().unwrap(), canonical),
            _ => {}
        }
        let mut copy = msg.clone();
        drop(msg);
        let cloned = owner.upgrade().is_some();
        assert!(copy.ids().iter().eq(peer.ids.iter().copied()));
        assert_eq!(copy.serialize().unwrap(), canonical);
        assert_eq!(copy.serialize().unwrap(), canonical);
        assert_eq!(owner.upgrade().is_some(), cloned);
        copy.ids_mut().push(99);
        assert!(owner.upgrade().is_none());
        let mut edited = peer.clone();
        edited.ids.push(99);
        assert_eq!(copy.serialize().unwrap(), edited.encode_to_vec());
        [parsed, cloned]
    });
    println!("{live:?}");
}
