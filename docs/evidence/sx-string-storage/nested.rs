// Reuse the generated SX parent and branch messages.
fn main() {
    for len in [23, 25, 27] {
        for label in [25, 30, 80] {
            for n in [1, 2, 4, 8] {
                let branch = peer::Branch {
                    id: 7,
                    label: "l".repeat(label),
                    leaf: Some(peer::Leaf {
                        x: 1_000_000,
                        y: -1_000_000,
                        on: true,
                    }),
                };
                let input = peer::Nested {
                    name: "n".repeat(len),
                    children: vec![branch; n],
                    ..Default::default()
                }
                .encode_to_vec();
                let (a, b) = check::<native::Nested, peer::Nested>(&input);
                assert_eq!(a.children().len(), n);
                assert_eq!(b.children.len(), n);
                let owner = pbrs::rt::Bytes::copy_from_slice(&input);
                let shared = owner.clone();
                assert_eq!(a, native::Nested::parse_bytes(shared.clone()).unwrap());
                print!("{len} {label} {n} {} ", input.len());
                sample(
                    4,
                    64,
                    || (),
                    |_| {
                        black_box(native::Nested::parse(black_box(input.as_slice())).unwrap());
                    },
                );
                print!("{len} {label} {n} {} ", input.len());
                sample(
                    4,
                    64,
                    || (),
                    |_| {
                        black_box(native::Nested::parse_bytes(black_box(&shared).clone()).unwrap());
                    },
                );
            }
        }
    }
}
