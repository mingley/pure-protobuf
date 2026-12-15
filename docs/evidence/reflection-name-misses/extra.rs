// Extend the existing collision fixture without changing the 49 reference cases.
fn qualified(add: &mut impl FnMut(&'static str, usize, Key)) {
    for (case, key) in [
        ("upper", "READ_2"),
        ("qualified-upper", "[SAMPLE.READ_3]"),
        ("short", "other.read_3"),
        ("upper-short", "other.READ_3"),
        ("upper-prefix", "OTHER.read_3"),
        ("missing-upper", "NOT_PRESENT"),
        ("missing-qualified", "[other.unknown]"),
        ("missing-qualified-upper", "OTHER.UNKNOWN"),
        ("missing-utf8", "éclair"),
        ("missing-empty", ""),
    ] {
        add(case, 0, Key::Name(key.to_owned()));
    }
}
