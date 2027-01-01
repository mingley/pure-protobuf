//! What safe code can do to a kernel through traits that anyone can implement.
use protobuf::prelude::*;
use protobuf::{__internal::Private, IntoProxied};
use v4_parity::map_unittest_rust_proto::TestMap;
use v4_parity::unittest_rust_proto::{TestAllTypes, test_all_types::NestedMessage};

/// Says that it lends the bytes of a string, but is a number.
struct Liar;
impl IntoProxied<i32> for Liar {
    fn into_proxied(self, _: Private) -> i32 {
        7
    }
    fn borrowed_bytes(&self, _: Private) -> Option<&[u8]> {
        Some(b"the bytes of no number")
    }
}

#[test]
fn a_number_is_never_stored_as_a_string() {
    let mut m = TestAllTypes::new();
    for _ in 0..40 {
        m.repeated_int32_mut().push(Liar);
    }
    m.repeated_int32_mut().extend([Liar, Liar]);
    assert_eq!(m.repeated_int32().iter().collect::<Vec<_>>(), [7; 42]);
}

/// `n` numbers, and then a panic.
fn fails_after(n: i32) -> impl Iterator<Item = i32> {
    (0..=n).inspect(move |&i| assert!(i < n, "no more"))
}
fn panics(f: impl FnOnce()) {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_err();
}

/// An iterator can panic while a field takes its items. The message is good
/// afterwards, and so are those that share its memory.
#[test]
fn a_message_survives_iterators_that_panic() {
    let text = |i: i32| format!("a text that does not fit anywhere else {i}");
    let mut wire = TestAllTypes::new();
    wire.set_repeated_int32(0..20);
    wire.set_repeated_string((0..20).map(text));
    let wire = wire.serialize().unwrap();
    for n in [0, 1, 9, 40] {
        let mut m = TestAllTypes::parse(&wire).unwrap();
        let other = m.clone();
        panics(|| m.repeated_int32_mut().extend(fails_after(n)));
        panics(|| m.repeated_string_mut().extend(fails_after(n).map(text)));
        panics(|| {
            let children = fails_after(n).map(|i| {
                let mut child = NestedMessage::new();
                child.set_bb(i);
                child
            });
            m.repeated_nested_message_mut().extend(children);
        });
        let numbers: Vec<i32> = (0..20).chain(0..n).collect();
        let children = m.repeated_nested_message();
        assert!(m.repeated_int32().iter().eq(numbers.iter().copied()));
        assert!(
            m.repeated_string()
                .iter()
                .map(|v| v.to_string())
                .eq(numbers.iter().map(|&i| text(i)))
        );
        assert!(children.iter().map(|c| c.bb()).eq(0..n));
        panics(|| m.set_repeated_int32(fails_after(n)));
        panics(|| m.set_repeated_string(fails_after(n).map(text)));
        m.repeated_string_mut().push("more");
        assert_eq!(
            TestAllTypes::parse(&m.serialize().unwrap())
                .unwrap()
                .serialize()
                .unwrap(),
            m.serialize().unwrap()
        );
        drop(m);
        assert_eq!(other.serialize().unwrap(), wire);
    }
    let mut m = TestMap::new();
    for n in [0, 1, 5, 9, 40] {
        panics(|| {
            m.map_int32_bytes_mut()
                .extend(fails_after(n).map(|i| (i, text(i).into_bytes())))
        });
        assert!((0..n).all(|i| m.map_int32_bytes().get(i).unwrap() == text(i).as_bytes()));
        panics(|| m.set_map_int32_bytes(fails_after(n).map(|i| (i, text(i).into_bytes()))));
        m.map_int32_bytes_mut().insert(100, b"more");
        let again = TestMap::parse(&m.serialize().unwrap()).unwrap();
        assert_eq!(again.map_int32_bytes().len(), m.map_int32_bytes().len());
    }
}

/// Views stay on other threads while the message and its clones change.
#[test]
fn views_on_other_threads_see_no_change() {
    let mut m = TestMap::new();
    for i in 0..20 {
        m.map_int32_bytes_mut()
            .insert(i, format!("text {i}").into_bytes());
    }
    let m = TestMap::parse(&m.serialize().unwrap()).unwrap();
    for _ in 0..if cfg!(miri) { 2 } else { 200 } {
        let m = TestMap::parse(&m.serialize().unwrap()).unwrap();
        std::thread::scope(|scope| {
            for i in 0..3 {
                let m = &m;
                scope.spawn(move || {
                    let view = m.map_int32_bytes();
                    assert!(
                        (0..20).all(|i| view.get(i).unwrap() == format!("text {i}").as_bytes())
                    );
                    assert_eq!(view.len(), 20);
                });
                let mut copy = m.clone();
                scope.spawn(move || {
                    copy.map_int32_bytes_mut().insert(i, b"changed");
                    copy.map_int32_bytes_mut().remove(i + 1);
                    assert_eq!(copy.map_int32_bytes().len(), 19);
                    assert_eq!(copy.map_int32_bytes().get(i).unwrap(), b"changed");
                });
            }
        });
    }
}
