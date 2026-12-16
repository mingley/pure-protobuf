use protobuf::{Clear, ClearAndParse, Parse, Serialize, TakeFrom};
#[allow(nonstandard_style, unused)]
mod generated {
    include!("empty.u.pb.rs");
}
use generated::*;
fn main() {
    check_blocks();
    let raw = [10, 0, 10, 0, 18, 0, 18, 0, 26, 0, 34, 0];
    let mut message = Child::parse(&raw).unwrap();
    assert_eq!(message.chunks().iter().filter(|v| v.is_empty()).count(), 2);
    assert_eq!(
        message
            .names()
            .iter()
            .filter(|v| v.as_bytes().is_empty())
            .count(),
        2
    );
    assert_eq!(message.payloads().get("").unwrap(), b"");
    assert_eq!(message.words().get("").unwrap().as_bytes(), b"");
    let mut taken = Child::default();
    taken.take_from(&mut message);
    assert_eq!(message.serialize().unwrap(), b"");
    let mut value = taken.clone();
    drop(taken);
    value
        .merge_from_bytes(&[10, 0, 10, 1, 120, 18, 0, 26, 2, 18, 0, 34, 2, 18, 0])
        .unwrap();
    let mut root = Root::default();
    root.children_mut().push(value);
    {
        let mut child = root.children_mut();
        let mut value = child.get_mut(0).unwrap();
        value.chunks_mut().set(0, b"abc".as_slice());
        value.names_mut().set(0, "text");
        assert_eq!(value.chunks().get(1).unwrap(), b"");
        assert_eq!(value.names().get(1).unwrap().as_bytes(), b"");
        assert_eq!(value.chunks().get(3).unwrap(), b"x");
        value.payloads_mut().insert("", b"hi".as_slice());
        assert_eq!(value.payloads().get("").unwrap(), b"hi");
        assert!(value.payloads_mut().remove(""));
        assert_eq!(value.words().get("").unwrap().as_bytes(), b"");
        value.words_mut().clear();
        value.names_mut().clear();
        value.names_mut().push("");
    }
    let wire = root.serialize().unwrap();
    let round = Root::parse(&wire).unwrap();
    root.clear();
    assert_eq!(wire, round.serialize().unwrap());
}

fn check_blocks() {
    let mut root = Root::default();
    for child in 0u8..16 {
        let mut wire = Vec::new();
        for i in 0u8..65 {
            wire.extend_from_slice(&[10, 2, child, i]);
        }
        for i in 0u8..17 {
            wire.extend_from_slice(&[18, 1, b'a' + i]);
        }
        let donor = Child::parse(&wire).unwrap();
        root.children_mut().push(donor);
    }
    for child in 0u8..16 {
        let view = root.children().get(usize::from(child)).unwrap();
        for i in 0u8..65 {
            assert_eq!(view.chunks().get(usize::from(i)).unwrap(), &[child, i]);
        }
        assert_eq!(view.names().get(8).unwrap().as_bytes(), b"i");
    }
    {
        let mut children = root.children_mut();
        let mut value = children.get_mut(5).unwrap();
        value.chunks_mut().set(7, b"first".as_slice());
        value.chunks_mut().set(8, b"second".as_slice());
        value.names_mut().set(15, "edited");
        assert_eq!(value.chunks().get(9).unwrap(), &[5, 9]);
        assert_eq!(value.names().get(16).unwrap().as_bytes(), b"q");
    }
    let expected = root.serialize().unwrap();
    let copy = root.clone();
    root.clear();
    drop(root);
    assert_eq!(copy.serialize().unwrap(), expected);
    assert_eq!(
        Root::parse(&expected).unwrap().serialize().unwrap(),
        expected
    );
}
