use pbrs::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, FieldType, MessageDescriptor,
    Presence, Serialize, Value, table,
};
use prost::Message;
use prost_reflect::{
    DescriptorPool as PeerPool, DynamicMessage as Peer, FieldDescriptor as PeerField,
    MessageDescriptor as PeerDesc, Value as PeerValue,
};
use std::{hint::black_box, sync::Arc};

const PERSON: &[u8] = b"\x08\x07\x12\x03old\x1a\0\xa0\x06\x29";
const EDITED: &[u8] = b"\x08\x07\x12\x03Ada\x1a\0\xa0\x06\x29";
const MODES: [&str; 4] = ["descriptor", "pool", "foreign", "peer"];

#[derive(Clone, Copy)]
enum Operation {
    Parse,
    Name,
    Edit,
}

struct Case {
    label: &'static str,
    desc: Arc<MessageDescriptor>,
    pool: Arc<DescriptorPool>,
    foreign: Arc<DescriptorPool>,
    peer: PeerDesc,
    peer_name: Option<PeerField>,
    wire: Vec<u8>,
    op: Operation,
}

impl Case {
    fn parse(&self, mode: &str, wire: &[u8]) -> DynamicMessage {
        match mode {
            "descriptor" => DynamicMessage::parse_with(self.desc.clone(), wire),
            "pool" => {
                DynamicMessage::parse_with_pool(self.desc.clone(), Some(self.pool.clone()), wire)
            }
            "foreign" => {
                DynamicMessage::parse_with_pool(self.desc.clone(), Some(self.foreign.clone()), wire)
            }
            _ => unreachable!(),
        }
        .unwrap()
    }
    #[inline(never)]
    fn batch(&self, mode: &str, iterations: usize) {
        if mode == "peer" {
            for _ in 0..iterations {
                let mut m =
                    Peer::decode(self.peer.clone(), black_box(self.wire.as_slice())).unwrap();
                match self.op {
                    Operation::Parse => {
                        black_box(m);
                    }
                    Operation::Name => {
                        black_box(
                            m.get_field(self.peer_name.as_ref().unwrap())
                                .as_ref()
                                .as_str()
                                .unwrap()
                                .len(),
                        );
                    }
                    Operation::Edit => {
                        m.set_field(
                            self.peer_name.as_ref().unwrap(),
                            PeerValue::String(black_box("Ada").into()),
                        );
                        black_box(m.encode_to_vec());
                    }
                }
            }
        } else {
            for _ in 0..iterations {
                let mut m = self.parse(mode, black_box(&self.wire));
                match self.op {
                    Operation::Parse => {
                        black_box(m);
                    }
                    Operation::Name => {
                        let Some(Value::String(name)) = m.get_singular(2) else {
                            unreachable!()
                        };
                        black_box(name.as_bytes().len());
                    }
                    Operation::Edit => {
                        m.set(2, Value::String(black_box("Ada").into()));
                        black_box(m.serialize().unwrap());
                    }
                }
            }
        }
    }

    fn verify(&self) {
        let peer = Peer::decode(self.peer.clone(), self.wire.as_slice()).unwrap();
        for mode in ["descriptor", "pool", "foreign"] {
            let mut m = self.parse(mode, &self.wire);
            assert!(Arc::ptr_eq(m.descriptor(), &self.desc));
            match mode {
                "pool" => assert!(Arc::ptr_eq(m.pool().unwrap(), &self.pool)),
                "foreign" => assert!(Arc::ptr_eq(m.pool().unwrap(), &self.foreign)),
                _ => assert!(m.pool().is_none()),
            }
            let output = m.serialize().unwrap();
            assert_eq!(
                Peer::decode(self.peer.clone(), output.as_slice()).unwrap(),
                peer
            );
            assert_eq!(self.parse(mode, &peer.encode_to_vec()), m);
            let split = table::parse_dynamic_table_with(
                self.desc.clone(),
                m.pool().cloned(),
                &self.wire,
                0,
                true,
            )
            .unwrap();
            assert!(split.msg.unknown_fields().fields.is_empty());
            assert_eq!(&split.unknown, m.unknown_fields());
            let mut joined = split.msg.serialize().unwrap();
            split.unknown.encode(&mut joined);
            assert_eq!(joined, output);
            if matches!(self.op, Operation::Name | Operation::Edit) {
                assert_eq!(m.get_singular(2), Some(&Value::String("old".into())));
                assert!(m.has(3));
                assert_eq!(output, PERSON);
                assert_eq!(m.unknown_fields().fields.as_slice().len(), 1);
                m.set(2, Value::String("Ada".into()));
                let mut changed = peer.clone();
                changed.set_field(
                    self.peer_name.as_ref().unwrap(),
                    PeerValue::String("Ada".into()),
                );
                assert_eq!(m.serialize().unwrap(), EDITED);
                assert_eq!(changed.encode_to_vec(), EDITED);
            }
        }
    }
}

fn shape() -> MessageDescriptor {
    MessageDescriptor::builder("replace.Scalar")
        .field(FieldDescriptor::new(
            "value",
            1,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .build()
}

fn cases(bytes: &[u8]) -> Vec<Case> {
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(bytes).unwrap());
    let foreign = Arc::new(DescriptorPool::new());
    let peer = PeerPool::decode(bytes).unwrap();
    let sparse = [
        0x88, 0x01, 2, 0xc2, 0x02, 3, b'o', b'l', b'd', 0x80, 0x20, 9, 0xb8, 0x06, 11, 0x82, 0x80,
        0x02, 2, 3, 1, 0x80, 0x01, 5,
    ];
    let mut nested = vec![8, 3, 0x42, sparse.len() as u8];
    nested.extend_from_slice(&sparse);
    let make = |label, ty, wire: &[u8], op| {
        let desc = pool.get_message(ty).unwrap();
        let other = peer.get_message_by_name(ty).unwrap();
        Case {
            label,
            desc,
            pool: pool.clone(),
            foreign: foreign.clone(),
            peer_name: other.get_field_by_name("name"),
            peer: other,
            wire: wire.to_vec(),
            op,
        }
    };
    let mut retired = make("retired-person", "example.Person", PERSON, Operation::Name);
    let mut updated = Arc::new(DescriptorPool::new());
    retired.desc = Arc::get_mut(&mut updated)
        .unwrap()
        .register_message((*retired.desc).clone());
    drop(
        DynamicMessage::parse_with_pool(retired.desc.clone(), Some(updated.clone()), PERSON)
            .unwrap(),
    );
    drop(
        Arc::get_mut(&mut updated)
            .unwrap()
            .register_message(MessageDescriptor::builder("example.Person").build()),
    );
    retired.pool = updated;
    let list = vec![
        make("empty", "google.protobuf.Empty", &[], Operation::Parse),
        make(
            "empty-unknown",
            "google.protobuf.Empty",
            &[0x98, 6, 5],
            Operation::Parse,
        ),
        make("person-read", "example.Person", PERSON, Operation::Name),
        make("person-edit", "example.Person", PERSON, Operation::Edit),
        make(
            "dense",
            "fieldcheck.Dense",
            &[8, 4, 16, 5, 24, 6, 32, 7],
            Operation::Parse,
        ),
        make(
            "sparse-oneof-extension",
            "fieldcheck.Sparse",
            &sparse,
            Operation::Parse,
        ),
        make("nested-sparse", "fieldcheck.Gap", &nested, Operation::Parse),
        retired,
    ];
    for case in &list {
        case.verify();
    }
    let sparse_message = list[5].parse("pool", &sparse);
    assert!(!sparse_message.has(40));
    assert_eq!(sparse_message.get_singular(512), Some(&Value::Int32(9)));
    assert_eq!(sparse_message.get_extension(103), Some(&Value::Uint32(11)));
    assert_eq!(sparse_message.unknown_fields().fields.as_slice().len(), 1);
    let peer_extension = peer.get_extension_by_name("fieldcheck.extra").unwrap();
    assert_eq!(
        Peer::decode(list[5].peer.clone(), sparse.as_slice())
            .unwrap()
            .get_extension(&peer_extension)
            .as_ref(),
        &PeerValue::U32(11)
    );
    let required = pool.get_message("fieldcheck.Required").unwrap();
    for owner in [None, Some(pool.clone()), Some(foreign)] {
        assert!(DynamicMessage::parse_with_pool(required.clone(), owner.clone(), &[]).is_err());
        assert!(
            table::parse_dynamic_table_with(required.clone(), owner.clone(), &[], 0, false).is_ok()
        );
        assert!(
            table::parse_dynamic_table_with(
                required.clone(),
                owner.clone(),
                &[8, 1],
                table::RECURSION_LIMIT,
                true
            )
            .is_ok()
        );
        assert!(
            table::parse_dynamic_table_with(
                required.clone(),
                owner,
                &[8, 1],
                table::RECURSION_LIMIT + 1,
                true
            )
            .is_err()
        );
    }
    list
}

#[cfg(feature = "measure-alloc")]
#[path = "support/meter.rs"]
mod meter;

#[cfg(feature = "measure-alloc")]
fn allocation_run(cases: &[Case]) {
    println!("stage,route,iterations,requests,requested_bytes,returned_bytes");
    for size in [256, 512] {
        for case in cases {
            for mode in MODES {
                case.batch(mode, 32);
                let (requests, bytes, returned) = meter::batch(|| case.batch(mode, size));
                println!("{},{mode},{size},{requests},{bytes},{returned}", case.label);
            }
        }
    }
    for case in cases
        .iter()
        .filter(|x| matches!(x.label, "empty" | "dense" | "person-read"))
    {
        let mut local = DescriptorPool::new();
        let desc = local.register_message((*case.desc).clone());
        let local = Arc::new(local);
        for round in ["first-table", "warm-table"] {
            let (requests, bytes, returned) = meter::batch(|| {
                drop(
                    DynamicMessage::parse_with_pool(desc.clone(), Some(local.clone()), &case.wire)
                        .unwrap(),
                );
            });
            println!("{},{round},1,{requests},{bytes},{returned}", case.label);
        }
    }
    for count in [1, 16, 256, 1024] {
        let mut pool = Arc::new(DescriptorPool::new());
        let mut replace = || {
            let d = Arc::get_mut(&mut pool).unwrap().register_message(shape());
            drop(DynamicMessage::parse_with_pool(d, Some(pool.clone()), &[8, 1]).unwrap());
        };
        replace();
        let (requests, bytes, returned) = meter::batch(|| {
            for _ in 0..count {
                replace();
            }
        });
        println!("replacement,post-warm,{count},{requests},{bytes},{returned}");
        let (_, bytes, returned) = meter::batch(|| drop(pool));
        println!("replacement,drop-pool,{count},0,{bytes},{returned}");
    }
}

#[cfg(not(feature = "measure-alloc"))]
fn clock() -> u64 {
    #[repr(C)]
    struct Time {
        sec: std::ffi::c_long,
        nsec: std::ffi::c_long,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: std::ffi::c_int, t: *mut Time) -> std::ffi::c_int;
    }
    let mut t = Time { sec: 0, nsec: 0 };
    assert_eq!(unsafe { clock_gettime(2, &mut t) }, 0);
    t.sec as u64 * 1_000_000_000 + t.nsec as u64
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).unwrap();
    let cases = cases(&bytes);
    #[cfg(feature = "measure-alloc")]
    allocation_run(&cases);
    #[cfg(not(feature = "measure-alloc"))]
    if args[2] != "verify" {
        let mode = &args[2];
        assert!(MODES.contains(&mode.as_str()));
        let rotation: usize = args[3].parse().unwrap();
        let iterations = 16_000;
        for i in 0..cases.len() {
            let case = &cases[(i + rotation) % cases.len()];
            case.batch(mode, iterations / 10);
            let wall = std::time::Instant::now();
            let cpu = clock();
            case.batch(mode, iterations);
            let elapsed = clock() - cpu;
            println!(
                "{i},{},{iterations},{elapsed},{}",
                case.label,
                wall.elapsed().as_nanos()
            );
        }
    }
}
