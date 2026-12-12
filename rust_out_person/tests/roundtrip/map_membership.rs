//! Use the same consumer on pinned Person and the v36.2 peer.
use super::Person;
use protobuf::{Map, Parse, Serialize};

#[test]
fn present_zero_is_distinct_from_a_missing_key() {
    let mut person = Person::new();
    person.set_name("math");
    assert!(!person.scores().contains_key("math"));
    assert!(!person.scores_mut().contains_key("math"));

    person.scores_mut().insert("math", 0);
    assert!(person.scores_mut().contains_key("math"));
    let mut parsed = Person::parse(&person.serialize().unwrap()).unwrap();
    assert!(parsed.scores().contains_key(parsed.name()));
    assert_eq!(parsed.scores().get("math"), Some(0));

    parsed.scores_mut().insert("math", 9);
    assert!(parsed.scores().contains_key("math"));
    let mut replaced = Person::parse(&parsed.serialize().unwrap()).unwrap();
    assert!(replaced.scores_mut().contains_key("math"));
    assert_eq!(replaced.scores().get("math"), Some(9));
    assert!(replaced.scores_mut().remove("math"));
    assert!(!replaced.scores_mut().contains_key("math"));
    let after = Person::parse(&replaced.serialize().unwrap()).unwrap();
    assert!(!after.scores().contains_key("math"));
}

#[test]
fn owned_map_membership_tracks_removal_after_indexing() {
    let mut scores = Map::<i32, i32>::new();
    let mut field = protobuf::AsMut::as_mut(&mut scores);
    for key in -16..16 {
        field.insert(key, key * 3);
    }
    assert!(field.contains_key(0));
    assert!(!field.contains_key(16));
    assert!(field.remove(-16));
    assert!(!field.contains_key(-16));

    let view = protobuf::AsView::as_view(&scores);
    assert!(!view.contains_key(-16));
    assert!(view.contains_key(-15));
    assert_eq!(view.get(-15), Some(-45));
}
