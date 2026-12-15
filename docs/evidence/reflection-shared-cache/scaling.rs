// Each pool holds distinct descriptors with the same single repeated field.
// build.sh appends the process CPU clock from the shared consumer.
use pbrs::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, FieldType, MessageDescriptor,
    Presence, Value,
};
use std::{hint::black_box, sync::Arc, time::Instant};

fn main() {
    for width in [2usize, 8, 64, 256, 1024, 4096] {
        let mut pool = DescriptorPool::new();
        let types: Vec<_> = (0..width)
            .map(|i| {
                let field = FieldDescriptor::new(
                    "ids",
                    1,
                    FieldType::Int32,
                    Cardinality::Repeated,
                    Presence::Explicit,
                );
                pool.register_message(
                    MessageDescriptor::builder(format!("study.T{i}"))
                        .field(field)
                        .build(),
                )
            })
            .collect();
        let pool = Arc::new(pool);
        let read = |i: usize| {
            DynamicMessage::parse_with_pool(
                types[i].clone(),
                Some(pool.clone()),
                black_box(&[10, 1, 1]),
            )
            .unwrap()
        };
        let visit = |order: &[usize], count: usize| {
            let start = clock();
            for i in 0..count {
                drop(black_box(read(order[i & (width - 1)])));
            }
            clock() - start
        };
        let ordered: Vec<_> = (0..width).collect();
        let spread: Vec<_> = (0..width)
            .map(|i| i.reverse_bits() >> (usize::BITS - width.trailing_zeros()))
            .collect();
        let cold = visit(&ordered, width);
        for &i in &spread {
            assert_eq!(read(i).get_repeated(1).unwrap(), &[Value::Int32(1)]);
        }
        let warm = visit(&ordered, 65536);
        let scattered = visit(&spread, 65536);
        let mut samples = Vec::with_capacity(8192);
        for &index in spread.iter().cycle().take(8192) {
            let start = Instant::now();
            drop(black_box(read(index)));
            samples.push(start.elapsed().as_nanos());
        }
        samples.sort_unstable();
        let percentile = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1];
        println!(
            "{width} {cold} {warm} {scattered} {} {}",
            percentile(50),
            percentile(99)
        );
    }
}
