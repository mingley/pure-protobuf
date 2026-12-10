use pbrs::{ProtoString, testdata::Person};
use std::borrow::Cow;

fn main() {
    let mut person = Person::new();
    assert!(matches!(person.name().to_cow_lossy(), Cow::Borrowed("")));

    let original = "Dvořák 🦀";
    person.set_name(original);
    let valid = person.name();
    let Cow::Borrowed(borrowed) = valid.to_cow_lossy() else {
        panic!("valid UTF-8 should borrow its bytes");
    };
    assert_eq!(borrowed, original);
    assert_eq!(borrowed.as_ptr(), valid.as_bytes().as_ptr());

    let bytes = b"before\xf0\x9fbetween\xffafter";
    person.set_name(ProtoString::from_bytes(bytes));
    let invalid = person.name();
    let Cow::Owned(repaired) = invalid.to_cow_lossy() else {
        panic!("malformed UTF-8 should produce owned text");
    };
    assert_eq!(repaired, "before\u{fffd}between\u{fffd}after");
    assert_eq!(invalid.as_bytes(), bytes);
    println!("borrowed valid and empty fields, owned replacement text, original field bytes preserved");
}
