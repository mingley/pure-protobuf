use protobuf::{Clear, ClearAndParse, CopyFrom, Parse, Serialize, TakeFrom};

#[allow(nonstandard_style, unused)]
mod generated {
    include!("root.u.pb.rs");
}
use generated::*;

fn main() {
    assert!(Entry::parse(&[]).is_err());
    assert!(Entry::parse(&[0x30, 1]).is_err());
    let blank = Entry::parse_dont_enforce_required(&[]).unwrap();
    assert_eq!(blank.value(), 37);
    assert_eq!(blank.data(), b"");
    assert!(blank.words().is_empty());
    let mut entry = blank.clone();
    entry.set_data(b"tail".as_slice());
    entry.set_id(3);
    entry.set_a(1);
    entry.set_b(2);
    assert!(!entry.has_a());
    assert!(entry.has_b());
    assert_eq!(entry.data(), b"tail");
    let encoded = entry.serialize().unwrap();
    let mut restored = Entry::parse(&encoded).unwrap();
    assert_eq!(restored.serialize().unwrap(), encoded);
    restored.copy_from(&blank);
    assert!(!restored.has_id());
    assert_eq!(restored.value(), 37);
    restored.take_from(&mut entry);
    assert_eq!(restored.serialize().unwrap(), encoded);
    assert!(!entry.has_id());
    restored.clear();
    assert!(restored.merge_from_bytes(&[]).is_err());
    let mut unknown = Entry::parse_dont_enforce_required(&[0x30, 1])
        .unwrap()
        .clone();
    unknown.merge_from_bytes(&[8, 1]).unwrap();
    assert_eq!(unknown.serialize().unwrap(), [8, 1, 0x30, 1]);
    let mut partial = Entry::default();
    assert!(partial.merge_from_bytes(&[8, 2, 16, 128]).is_err());
    assert_eq!(partial.id(), 2);
    assert_eq!(partial.value(), 37);
}
