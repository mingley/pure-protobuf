use protobuf::{ClearAndParse, Parse, Serialize};
#[allow(nonstandard_style, unused)]
mod generated {
    include!("packed.u.pb.rs");
}
use generated::*;

fn main() {
    // Canonical and long tags, empty strings and bytes, wrong wire, packed ints.
    let wire = [
        10, 1, 65, 10, 0, 138, 0, 1, 66, 8, 4, 10, 1, 67, 26, 2, 4, 3, 18, 1, 255, 18, 0, 24, 1,
        122, 0, 122, 1, 66, 130, 1, 1, 67, 130, 1, 0, 138, 2, 0, 10, 1, 68,
    ];
    let expected = [
        10, 1, 65, 10, 0, 10, 1, 66, 10, 1, 67, 10, 1, 68, 18, 1, 255, 18, 0, 26, 3, 4, 3, 1, 122,
        0, 122, 1, 66, 130, 1, 1, 67, 130, 1, 0, 138, 2, 0, 8, 4,
    ];
    let t = Tags::parse(&wire).unwrap();
    assert_eq!(t.strings().len(), 5);
    assert_eq!(t.values().len(), 2);
    assert_eq!(t.numbers().len(), 3);
    assert_eq!(t.narrow().len(), 2);
    assert_eq!(t.wide().len(), 2);
    assert_eq!(t.aliases().len(), 1);
    assert_eq!(t.serialize().unwrap(), expected);
    let c = t.clone();
    drop(t);
    assert_eq!(c.serialize().unwrap(), expected);
    for tail in [
        &[10][..],
        &[10, 128],
        &[10, 2, 65],
        &[10, 1, 255],
        &[138],
        &[138, 0, 1, 255],
        &[138, 0, 3],
        &[18, 1],
        &[26, 1, 128],
    ] {
        let mut bad = vec![10, 1, 65, 10, 1, 67];
        bad.extend_from_slice(tail);
        assert!(Tags::parse(&bad).is_err(), "{bad:?}");
        let mut m = Tags::parse(&[10, 1, 90]).unwrap();
        assert!(m.merge_from_bytes(&bad).is_err());
        assert_eq!(m.strings().len(), 3);
        for (i, value) in [b"Z", b"A", b"C"].into_iter().enumerate() {
            assert_eq!(m.strings().get(i).unwrap().as_bytes(), value);
        }
        assert_eq!(m.serialize().unwrap(), [10, 1, 90, 10, 1, 65, 10, 1, 67]);
    }
}
