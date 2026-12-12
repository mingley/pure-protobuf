// Direct runtime API. The generated parser instead supplies a Wire window.
use pbrs::rt::{FixedU32, Packed, PackedCodec, VarintU32, Wire};
use std::hint::black_box;
use std::time::Instant;

fn run<C: PackedCodec<Elem = u32>>(wire: bool, n: usize, segments: usize, updates: usize) {
    let mut input = Vec::new();
    let values: Vec<_> = (0..n).map(|i| (i % 512) as u32).collect();
    C::encode(&values, &mut input);
    let window = Wire::from_slice(&input);
    let build = || {
        let mut field = Packed::<C>::new();
        for _ in 0..segments {
            if wire {
                field.append_wire(black_box(&window).clone()).unwrap();
            } else {
                field.append_bytes(black_box(&input)).unwrap();
            }
        }
        field
    };
    {
        let field = build();
        assert_eq!(field.packed_bytes().unwrap(), input.repeat(segments));
        assert!(
            field
                .iter()
                .copied()
                .eq(values.iter().copied().cycle().take(n * segments))
        );
    }
    let (c0, b0, l0, _) = snapshot();
    reset_peak();
    let cpu = cpu_ns();
    let start = Instant::now();
    for _ in 0..updates {
        drop(black_box(build()));
    }
    let elapsed = start.elapsed().as_nanos();
    let used = cpu_ns() - cpu;
    let (calls, bytes, live, peak) = snapshot();
    assert_eq!(live, l0);
    println!(
        "{used},{elapsed},{},{},{}",
        calls - c0,
        bytes - b0,
        peak - l0
    );
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [codec, source, n, segments, updates] = args.as_slice() else {
        panic!("expected codec source words segments updates")
    };
    let wire = source == "wire";
    assert!(wire || source == "slice");
    let (n, segments, updates) = (
        n.parse().unwrap(),
        segments.parse().unwrap(),
        updates.parse().unwrap(),
    );
    assert!(n > 0 && segments > 0 && updates > 0);
    match codec.as_str() {
        "fixed" => run::<FixedU32>(wire, n, segments, updates),
        "varint" => run::<VarintU32>(wire, n, segments, updates),
        _ => panic!("unknown codec"),
    }
}
