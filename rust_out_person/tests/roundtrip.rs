extern crate pbrs as protobuf;

#[allow(nonstandard_style, unused, clippy::all)]
mod all_types {
    include!(concat!(env!("OUT_DIR"), "/all_types/generated.rs"));
}

#[path = "roundtrip/map_membership.rs"]
mod map_membership;
#[path = "roundtrip/repeated_mut.rs"]
mod repeated_mut;

use pbrs::{CopyFrom, Parse, Serialize, View};
use rust_out_person::{Address, Person};
use std::borrow::Cow;

#[test]
fn generated_string_getter_borrows_valid_utf8_and_replaces_invalid_sequences() {
    let mut person = Person::new();
    for text in ["", "Zoë 東京"] {
        person.set_name(text);
        let name = person.name();
        let Cow::Borrowed(borrowed) = name.to_cow_lossy() else {
            panic!("expected to borrow valid UTF-8");
        };
        assert_eq!(borrowed, text);
        if !text.is_empty() {
            assert_eq!(borrowed.as_ptr(), name.as_bytes().as_ptr());
        }
    }

    let bytes = b"a\xffb\xe2\x82";
    person.set_name(pbrs::ProtoStr::from_utf8_unchecked(bytes));
    let name = person.name();
    let Cow::Owned(replaced) = name.to_cow_lossy() else {
        panic!("expected owned replacement text");
    };
    assert_eq!(replaced, "a\u{fffd}b\u{fffd}");
    assert_eq!(name.to_string(), replaced);
    assert_eq!(name.as_bytes(), bytes);
}

#[test]
fn official_rust_out_person_parse_serialize_roundtrip() {
    let mut p = Person::new();
    p.set_id(7);
    p.set_name("ada");
    p.set_email("ada@ex");
    p.tags_mut().push("a");
    p.tags_mut().push("b");
    p.scores_mut().insert("math", 99);
    p.address_mut().set_city("nyc");
    p.extras_mut().insert("k", 1);

    assert_eq!(p.id(), 7);
    assert_eq!(p.name(), "ada");
    assert!(p.has_email());
    assert_eq!(p.email(), "ada@ex");
    assert_eq!(p.tags().len(), 2);
    assert_eq!(p.scores().len(), 1);
    assert!(p.has_address());
    assert_eq!(p.address().city(), "nyc");
    assert_eq!(p.extras().len(), 1);

    let bytes = Serialize::serialize(&p).expect("serialize");
    let q = Person::parse(&bytes).expect("parse");
    assert_eq!(q.id(), 7);
    assert_eq!(q.name(), "ada");
    assert_eq!(q.email(), "ada@ex");
    assert_eq!(q.tags().len(), 2);
    assert_eq!(q.scores().len(), 1);
    assert_eq!(q.address().city(), "nyc");
    assert_eq!(q.extras().len(), 1);

    let again = Person::parse(&Serialize::serialize(&q).unwrap()).unwrap();
    assert_eq!(again.id(), p.id());
    assert_eq!(again.name(), p.name());
    assert_eq!(again.email(), p.email());
    assert_eq!(again.address().city(), p.address().city());
    assert_eq!(again.tags().len(), p.tags().len());
    assert_eq!(again.scores().len(), p.scores().len());
}

#[test]
fn replacement_parse_refreshes_an_owned_tree_and_preserves_borrowed_siblings() {
    use pbrs::__internal::Private;
    use pbrs::runtime::UpbGetMessagePtr;
    use pbrs::ClearAndParse;

    fn root<M: UpbGetMessagePtr>(message: &M) -> usize {
        message.get_ptr(Private).raw().as_ptr().addr()
    }

    let original = b"\x08\x07\x22\x03red\x22\x03sky\x32\x03\x0a\x01x";
    let mut person = Person::parse(original).unwrap();
    let unchanged = person.clone();
    let first = root(&person);
    let child = root(&person.address());
    person.address_mut().clear_and_parse(b"\x0a\x01y").unwrap();
    assert_eq!(root(&person), first);
    assert_eq!(root(&person.address()), child);
    assert_eq!(person.tags().len(), 2);
    assert_eq!(person.address().city(), "y");
    person.as_mut().clear_and_parse(original).unwrap();
    assert_eq!(root(&person), first);
    assert_eq!(person.serialize().unwrap(), original);

    // Default construction runs while the previous root is still live.
    for _ in 0..8 {
        let before = root(&person);
        person.clear_and_parse(original).unwrap();
        assert_ne!(root(&person), before);
        assert_eq!(person.serialize().unwrap(), original);
        let before = root(&person);
        person
            .clear_and_parse_dont_enforce_required(b"\x22\x01z")
            .unwrap();
        assert_ne!(root(&person), before);
        assert_eq!(person.serialize().unwrap(), b"\x22\x01z");
    }
    // Plain clear removes field values, but the old child can still be
    // retained by the arena until the next replacement.
    let detached = root(&person);
    pbrs::Clear::clear(&mut person);
    assert_eq!(root(&person), detached);
    person.clear_and_parse(&[]).unwrap();
    assert_ne!(root(&person), detached);

    assert!(person.clear_and_parse(b"\x08\x02\x22\x02z").is_err());
    assert_eq!(person.serialize().unwrap(), b"\x08\x02");
    assert_eq!(unchanged.serialize().unwrap(), original);
}

#[test]
fn absent_address_copies_clear_previous_fields_and_remain_writable() {
    let source = Person::new();
    let mut destination = Address::parse(b"\x0a\x01x\x38\x07").unwrap();
    destination.copy_from(source.address());
    assert!(destination.serialize().unwrap().is_empty());
    destination.set_city("y");
    assert_eq!(destination.serialize().unwrap(), b"\x0a\x01y");

    let mut from_view = source.address().to_owned();
    from_view.set_city("z");
    assert_eq!(from_view.serialize().unwrap(), b"\x0a\x01z");

    let mut parent = Person::new();
    parent.set_address(source.address());
    assert!(parent.has_address());
    assert_eq!(parent.serialize().unwrap(), b"\x32\x00");
    parent.address_mut().set_city("q");
    let decoded = Person::parse(&parent.serialize().unwrap()).unwrap();
    assert_eq!(decoded.address().city(), "q");
    parent.address_mut().copy_from(source.address());
    assert!(parent.has_address());
    assert_eq!(parent.serialize().unwrap(), b"\x32\x00");
    parent.address_mut().set_city("r");
    assert_eq!(parent.serialize().unwrap(), b"\x32\x03\x0a\x01r");
    assert!(!source.has_address());
}

#[test]
fn default_person_copy_allows_new_map_repeated_and_nested_entries() {
    let mut person = Person::new();
    person.tags_mut().push("old");
    person.scores_mut().insert("old", 1);
    person.address_mut().set_city("old");
    person.copy_from(View::<Person>::default());
    assert!(person.serialize().unwrap().is_empty());
    assert!(person.tags().is_empty());
    assert!(person.scores().is_empty());
    assert!(!person.has_address());

    person.tags_mut().push("new");
    person.scores_mut().insert("k", 4);
    person.address_mut().set_city("new");
    let mut copy = Person::new();
    copy.copy_from(person.as_view());
    person.address_mut().set_city("changed");
    drop(person);
    let decoded = Person::parse(&copy.serialize().unwrap()).unwrap();
    assert_eq!(decoded.tags().get(0).unwrap(), "new");
    assert_eq!(decoded.scores().get("k"), Some(4));
    assert_eq!(decoded.address().city(), "new");
}

#[test]
fn owned_map_setter_moves_only_the_last_value_in_wire_order() {
    use pbrs::{Map, ProtoString};
    for size in [0, 1, 3, 15, 16, 17, 128] {
        let mut values = Map::new();
        for i in 0..size {
            let key = format!("a sufficiently long key to keep its heap buffer {}", i % 19);
            values.push_entry(ProtoString::from(key.as_str()), i);
        }
        values.push_entry(ProtoString::from("short"), -1);
        values.push_entry(ProtoString::from("tail"), -2);
        values.push_entry(ProtoString::from("short"), -3);
        let expected: Vec<_> = values
            .iter()
            .map(|(key, value)| (key.clone(), *value))
            .collect();
        let mut person = Person::new();
        person.set_scores(values);
        let observed: Vec<_> = person
            .scores()
            .iter()
            .map(|(k, v)| (ProtoString::from_bytes(k.as_bytes()), v))
            .collect();
        assert_eq!(observed, expected);
        let parsed = Person::parse(&person.serialize().unwrap()).unwrap();
        assert_eq!(parsed.scores().len(), expected.len());
        for (key, value) in expected {
            assert_eq!(parsed.scores().get(key.as_view()), Some(value));
        }
    }
}
