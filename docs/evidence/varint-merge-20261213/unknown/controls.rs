// Compare preservation within pbrs. Prost does not retain these unknown fields.
// Start a fresh destination each time to bound the list of captured values.
fn control(args: &[String]) {
    assert_eq!(args[1], "pbrs");
    let kind = args[2].trim_end_matches(|c: char| c.is_ascii_digit());
    let (input, kept, reject): (&[u8], &[u8], bool) = match kind {
        "empty" => (&[], &[], false),
        "one" => (&[8, 7], &[8, 7], false),
        "unknown" => (&[16, 7], &[16, 7], false),
        "wrong" => (&[10, 2, 8, 7], &[10, 2, 8, 7], false),
        "group" => (&[19, 8, 5, 20], &[19, 8, 5, 20], false),
        // Duplicate field 2 surrounds a known field. A complete field 1 with
        // the wrong wire type is an unknown and follows the earlier unknowns.
        "mixed" => (
            &[16, 1, 8, 5, 16, 2, 13, 1, 2, 3, 4],
            &[8, 5, 16, 1, 16, 2, 13, 1, 2, 3, 4],
            false,
        ),
        "truncated" => (&[8, 5, 16, 2, 10, 2, 1], &[8, 5, 16, 2], true),
        "mismatch" => (&[8, 5, 19, 8, 2, 28], &[8, 5], true),
        _ => panic!("unknown control"),
    };
    let mut dst = p::Id::new();
    let _ = dst.serialized_len();
    assert_eq!(dst.merge_from_bytes(input).is_err(), reject);
    assert_eq!(dst.serialized_len(), kept.len());
    assert_eq!(dst.serialize().unwrap(), kept);

    let n = args[4].parse().unwrap();
    let tails = args.get(5).is_some_and(|a| a == "tails");
    sample(n, tails, || {
        let mut dst = p::Id::new();
        assert_eq!(dst.merge_from_bytes(black_box(input)).is_err(), reject);
        black_box(&dst);
    });
}
