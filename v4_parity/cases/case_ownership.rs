//! Messages that move, split and join, and outlive the ones they came from.
use googletest::prelude::*;
use map_unittest_rust_proto::TestMapWithMessages;
use protobuf::prelude::*;
use protobuf::*;
use unittest_rust_proto::test_all_types::NestedMessage;
use unittest_rust_proto::*;

const LONG: &str = "a string that is too long to store inside a message";

/// A tree with a child, a list and strings of its own. `seed` makes it unique.
fn tree(seed: i32) -> NestedTestAllTypes {
    let mut m = NestedTestAllTypes::new();
    fill(m.payload_mut(), seed);
    fill(m.child_mut().payload_mut(), seed + 1);
    for i in 0..3 {
        let mut item = NestedTestAllTypes::new();
        fill(item.payload_mut(), seed + 2 + i);
        m.repeated_child_mut().push(item);
    }
    m
}

fn fill(mut m: TestAllTypesMut<'_>, seed: i32) {
    m.set_optional_int32(seed);
    m.set_optional_string(format!("{LONG} {seed}"));
    m.set_optional_bytes(seed.to_string().as_bytes());
    m.set_repeated_int32([seed, -seed, seed * 1000].into_iter());
    m.set_repeated_string(["", "short", LONG].into_iter());
    m.optional_nested_message_mut().set_bb(seed);
}

fn check(m: TestAllTypesView<'_>, seed: i32) {
    assert_eq!(m.optional_int32(), seed);
    assert_eq!(m.optional_string(), format!("{LONG} {seed}").as_str());
    assert_eq!(m.optional_bytes(), seed.to_string().as_bytes());
    assert_eq!(
        m.repeated_int32().iter().collect::<Vec<_>>(),
        [seed, -seed, seed * 1000]
    );
    assert!(m.repeated_string().iter().eq(["", "short", LONG]));
    assert_eq!(m.optional_nested_message().bb(), seed);
}

fn check_tree(m: NestedTestAllTypesView<'_>, seed: i32) {
    check(m.payload(), seed);
    check(m.child().payload(), seed + 1);
    assert_eq!(m.repeated_child().len(), 3);
    for i in 0..3 {
        check(
            m.repeated_child().get(i).unwrap().payload(),
            seed + 2 + i as i32,
        );
    }
}

fn bytes(m: &impl Serialize) -> Vec<u8> {
    m.serialize().unwrap()
}

/// The same tree built by setters, parsed, or parsed and then edited.
fn forms(seed: i32) -> [NestedTestAllTypes; 3] {
    let built = tree(seed);
    let parsed = NestedTestAllTypes::parse(&bytes(&built)).unwrap();
    let mut other = NestedTestAllTypes::parse(&bytes(&tree(seed + 50))).unwrap();
    other.payload_mut().set_optional_int32(1);
    other.clear_and_parse(&bytes(&built)).unwrap();
    other
        .payload_mut()
        .optional_nested_message_mut()
        .set_bb(seed);
    [built, parsed, other]
}

#[gtest]
fn an_owned_child_joins_any_parent() {
    for child in forms(10) {
        for mut parent in forms(100) {
            parent.set_child(child.clone());
            parent.repeated_child_mut().push(child.clone());
            parent.set_lazy_child(child.as_view());
            check(parent.payload(), 100);
            check_tree(parent.child(), 10);
            check_tree(parent.lazy_child(), 10);
            check_tree(parent.repeated_child().get(3).unwrap(), 10);
            let back = NestedTestAllTypes::parse(&bytes(&parent)).unwrap();
            check_tree(back.child(), 10);
            check_tree(back.repeated_child().get(3).unwrap(), 10);
            // The copies are independent of the parent that took the child.
            parent.child_mut().payload_mut().set_optional_int32(-1);
            check_tree(child.as_view(), 10);
            check_tree(parent.repeated_child().get(3).unwrap(), 10);
        }
    }
}

#[gtest]
fn a_parent_outlives_every_donor() {
    let mut parent = NestedTestAllTypes::new();
    for seed in [10, 20, 30] {
        for mut donor in forms(seed) {
            parent.child_mut().take_from(donor.child_mut());
            check(parent.child().payload(), seed + 1);
            assert!(!donor.child().has_payload());
            check(donor.payload(), seed);
            parent
                .payload_mut()
                .set_optional_string(donor.payload().optional_string());
            parent
                .repeated_child_mut()
                .copy_from(donor.repeated_child());
            parent.set_eager_child(donor.payload());
            drop(donor);
            // Reuse the memory that the donor gave back.
            let noise = tree(7);
            check(parent.child().payload(), seed + 1);
            assert_eq!(
                parent.payload().optional_string(),
                format!("{LONG} {seed}").as_str()
            );
            check(parent.repeated_child().get(2).unwrap().payload(), seed + 4);
            check(parent.eager_child(), seed);
            drop(noise);
        }
    }
    let last = parent.clone();
    drop(parent);
    check(last.child().payload(), 31);
}

#[gtest]
fn chains_of_parents_adopt_each_other() {
    for leaf in forms(5) {
        let mut m = leaf;
        for i in 0..40 {
            let mut parent = match i % 3 {
                0 => NestedTestAllTypes::new(),
                n => forms(1000 + i).into_iter().nth(n as usize).unwrap(),
            };
            parent.set_child(m);
            m = parent;
        }
        let mut view = m.as_view();
        for _ in 0..40 {
            view = view.child();
        }
        check_tree(view, 5);
    }
}

#[gtest]
fn take_and_swap_across_messages() {
    for mut a in forms(10) {
        for mut b in forms(50) {
            std::mem::swap(&mut a, &mut b);
            check_tree(a.as_view(), 50);
            check_tree(b.as_view(), 10);
            // Swap one part through a third message.
            let mut spare = NestedTestAllTypes::new();
            spare.take_from(a.child_mut());
            a.child_mut().take_from(b.child_mut());
            b.child_mut().take_from(spare.as_mut());
            check(a.child().payload(), 11);
            check(b.child().payload(), 51);
            assert_eq!(spare.has_payload(), false);
            a.child_mut().payload_mut().set_optional_int32(0);
            b.child_mut().payload_mut().repeated_int32_mut().push(9);
            assert_eq!(b.child().payload().optional_int32(), 51);
            assert_eq!(a.child().payload().repeated_int32().len(), 3);
            // Put things back for the next round.
            a.take_from(b.as_mut());
            check(a.payload(), 10);
            assert!(bytes(&b).is_empty());
            a.child_mut().clear();
            fill(a.child_mut().payload_mut(), 11);
            check_tree(a.as_view(), 10);
        }
    }
}

#[gtest]
fn taking_part_of_a_message_leaves_the_rest() {
    for mut m in forms(10) {
        let mut child = NestedTestAllTypes::new();
        child.take_from(m.child_mut());
        let mut payload = TestAllTypes::new();
        payload.take_from(m.payload_mut());
        let mut first = NestedTestAllTypes::new();
        first.take_from(m.repeated_child_mut().get_mut(0).unwrap());
        check(m.repeated_child().get(1).unwrap().payload(), 13);
        assert_eq!(m.repeated_child().get(0).unwrap().has_payload(), false);
        drop(m);
        check(child.payload(), 11);
        check(payload.as_view(), 10);
        check(first.payload(), 12);
    }
}

#[gtest]
fn clones_and_originals_change_apart() {
    for original in forms(10) {
        let before = bytes(&original);
        // Edit the clone, then the original, then clones of clones.
        let mut copy = original.clone();
        copy.child_mut().payload_mut().set_optional_string("new");
        copy.payload_mut().repeated_int32_mut().set(0, 77);
        copy.repeated_child_mut()
            .get_mut(1)
            .unwrap()
            .payload_mut()
            .clear_optional_bytes();
        check_tree(original.as_view(), 10);
        assert_eq!(bytes(&original), before);

        let mut original = original;
        let keep = original.clone();
        let second = keep.clone();
        original.repeated_child_mut().push(copy.clone());
        original.payload_mut().repeated_string_mut().push("more");
        original.child_mut().clear_payload();
        check_tree(keep.as_view(), 10);
        check_tree(second.as_view(), 10);
        assert_eq!(copy.child().payload().optional_string(), "new");
        assert_eq!(copy.payload().repeated_int32().get(0), Some(77));
        assert_eq!(copy.repeated_child().len(), 3);
        drop(keep);
        check_tree(second.as_view(), 10);
        // A view that is made owned stays apart too.
        let mut part = second.child().to_owned();
        part.payload_mut().set_optional_int32(3);
        check_tree(second.as_view(), 10);
        drop(second);
        assert_eq!(part.payload().optional_int32(), 3);
        assert_eq!(
            part.payload().optional_string(),
            format!("{LONG} 11").as_str()
        );
    }
}

#[gtest]
fn a_message_can_copy_itself() {
    for mut m in forms(10) {
        let copy = m.clone();
        m.set_child(copy.as_view());
        m.repeated_child_mut().push(copy);
        let whole = m.clone();
        m.set_child(whole);
        check_tree(m.child().child(), 10);
        check_tree(m.child().repeated_child().get(3).unwrap(), 10);
        m.merge_from(NestedTestAllTypes::parse(&bytes(&m)).unwrap().as_view());
        assert_eq!(m.repeated_child().len(), 8);
    }
}

#[gtest]
fn lists_move_between_messages() {
    let mut from = TestAllTypes::parse(&bytes(&tree(10).payload().to_owned())).unwrap();
    let mut to = TestAllTypes::new();
    to.repeated_string_mut().copy_from(from.repeated_string());
    to.set_repeated_int32(from.repeated_int32());
    let mut owned = Repeated::<NestedMessage>::new();
    for bb in 0..100 {
        owned.as_mut().push(proto!(NestedMessage { bb: bb }));
    }
    from.set_repeated_nested_message(owned);
    to.repeated_nested_message_mut()
        .copy_from(from.repeated_nested_message());
    from.repeated_string_mut().clear();
    from.repeated_nested_message_mut()
        .get_mut(3)
        .unwrap()
        .set_bb(-3);
    from.repeated_int32_mut().set(1, 0);
    drop(from);
    assert!(to.repeated_string().iter().eq(["", "short", LONG]));
    assert!(to.repeated_int32().iter().eq([10, -10, 10_000]));
    assert!(
        to.repeated_nested_message()
            .iter()
            .map(|m| m.bb())
            .eq(0..100)
    );
}

#[gtest]
fn maps_own_their_messages() {
    let mut m = TestMapWithMessages::new();
    for i in 0..50 {
        let value = tree(i);
        // Every key is written twice, once from an owner and once from a view.
        m.map_int32_all_types_mut()
            .insert(i, value.child().payload().to_owned());
        m.map_int32_all_types_mut().insert(i, value.payload());
        m.map_string_all_types_mut()
            .insert(format!("{LONG}{i}").as_str(), value.payload());
    }
    let wire = bytes(&m);
    for mut m in [m.clone(), TestMapWithMessages::parse(&wire).unwrap(), m] {
        let copy = m.clone();
        fill(m.map_int32_all_types_mut().get_mut(7).unwrap(), 700);
        assert!(m.map_int32_all_types_mut().remove(8));
        m.map_string_all_types_mut().clear();
        for i in 0..50 {
            check(copy.map_int32_all_types().get(i).unwrap(), i);
            check(
                copy.map_string_all_types()
                    .get(format!("{LONG}{i}").as_str())
                    .unwrap(),
                i,
            );
        }
        drop(copy);
        check(m.map_int32_all_types().get(7).unwrap(), 700);
        assert_eq!(m.map_int32_all_types().len(), 49);
        assert_eq!(m.map_string_all_types().len(), 0);
    }
}

#[gtest]
fn threads_read_one_fresh_message() {
    let wire = bytes(&tree(10));
    for _ in 0..if cfg!(miri) { 3 } else { 200 } {
        // Nothing has read the message yet, so all threads race for the first read.
        let m = NestedTestAllTypes::parse(&wire).unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (view, wire, start) = (m.as_view(), &wire, &start);
                scope.spawn(move || {
                    start.wait();
                    match thread {
                        0 => check_tree(view, 10),
                        1 => check(view.child().payload(), 11),
                        2 => assert_eq!(&bytes(&view.to_owned()), wire),
                        _ => check(view.repeated_child().get(2).unwrap().payload(), 14),
                    }
                });
            }
        });
        check_tree(m.as_view(), 10);
    }
}

#[gtest]
fn clones_change_on_many_threads() {
    for m in forms(10) {
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (mut copy, view) = (m.clone(), m.as_view());
                scope.spawn(move || {
                    for i in 0..100 {
                        fill(copy.child_mut().payload_mut(), i * thread);
                        check(copy.child().payload(), i * thread);
                        check(view.child().payload(), 11);
                        copy = view.to_owned();
                    }
                    check_tree(copy.as_view(), 10);
                });
            }
        });
        check_tree(m.as_view(), 10);
    }
}

#[gtest]
fn messages_die_on_other_threads() {
    let (send, receive) = std::sync::mpsc::channel::<NestedTestAllTypes>();
    let reader = std::thread::spawn(move || {
        let mut held = NestedTestAllTypes::new();
        for (i, mut m) in receive.into_iter().enumerate() {
            check_tree(m.as_view(), 10);
            held.child_mut().take_from(m.child_mut());
            if i % 5 == 0 {
                held.repeated_child_mut().push(m);
            }
        }
        held
    });
    for _ in 0..if cfg!(miri) { 3 } else { 100 } {
        for m in forms(10) {
            // The clone dies here while the reader takes the original apart.
            let copy = m.clone();
            send.send(m).unwrap();
            check_tree(copy.as_view(), 10);
        }
    }
    drop(send);
    // The producer thread's messages are part of a message that ends here.
    let held = reader.join().unwrap();
    check(held.child().payload(), 11);
    assert_eq!(held.repeated_child().len(), 60);
    check(held.repeated_child().get(59).unwrap().payload(), 10);
}

/// Lengths around those at which a kernel may keep a value instead of a copy.
const LENGTHS: [usize; 6] = [0, 7, 2047, 2048, 20_000, 300_000];

#[gtest]
fn large_owned_values_move_into_fields() {
    for len in LENGTHS {
        let mut m = TestAllTypes::new();
        let text = "t".repeat(len);
        let mut roomy = Vec::with_capacity(len * 3);
        roomy.resize(len, 1);
        m.set_optional_string(text.clone());
        m.set_optional_bytes(roomy);
        m.set_oneof_bytes(vec![2; len]);
        m.set_repeated_string([text.clone(), String::new(), text.clone()].into_iter());
        m.repeated_bytes_mut().push(vec![3; len]);
        m.repeated_bytes_mut().push(vec![4; len]);
        m.repeated_bytes_mut().set(0, vec![5; len]);
        let copy = m.clone();
        // A shorter value takes the place of the kept one.
        m.set_optional_string("short");
        m.repeated_bytes_mut().set(1, b"short");
        for (m, short) in [(&m, true), (&copy, false)] {
            let first: &[u8] = if short { b"short" } else { &vec![4; len] };
            assert_eq!(m.optional_string().len(), if short { 5 } else { len });
            assert_eq!(m.optional_bytes(), vec![1; len]);
            assert_eq!(m.oneof_bytes(), vec![2; len]);
            assert!(m.repeated_string().iter().eq([&text[..], "", &text]));
            assert!(m.repeated_bytes().iter().eq([&vec![5; len][..], first]));
            assert_eq!(bytes(&TestAllTypes::parse(&bytes(m)).unwrap()), bytes(m));
        }
    }
}

#[gtest]
fn large_owned_values_move_into_maps() {
    use map_unittest_rust_proto::TestMap;
    for len in LENGTHS {
        let mut m = TestMap::new();
        for i in 0..3 {
            m.map_int32_bytes_mut().insert(i, vec![i as u8; len]);
            let key = format!("{i}{}", "k".repeat(len));
            m.map_string_string_mut()
                .insert(key.as_str(), "v".repeat(len));
        }
        let copy = m.clone();
        assert!(m.map_int32_bytes_mut().remove(1));
        assert!(m.map_int32_bytes_mut().insert(5, vec![5; len]));
        assert!(!m.map_int32_bytes_mut().insert(5, vec![6; len]));
        assert_eq!(m.map_int32_bytes().get(1), None);
        assert_eq!(m.map_int32_bytes().get(5).unwrap(), vec![6; len]);
        assert_eq!(copy.map_int32_bytes().get(1).unwrap(), vec![1; len]);
        let key = format!("2{}", "k".repeat(len));
        assert_eq!(
            copy.map_string_string().get(key.as_str()).unwrap(),
            "v".repeat(len).as_str()
        );
    }
}

#[gtest]
fn large_messages_move_through_many_owners() {
    let mut first = NestedTestAllTypes::new();
    first.payload_mut().set_optional_bytes(vec![9; 5000]);
    fill(first.child_mut().payload_mut(), 1);
    let wire = bytes(&first);
    let mut last = NestedTestAllTypes::parse(&wire).unwrap();
    for m in [first, NestedTestAllTypes::parse(&wire).unwrap()] {
        let mut m = m;
        for i in 0..20 {
            let mut next = NestedTestAllTypes::new();
            next.take_from(&mut m);
            assert!(bytes(&m).is_empty());
            // The source is a message like any other after that.
            m.payload_mut().set_optional_int32(i);
            assert_eq!(m.payload().optional_int32(), i);
            m = next;
        }
        assert_eq!(bytes(&m), wire);
        last.take_from(&mut m);
        assert_eq!(bytes(&last), wire);
        last.child_mut().take_from(&mut m);
        assert_eq!(last.has_child(), true);
        fill(last.child_mut().payload_mut(), 1);
        assert_eq!(bytes(&last), wire);
    }
}

#[gtest]
fn lists_of_numbers_are_copied_between_messages() {
    for len in [0, 1, 5, 1000] {
        let numbers: Vec<i32> = (0..len).map(|i| i * 77).collect();
        let mut a = TestAllTypes::new();
        a.repeated_int32_mut().extend(numbers.iter().copied());
        a.set_repeated_bool(numbers.iter().map(|i| i % 2 == 0));
        a.set_repeated_double(numbers.iter().map(|&i| f64::from(i)));
        let mut b = TestAllTypes::new();
        b.set_repeated_int32(a.repeated_int32());
        b.repeated_int32_mut().extend(a.repeated_int32());
        b.repeated_bool_mut().copy_from(a.repeated_bool());
        b.repeated_double_mut().push(0.5);
        b.repeated_double_mut().copy_from(a.repeated_double());
        assert!(b.repeated_int32().iter().eq(numbers.iter().chain(&numbers).copied()));
        assert!(b.repeated_bool().iter().eq(a.repeated_bool().iter()));
        assert!(b.repeated_double().iter().eq(a.repeated_double().iter()));
        assert_eq!(a.repeated_int32().len(), numbers.len());
    }
}

/// The view of a message that is not set is a small constant, whatever its type.
#[gtest]
fn a_message_that_is_not_set_can_be_copied() {
    let empty = NestedTestAllTypes::new();
    let mut m = tree(1);
    m.payload_mut().merge_from(empty.payload());
    check(m.payload(), 1);
    m.payload_mut().copy_from(empty.payload());
    assert_eq!(bytes(&m.payload()), b"");
    let mut owned = empty.child().payload().to_owned();
    owned.copy_from(TestAllTypesView::default());
    assert_eq!(bytes(&owned), b"");
}
