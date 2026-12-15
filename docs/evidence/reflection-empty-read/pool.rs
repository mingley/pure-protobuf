// Compare registration and lazy table initialization at several pool sizes.
use pbrs::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, FieldType, MessageDescriptor,
    Presence,
};
use std::sync::Arc;
#[path = "../src/meter.rs"]
mod meter;

fn main() {
    for width in [0, 9] {
        for count in [1, 8, 64, 1024] {
            let mut sample = None;
            let (registrations, requested, released) = meter::batch(|| {
                let mut pool = DescriptorPool::new();
                for i in 0..count {
                    let mut b = MessageDescriptor::builder(format!("study.M{i}"));
                    for j in 1..=width {
                        b = b.field(FieldDescriptor::new(
                            format!("f{j}"),
                            j,
                            FieldType::Int32,
                            Cardinality::Optional,
                            Presence::Explicit,
                        ));
                    }
                    pool.register_message(b.build());
                }
                sample = Some(Arc::new(pool));
            });
            let pool = sample.unwrap();
            let mut retained = requested - released;
            println!("{width},{count},register,{registrations},{requested},{retained}");
            // Read a nonempty input to initialize the table even for an empty schema.
            for (phase, range) in [("first", 0..1), ("rest", 1..count), ("warm", 0..count)] {
                let descriptors: Vec<_> = range
                    .map(|i| pool.get_message(&format!("study.M{i}")).unwrap())
                    .collect();
                let (calls, bytes, freed) = meter::batch(|| {
                    for desc in &descriptors {
                        let msg = DynamicMessage::parse_with_pool(
                            desc.clone(),
                            Some(pool.clone()),
                            &[8, 1],
                        )
                        .unwrap();
                        assert_eq!(msg.has(1), width > 0);
                    }
                });
                retained += bytes;
                retained -= freed;
                println!("{width},{count},{phase},{calls},{bytes},{retained}");
            }
            assert_eq!(meter::batch(|| drop(pool)), (0, 0, retained));
        }
    }
}
