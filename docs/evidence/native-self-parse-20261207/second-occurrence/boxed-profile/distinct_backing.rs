use pbrs::rt::Wire;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod deferred {
    include!("../../inputs/base/codec_cases.rs");
}
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod eager {
    include!("../../inputs/boxed/codec_cases.rs");
}
fn main() {
    let transient = [18, 2, 8, 4];
    let retained = [18, 2, 8, 9];
    let mut default = deferred::Node::new();
    let mut selected = eager::Node::new();
    default
        .merge_inner(
            &transient,
            &mut Some(Wire::from_slice(&retained)),
            &mut 0,
            0,
            true,
            None,
        )
        .unwrap();
    selected
        .merge_inner(
            &transient,
            &mut Some(Wire::from_slice(&retained)),
            &mut 0,
            0,
            true,
            None,
        )
        .unwrap();
    assert_eq!((default.child().n(), selected.child().n()), (9, 4));
    println!(
        "With deliberately distinct transient/retained bytes, default reads child=9 and boxed reads child=4"
    );
}
