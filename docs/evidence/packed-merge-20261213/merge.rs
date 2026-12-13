// Measure the public Packed API over one, two, three and eight occurrences.
// The input owner lives outside the timed region. Each wire append clones it.
use pbrs::rt::{PackedCodec, PackedI64, VarintI64, Wire};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let n = args[3].parse::<usize>().unwrap();
    let iters = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|arg| arg == "tails");
    let wire = Wire::from_slice(&[7, 0x80, 1]);
    let expected: Vec<_> = (0..n).flat_map(|_| [7i64, 128]).collect();
    let mut encoded = Vec::new();
    VarintI64::encode(&expected, &mut encoded);
    let measure_field = |reserved: bool, append: fn(&mut PackedI64, &Wire)| {
        let make = || {
            let mut field = PackedI64::new();
            if reserved {
                field.reserve(16);
            }
            for _ in 0..n {
                append(&mut field, black_box(&wire));
            }
            field
        };
        let field = make();
        assert!(field.iter().copied().eq(expected.iter().copied()));
        assert_eq!(field.packed_bytes(), Some(encoded.as_slice()));
        run(iters, tails, || make().iter().copied().sum());
    };
    let reserved = args[2] == "reserved";
    assert!(reserved || args[2] == "fresh");
    match args[1].as_str() {
        "wire" => measure_field(reserved, |field, w| field.append_wire(w.clone()).unwrap()),
        "slice" => measure_field(reserved, |field, w| field.append_bytes(w.as_slice()).unwrap()),
        _ => panic!("expected wire or slice"),
    }
}
