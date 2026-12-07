use pbrs::rt::Wire;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod generated {
    include!("../src/codec_cases.rs");
}

fn main() {
    let transient = [0x12, 2, 0x08, 7];
    let retained = [0x12, 2, 0x12, 1];
    let mut message = generated::Node::new();
    let mut position = 0;
    let mut backing = Some(Wire::from_slice(&retained));
    let rejects_retained = message
        .merge_inner(&transient, &mut backing, &mut position, 0, true, None)
        .is_err();

    let mut message = generated::Node::new();
    let mut position = 0;
    let mut backing = None;
    assert!(
        message
            .merge_inner(&retained, &mut backing, &mut position, 0, true, None)
            .is_err()
    );
    let retains_failed_input = backing.as_ref().is_some_and(|wire| wire.as_slice() == retained);

    let variant = std::env::args().nth(1).expect("expected a variant name");
    let expected = match variant.as_str() {
        "transient" => false,
        "base" | "reuse" | "final" => true,
        _ => panic!("unrecognized variant"),
    };
    assert_eq!(rejects_retained, expected);
    assert_eq!(retains_failed_input, expected);
    println!("{variant}: rejects retained malformed child={rejects_retained}, retains failed input={retains_failed_input}");
}
