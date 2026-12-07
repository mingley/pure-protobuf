use pbrs::{DescriptorPool, DynamicMessage, MessageDescriptor, Serialize, Value};
use prost::Message;
use prost_reflect::{
    DescriptorPool as PeerPool, DynamicMessage as Peer, MessageDescriptor as PeerDesc,
    Value as PeerValue,
};
use std::{hint::black_box, sync::Arc, time::Instant};

fn varint(field: u32, value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    prost::encoding::encode_varint(u64::from(field) << 3, &mut bytes);
    prost::encoding::encode_varint(value, &mut bytes);
    bytes
}
fn len(field: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    prost::encoding::encode_varint((u64::from(field) << 3) | 2, &mut bytes);
    prost::encoding::encode_varint(payload.len() as u64, &mut bytes);
    bytes.extend_from_slice(payload);
    bytes
}

struct Fixture {
    name: &'static str,
    desc: Arc<MessageDescriptor>,
    peer: PeerDesc,
    wire: Vec<u8>,
    unknowns: usize,
}
fn fixture(
    name: &'static str,
    ty: &str,
    wire: Vec<u8>,
    unknowns: usize,
    pool: &DescriptorPool,
    peer: &PeerPool,
) -> Fixture {
    let name_type = format!("fieldcheck.{ty}");
    Fixture {
        name,
        desc: pool.get_message(&name_type).unwrap(),
        peer: peer.get_message_by_name(&name_type).unwrap(),
        wire,
        unknowns,
    }
}
fn cpu_ns() -> u64 {
    #[repr(C)]
    struct Time {
        sec: std::ffi::c_long,
        nsec: std::ffi::c_long,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: std::ffi::c_int, time: *mut Time) -> std::ffi::c_int;
    }
    let mut t = Time { sec: 0, nsec: 0 };
    assert_eq!(unsafe { clock_gettime(2, &mut t) }, 0);
    t.sec as u64 * 1_000_000_000 + t.nsec as u64
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let data = std::fs::read(&args[1]).unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&data).unwrap());
    let peer = PeerPool::decode(data.as_slice()).unwrap();
    let sparse = [
        varint(17, 7),
        len(40, b"old"),
        varint(512, 9),
        varint(103, 11),
        len(4096, &[3, 2, 1]),
        varint(16, 2),
        varint(513, 5),
    ]
    .concat();
    let controls = [
        fixture(
            "dense-low",
            "Dense",
            [varint(1, 4), varint(2, 5), varint(3, 6), varint(4, 7)].concat(),
            0,
            &pool,
            &peer,
        ),
        fixture(
            "dense-unknown",
            "Dense",
            [varint(5, 4), varint(25, 5), varint(513, 6)].concat(),
            3,
            &pool,
            &peer,
        ),
        fixture(
            "sparse-first-last",
            "Sparse",
            [varint(17, 2), varint(512, 3), len(4096, &[4, 5])].concat(),
            0,
            &pool,
            &peer,
        ),
        fixture(
            "sparse-oneof-ext",
            "Sparse",
            sparse.clone(),
            2,
            &pool,
            &peer,
        ),
        fixture(
            "gap-known-unknown",
            "Gap",
            [varint(1, 7), varint(3, 8), varint(4, 9), varint(6, 10)].concat(),
            2,
            &pool,
            &peer,
        ),
        fixture(
            "gap-nested",
            "Gap",
            [varint(2, 3), len(8, &sparse)].concat(),
            0,
            &pool,
            &peer,
        ),
        fixture(
            "empty-schema-unknown",
            "Empty",
            varint(1, 4),
            1,
            &pool,
            &peer,
        ),
        fixture(
            "required-valid",
            "Required",
            [varint(1, 3), len(5, &varint(1, 4))].concat(),
            0,
            &pool,
            &peer,
        ),
    ];
    for f in &controls {
        let m =
            DynamicMessage::parse_with_pool(f.desc.clone(), Some(pool.clone()), &f.wire).unwrap();
        let without_pool = DynamicMessage::parse_with(f.desc.clone(), &f.wire).unwrap();
        assert_eq!(without_pool, m, "{}", f.name);
        assert!(without_pool.pool().is_none());
        let p = Peer::decode(f.peer.clone(), f.wire.as_slice()).unwrap();
        let a = m.serialize().unwrap();
        let b = p.encode_to_vec();
        assert_eq!(
            Peer::decode(f.peer.clone(), a.as_slice()).unwrap(),
            p,
            "{}",
            f.name
        );
        assert_eq!(
            DynamicMessage::parse_with_pool(f.desc.clone(), Some(pool.clone()), &b).unwrap(),
            m,
            "{}",
            f.name
        );
        assert_eq!(
            m.unknown_fields().fields.as_slice().len(),
            f.unknowns,
            "{}",
            f.name
        );
        if f.name == "sparse-oneof-ext" {
            assert_eq!(m.get_singular(512), Some(&Value::Int32(9)));
            assert!(!m.has(40));
            assert_eq!(m.get_extension(103), Some(&Value::Uint32(11)));
            let ext = peer.get_extension_by_name("fieldcheck.extra").unwrap();
            assert_eq!(*p.get_extension(&ext), PeerValue::U32(11));
        }
    }
    let required = pool.get_message("fieldcheck.Required").unwrap();
    for invalid in [
        vec![],
        len(5, &[8, 1]),
        [varint(1, 1), len(5, &[])].concat(),
        vec![0],
    ] {
        assert!(
            DynamicMessage::parse_with_pool(required.clone(), Some(pool.clone()), &invalid)
                .is_err()
        );
        assert!(DynamicMessage::parse_with(required.clone(), &invalid).is_err());
    }
    if args[2] == "verify" {
        println!(
            "eight dynamic field shapes and required/oneof/extension/unknown peer controls passed"
        );
        return;
    }
    let native = args[2] == "native";
    let unpooled = args[2] == "native-unpooled";
    assert!(native || unpooled || args[2] == "peer");
    let rotation: usize = args[3].parse().unwrap();
    for pos in 0..controls.len() {
        let f = &controls[(pos + rotation) % controls.len()];
        let run = || {
            if native {
                black_box(
                    DynamicMessage::parse_with_pool(
                        f.desc.clone(),
                        Some(pool.clone()),
                        black_box(&f.wire),
                    )
                    .unwrap(),
                );
            } else if unpooled {
                black_box(DynamicMessage::parse_with(f.desc.clone(), black_box(&f.wire)).unwrap());
            } else {
                black_box(Peer::decode(f.peer.clone(), black_box(f.wire.as_slice())).unwrap());
            }
        };
        let iterations = 15000;
        for _ in 0..iterations / 10 {
            run()
        }
        let start = Instant::now();
        let cpu = cpu_ns();
        for _ in 0..iterations {
            run()
        }
        let elapsed = cpu_ns() - cpu;
        println!(
            "{pos},{},{iterations},{elapsed},{}",
            f.name,
            start.elapsed().as_nanos()
        );
    }
}
