// Pbrs setup controls. Each fresh pool belongs to exactly one measured read.
use pbrs::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, FieldType, MessageDescriptor,
    Presence, Value,
};
use std::{hint::black_box, sync::Arc};
#[cfg(feature = "measure-alloc")]
#[path = "../src/meter.rs"]
mod meter;

fn schema(name: &str, n: u32) -> MessageDescriptor {
    let mut desc = MessageDescriptor::builder(name);
    for number in 1..=n {
        desc = desc.field(FieldDescriptor::new(
            format!("v{number}"),
            number,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Explicit,
        ));
    }
    desc.build()
}

fn main() {
    for size in [1, 9, 16, 17, 24, 32, 256, 1024] {
        let template = schema("study.Optional", size);
        let registered = || {
            let mut pool = DescriptorPool::new();
            let desc = pool.register_message(template.clone());
            (desc, Some(Arc::new(pool)))
        };
        let mut shared = DescriptorPool::new();
        let first = shared.register_message(template.clone());
        let second = shared.register_message(schema("study.Second", size));
        let shared = Some(Arc::new(shared));
        let warm = (first, shared.clone());
        let next = (second, shared);
        let hand = Arc::new(template.clone());
        let parse = |(desc, pool): &(Arc<MessageDescriptor>, Option<Arc<DescriptorPool>>),
                     data: &[u8]| {
            match pool {
                None => DynamicMessage::parse_with(desc.clone(), black_box(data)),
                Some(_) => {
                    DynamicMessage::parse_with_pool(desc.clone(), pool.clone(), black_box(data))
                }
            }
            .unwrap()
        };
        assert_eq!(
            parse(&warm, &[8, 1]).get_singular(1),
            Some(&Value::Int32(1))
        );
        assert_eq!(
            parse(&next, &[8, 1]).get_singular(1),
            Some(&Value::Int32(1))
        );
        for mode in ["warm", "second", "fresh", "standalone", "foreign"] {
            let input = match mode {
                "warm" => warm.clone(),
                "second" => next.clone(),
                "foreign" => (hand.clone(), warm.1.clone()),
                _ => (hand.clone(), None),
            };
            let count = match mode {
                "warm" | "second" => 50000,
                "fresh" => (2048 / size).clamp(8, 256),
                _ => (64000 / size).clamp(64, 4000),
            };
            for wire in [&[][..], &[8, 1][..]] {
                let label = if wire.is_empty() { "empty" } else { "scalar" };
                let fresh: Vec<_> = if mode == "fresh" {
                    (0..count).map(|_| registered()).collect()
                } else {
                    Vec::new()
                };
                // Validate a separate read so the first measured pool stays cold.
                let check = if mode == "fresh" {
                    registered()
                } else {
                    input.clone()
                };
                let msg = parse(&check, wire);
                assert_eq!(
                    msg.get_singular(1),
                    (!wire.is_empty()).then_some(&Value::Int32(1))
                );
                drop(msg);
                let run = || {
                    for i in 0..count {
                        let pair = if fresh.is_empty() {
                            &input
                        } else {
                            &fresh[i as usize]
                        };
                        drop(black_box(parse(pair, wire)));
                    }
                };
                #[cfg(feature = "measure-alloc")]
                {
                    let (calls, requested, returned) = meter::batch(run);
                    let n = u64::from(count);
                    assert_eq!((calls % n, requested % n, returned % n), (0, 0, 0));
                    println!(
                        "{mode},{size},{label},{count},{},{},{}",
                        calls / n,
                        requested / n,
                        (requested - returned) / n
                    );
                }
                #[cfg(not(feature = "measure-alloc"))]
                {
                    let start = clock();
                    run();
                    let ns = clock() - start;
                    println!("{mode},{size},{label},{count},{ns}");
                }
            }
        }
    }
}
