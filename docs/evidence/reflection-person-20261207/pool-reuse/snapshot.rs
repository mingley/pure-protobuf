use pbrs::{DescriptorPool, DynamicMessage, MessageDescriptor, Serialize, Value};
use std::sync::Arc;

#[path = "support/meter.rs"]
mod meter;

fn main() {
    let fds = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let schema = DescriptorPool::from_file_descriptor_set(&fds).unwrap();
    let mut original = DescriptorPool::new();
    let person =
        original.register_message((*schema.get_message("example.Person").unwrap()).clone());
    let original = Arc::new(original);
    let wire = b"\x08\x07\x12\x03old\x1a\0\xa0\x06\x29";
    drop(DynamicMessage::parse_with_pool(person.clone(), Some(original.clone()), wire).unwrap());

    let mut updated = original.as_ref().clone();
    let fresh = updated.register_message(MessageDescriptor::builder("example.Person").build());
    let updated = Arc::new(updated);
    let as_new = DynamicMessage::parse_with_pool(fresh, Some(updated.clone()), wire).unwrap();
    assert_eq!(as_new.unknown_fields().fields.as_slice().len(), 4);
    assert!(as_new.get_singular(2).is_none());

    println!("stage,route,iterations,requests,requested_bytes,returned_bytes");
    for (route, pool) in [("original-snapshot", &original), ("updated-copy", &updated)] {
        let run =
            || DynamicMessage::parse_with_pool(person.clone(), Some(pool.clone()), wire).unwrap();
        let check = run();
        assert_eq!(check.get_singular(2), Some(&Value::String("old".into())));
        assert_eq!(check.serialize().unwrap(), wire);
        for count in [256, 512] {
            let (requests, bytes, returned) = meter::batch(|| {
                for _ in 0..count {
                    std::hint::black_box(run());
                }
            });
            println!("old-owner,{route},{count},{requests},{bytes},{returned}");
        }
    }
}
