use pbrs::{ClearAndParse, DescriptorPool, DynamicMessage, MessageDescriptor, Serialize, table};
use prost::Message;
use prost_reflect::{
    DescriptorPool as PeerPool, DynamicMessage as Peer, MessageDescriptor as PeerDesc,
};
use std::{hint::black_box, sync::Arc};

const CASES: [&str; 4] = [
    "well-known-empty",
    "well-known-empty-unpooled",
    "empty-with-unknown",
    "empty-with-unknown-unpooled",
];
const UNKNOWN: &[u8] = &[0x98, 0x06, 0x05];

struct Inputs {
    pool: Arc<DescriptorPool>,
    desc: Arc<MessageDescriptor>,
    peer: PeerDesc,
}
impl Inputs {
    fn verify(&self) {
        for wire in [&[][..], UNKNOWN] {
            let expected_unknowns = usize::from(!wire.is_empty());
            let unpooled = DynamicMessage::parse_with(self.desc.clone(), wire).unwrap();
            assert!(unpooled.pool().is_none());
            assert!(Arc::ptr_eq(unpooled.descriptor(), &self.desc));
            assert_eq!(unpooled.serialize().unwrap(), wire);
            assert_eq!(
                unpooled.unknown_fields().fields.as_slice().len(),
                expected_unknowns
            );
            let peer = Peer::decode(self.peer.clone(), wire).unwrap();
            for pool in [Some(self.pool.clone()), None] {
                let parsed =
                    DynamicMessage::parse_with_pool(self.desc.clone(), pool.clone(), wire).unwrap();
                assert!(Arc::ptr_eq(parsed.descriptor(), &self.desc));
                match (parsed.pool(), pool.as_ref()) {
                    (Some(actual), Some(original)) => assert!(Arc::ptr_eq(actual, original)),
                    (None, None) => (),
                    _ => panic!("parse changed the associated pool"),
                }
                assert_eq!(
                    parsed.unknown_fields().fields.as_slice().len(),
                    expected_unknowns
                );
                let encoded = parsed.serialize().unwrap();
                assert_eq!(encoded, wire);
                assert_eq!(
                    Peer::decode(self.peer.clone(), encoded.as_slice()).unwrap(),
                    peer
                );
                let peer_wire = peer.encode_to_vec();
                assert_eq!(
                    DynamicMessage::parse_with_pool(self.desc.clone(), pool.clone(), &peer_wire)
                        .unwrap(),
                    parsed
                );
                let mut edited = parsed;
                edited.merge_from_bytes(UNKNOWN).unwrap();
                assert_eq!(
                    edited.unknown_fields().fields.as_slice().len(),
                    expected_unknowns + 1
                );
                edited.clear_and_parse(&[]).unwrap();
                assert!(edited.serialize().unwrap().is_empty());
                assert!(
                    DynamicMessage::parse_with_pool(self.desc.clone(), pool.clone(), &[0]).is_err()
                );
                for enforce in [false, true] {
                    let at = table::parse_dynamic_table_with(
                        self.desc.clone(),
                        pool.clone(),
                        wire,
                        table::RECURSION_LIMIT,
                        enforce,
                    );
                    assert_eq!(
                        at.unwrap().unknown.fields.as_slice().len(),
                        expected_unknowns
                    );
                    let over = table::parse_dynamic_table_with(
                        self.desc.clone(),
                        pool.clone(),
                        wire,
                        table::RECURSION_LIMIT + 1,
                        enforce,
                    );
                    assert!(over.is_err());
                }
            }
        }
    }

    #[inline(never)]
    fn batch(&self, stage: usize, native: bool, iterations: u64) {
        let wire: &[u8] = if stage < 2 { &[] } else { UNKNOWN };
        match (native, stage % 2 == 0) {
            (true, true) => {
                for _ in 0..iterations {
                    black_box(
                        DynamicMessage::parse_with_pool(
                            self.desc.clone(),
                            Some(self.pool.clone()),
                            black_box(wire),
                        )
                        .unwrap(),
                    );
                }
            }
            (true, false) => {
                for _ in 0..iterations {
                    black_box(
                        DynamicMessage::parse_with(self.desc.clone(), black_box(wire)).unwrap(),
                    );
                }
            }
            (false, _) => {
                for _ in 0..iterations {
                    black_box(Peer::decode(self.peer.clone(), black_box(wire)).unwrap());
                }
            }
        }
    }
}

#[cfg(feature = "measure-alloc")]
#[path = "../src/alloc_counts.rs"]
mod alloc_counts;

#[cfg(not(feature = "measure-alloc"))]
fn cpu_ns() -> u64 {
    #[repr(C)]
    struct Time {
        sec: std::ffi::c_long,
        nsec: std::ffi::c_long,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: std::ffi::c_int, time: *mut Time) -> std::ffi::c_int;
    }
    let mut time = Time { sec: 0, nsec: 0 };
    assert_eq!(unsafe { clock_gettime(2, &mut time) }, 0);
    time.sec as u64 * 1_000_000_000 + time.nsec as u64
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let descriptor = std::fs::read(&args[1]).unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&descriptor).unwrap());
    let inputs = Inputs {
        desc: pool.get_message("google.protobuf.Empty").unwrap(),
        peer: PeerPool::decode(descriptor.as_slice())
            .unwrap()
            .get_message_by_name("google.protobuf.Empty")
            .unwrap(),
        pool,
    };
    inputs.verify();
    #[cfg(feature = "measure-alloc")]
    alloc_counts::measure(&inputs);
    #[cfg(not(feature = "measure-alloc"))]
    if args[2] != "verify" {
        let native = match args[2].as_str() {
            "native" => true,
            "peer" => false,
            other => panic!("{other}"),
        };
        let rotation: usize = args[3].parse().unwrap();
        for position in 0..CASES.len() {
            let index = (position + rotation) % CASES.len();
            let iterations = 80_000;
            inputs.batch(index, native, iterations / 10);
            let wall = std::time::Instant::now();
            let cpu = cpu_ns();
            inputs.batch(index, native, iterations);
            let elapsed = cpu_ns() - cpu;
            println!(
                "{position},{},{iterations},{elapsed},{}",
                CASES[index],
                wall.elapsed().as_nanos()
            );
        }
    }
}
