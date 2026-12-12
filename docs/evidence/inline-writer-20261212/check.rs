// Compile this consumer twice with the same runtime and different generated files.
mod generated {
    include!("packet.rs");
}
mod controls {
    include!("controls.rs");
}
mod wrappers {
    include!("probe/wrappers.rs");
}

use controls::Present;
use generated::Id;
use pbrs::{Parse, Serialize};
use wrappers::Int64Value;

fn check(m: &impl Serialize, expected: &[u8]) {
    assert_eq!(m.serialized_len(), expected.len());
    assert_eq!(m.serialize().unwrap(), expected);
    let mut storage = vec![0xa5; expected.len() + 2];
    let mut slice = &mut storage[1..=expected.len()];
    m.encode(&mut slice).unwrap();
    assert!(slice.is_empty());
    assert_eq!(&storage[1..=expected.len()], expected);
    assert_eq!(storage[0], 0xa5);
    assert_eq!(storage[expected.len() + 1], 0xa5);
}

fn main() {
    // A repeated unknown varint surrounds a group containing field 1.
    let fields = [0x18, 0xac, 2, 0x23, 8, 7, 0x24, 0x18, 1];
    for suffix in [&[][..], &fields[..]] {
        let mut id = Id::parse(suffix).unwrap();
        let mut wrapper = Int64Value::parse(suffix).unwrap();
        let mut present = Present::parse(suffix).unwrap();
        assert!(!present.has_value());
        for value in [0, 127, 128, 16_384, -1, 0] {
            id.set_id(value);
            wrapper.set_value(value);
            present.set_value(value);
            // Derive both reference encodings with the pinned Google compiler.
            let implicit = std::fs::read(format!("implicit-{value}.bin")).unwrap();
            let explicit = std::fs::read(format!("explicit-{value}.bin")).unwrap();
            let implicit = [implicit.as_slice(), suffix].concat();
            let explicit = [explicit.as_slice(), suffix].concat();
            check(&id, &implicit);
            check(&wrapper, &implicit);
            check(&present, &explicit);
            assert_eq!(Id::parse(&implicit).unwrap().id(), value);
            assert_eq!(Int64Value::parse(&implicit).unwrap().value(), value);
            let parsed = Present::parse(&explicit).unwrap();
            assert!(parsed.has_value());
            assert_eq!(parsed.value(), value);
            present.clear_value();
            assert!(!present.has_value());
            check(&present, suffix);
        }
    }
    for data in [&fields[..6], &[0x23, 8, 7, 0x2c]] {
        assert!(Id::parse(data).is_err());
        assert!(Int64Value::parse(data).is_err());
        assert!(Present::parse(data).is_err());
    }
}
