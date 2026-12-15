// One fresh process per library and schema. Read the source bytes before metering.
use pbrs::{DescriptorPool, MessageDescriptor};
use prost_reflect::DescriptorPool as Peer;
use std::{env, fs, sync::Arc};
#[path = "../src/meter.rs"]
mod meter;

fn measure<T>(load: impl Fn() -> T, inspect: impl FnOnce(&T)) {
    one("pool", &load, inspect);
    one("repeat", load, |_| {});
}

fn one<T>(phase: &str, load: impl FnOnce() -> T, inspect: impl FnOnce(&T)) {
    let mut pool = None;
    let (calls, bytes, freed) = meter::batch(|| pool = Some(load()));
    inspect(pool.as_ref().unwrap());
    let (extra, requested, returned) = meter::batch(|| drop(pool));
    assert_eq!((extra, requested), (0, 0));
    let held = bytes - freed;
    println!("{phase} {calls} {bytes} {held} {}", held - returned);
}

fn fields(name: &str, numbers: impl Iterator<Item = u32>, extensions: impl Iterator<Item = u32>) {
    let mut regular: Vec<_> = numbers.collect();
    let mut extra: Vec<_> = extensions.collect();
    regular.sort_unstable();
    extra.sort_unstable();
    println!("type {name} {regular:?} {extra:?}");
}

fn inventory(desc: &MessageDescriptor) {
    let values = || desc.fields.values();
    fields(
        &desc.full_name,
        values().filter(|f| f.extendee.is_none()).map(|f| f.number),
        values().filter(|f| f.extendee.is_some()).map(|f| f.number),
    );
}

fn main() {
    let data = fs::read(env::args().nth(2).unwrap()).unwrap();
    let native = || DescriptorPool::from_file_descriptor_set(&data).unwrap();
    match env::args().nth(1).unwrap().as_str() {
        "file" => measure(native, |pool| {
            let mut sibling = None;
            let cost = meter::batch(|| sibling = Some(native()));
            assert_eq!(cost, (0, 0, 0));
            let sibling = sibling.unwrap();
            for name in pool.collect_names() {
                let desc = pool.get_message(&name).unwrap();
                assert!(Arc::ptr_eq(&desc, &sibling.get_message(&name).unwrap()));
                for number in pool.extension_numbers_of(&name) {
                    let ext = desc.field(number).unwrap().extension_name.as_ref().unwrap();
                    let (owner, field) = pool.get_extension(ext).unwrap();
                    assert!(Arc::ptr_eq(&owner, &desc));
                    assert_eq!(field.number, number);
                }
                inventory(&desc);
            }
        }),
        "peer" => measure(
            || Peer::decode(data.as_slice()).unwrap(),
            |pool| {
                for desc in pool.all_messages() {
                    fields(
                        desc.full_name(),
                        desc.fields().map(|f| f.number()),
                        desc.extensions().map(|f| f.number()),
                    );
                }
            },
        ),
        "register" => {
            // Register owned copies of the roots. Child links still borrow the original graph.
            let pool = native();
            let descriptors: Vec<_> = pool
                .collect_names()
                .iter()
                .map(|n| pool.get_message(n).unwrap())
                .collect();
            measure(
                || {
                    let mut private = DescriptorPool::new();
                    for d in &descriptors {
                        private.register_message((**d).clone());
                    }
                    private
                },
                |copy| {
                    for d in &descriptors {
                        let clone = copy.get_message(&d.full_name).unwrap();
                        assert!(!Arc::ptr_eq(d, &clone));
                        inventory(&clone);
                    }
                },
            );
        }
        _ => panic!("unknown pool"),
    }
}
