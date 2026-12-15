// Attribute held bytes to existing public maps without assuming a B-tree node size.
use pbrs::{Cardinality, DescriptorPool, FieldDescriptor, FieldType, MessageDescriptor, Presence};
use prost_reflect::DescriptorPool as Peer;
use std::{env, fs, sync::Arc};
#[path = "../src/meter.rs"]
mod meter;

fn descriptor(i: usize, count: u32) -> MessageDescriptor {
    let mut builder = MessageDescriptor::builder(format!("study.T{i}"));
    for id in 1..=count {
        builder = builder.field(FieldDescriptor::new(
            if id == 1 {
                "ids".to_owned()
            } else {
                format!("f{id}")
            },
            id,
            FieldType::Int32,
            Cardinality::Repeated,
            Presence::Explicit,
        ));
    }
    builder.build()
}

fn freed<T>(value: T) -> u64 {
    let (calls, bytes, released) = meter::batch(|| drop(value));
    assert_eq!((calls, bytes), (0, 0));
    released
}

fn held<T>(create: impl FnOnce() -> T) -> (T, u64) {
    let mut result = None;
    let (_, used, returned) = meter::batch(|| result = Some(create()));
    (result.unwrap(), used - returned)
}

fn main() {
    let mode = env::args().nth(1).unwrap();
    let width: u32 = env::args().nth(2).unwrap().parse().unwrap();
    if mode == "maps" {
        let (mut desc, total) = held(|| descriptor(0, width));
        let numbers = freed(std::mem::take(&mut desc.fields));
        let names = freed(std::mem::take(&mut desc.fields_by_name));
        let json = freed(std::mem::take(&mut desc.fields_by_json_name));
        let other = freed(desc);
        assert_eq!(total, numbers + names + json + other);
        println!("{mode},{width},{total},{numbers},{names},{json},{other}");
        return;
    }
    let bytes = fs::read(if width == 0 {
        "zero.fds"
    } else {
        "pool4096.fds"
    })
    .unwrap();
    match mode.as_str() {
        "register" => {
            let (pool, total) = held(|| {
                let mut pool = DescriptorPool::new();
                for i in 0..4096 {
                    pool.register_message(descriptor(i, width));
                }
                Arc::new(pool)
            });
            assert_eq!(freed(pool), total);
            println!("{mode},{width},{total}");
        }
        "file" => {
            let (pool, total) =
                held(|| Arc::new(DescriptorPool::from_file_descriptor_set(&bytes).unwrap()));
            assert_eq!(pool.collect_names().len(), 4096);
            assert_eq!(
                pool.get_message("study.T0").unwrap().fields.len(),
                width as usize
            );
            println!("{mode},{width},{total}");
        }
        "peer" => {
            let (pool, total) = held(|| Peer::decode(bytes.as_slice()).unwrap());
            assert_eq!(pool.all_messages().count(), 4096);
            assert_eq!(
                pool.get_message_by_name("study.T0")
                    .unwrap()
                    .fields()
                    .count(),
                width as usize
            );
            println!("{mode},{width},{total}");
        }
        _ => panic!("unknown control"),
    }
}
