//! Memory that a message holds after long edits and after hostile input.
//!
//! A loop that ends where it began should not need more memory each time. The
//! tables name the targets that do, and the README explains them.
use crate::heap;
use crate::protos::map_unittest_rust_proto::*;
use crate::protos::unittest_rust_proto::*;
use crate::target::Target;
use crate::target::{TARGET, Target::*};
use protobuf::prelude::*;
use protobuf::*;
use std::sync::{Mutex, MutexGuard};

/// The counter covers the process, so only one test may allocate at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

const TEXT: &str = "a string that is too long to store inside a message";

fn payload(seed: i32) -> TestAllTypes {
    let mut m = TestAllTypes::new();
    m.set_optional_int32(seed);
    m.set_optional_string(TEXT);
    m.set_repeated_int32(0..20);
    m.set_repeated_string([TEXT; 4].into_iter());
    m.optional_nested_message_mut().set_bb(seed);
    m
}

/// The targets that keep each value that a step replaces.
type Grows = &'static [Target];
const NONE: Grows = &[];
const C: Grows = &[Google];
/// An arena gives nothing back until its last message is gone.
const ARENAS: Grows = &[Google, RustOut];

/// Each step leaves a message of the same size behind.
type Step = fn(NestedTestAllTypesMut<'_>, i32);
const STEPS: &[(&str, Grows, Step)] = &[
    ("set an owned child", ARENAS, |mut m, i| {
        m.set_payload(payload(i))
    }),
    ("set a child from a view", ARENAS, |mut m, i| {
        m.set_payload(payload(i).as_view())
    }),
    ("set a string", C, |mut m, i| {
        m.payload_mut().set_optional_string(format!("{TEXT} {i:9}"))
    }),
    ("clear and fill a list", NONE, |mut m, _| {
        let mut payload = m.payload_mut();
        payload.repeated_int64_mut().clear();
        for i in 0..50 {
            payload.repeated_int64_mut().push(i);
        }
    }),
    ("clear and fill a list of strings", C, |mut m, _| {
        m.payload_mut().repeated_bytes_mut().clear();
        for _ in 0..10 {
            m.payload_mut().repeated_bytes_mut().push(TEXT.as_bytes());
        }
    }),
    ("replace one string of a list", C, |mut m, i| {
        m.payload_mut()
            .repeated_string_mut()
            .set(1, format!("{TEXT} {i:9}"));
    }),
    ("clear and fill a list of messages", ARENAS, |mut m, i| {
        m.repeated_child_mut().clear();
        for _ in 0..3 {
            m.repeated_child_mut().push(proto!(NestedTestAllTypes {
                payload: payload(i)
            }));
        }
    }),
    ("replace one message of a list", ARENAS, |mut m, i| {
        if m.repeated_child().is_empty() {
            m.repeated_child_mut().push(NestedTestAllTypes::new());
        }
        m.repeated_child_mut()
            .get_mut(0)
            .unwrap()
            .set_payload(payload(i));
    }),
    ("clear and fill a child", ARENAS, |mut m, i| {
        m.clear_child();
        m.child_mut().set_payload(payload(i));
    }),
    ("clear and fill the message", ARENAS, |mut m, i| {
        m.clear();
        m.set_payload(payload(i));
    }),
    ("move a child out and in", ARENAS, |mut m, i| {
        let mut child = NestedTestAllTypes::new();
        child.take_from(m.child_mut());
        child.set_payload(payload(i));
        m.set_child(child);
    }),
    ("give away a large value", C, |mut m, i| {
        let len = 3000 + (i % 100) as usize;
        m.payload_mut().set_optional_bytes(vec![1; len]);
        m.payload_mut().repeated_bytes_mut().clear();
        m.payload_mut().repeated_bytes_mut().push(vec![2; len]);
    }),
    ("take a large message", ARENAS, |mut m, i| {
        let mut other = NestedTestAllTypes::new();
        other
            .payload_mut()
            .set_optional_string("x".repeat(3000 + (i % 100) as usize));
        m.take_from(NestedTestAllTypes::parse(&other.serialize().unwrap()).unwrap());
        m.child_mut().take_from(other.as_mut());
    }),
    ("add a message that took another", ARENAS, |mut m, i| {
        let mut other = NestedTestAllTypes::new();
        other
            .payload_mut()
            .set_optional_string("x".repeat(3000 + (i % 100) as usize));
        let mut parsed = NestedTestAllTypes::parse(&other.serialize().unwrap()).unwrap();
        for from in [&mut other, &mut parsed] {
            let mut child = NestedTestAllTypes::new();
            child.take_from(from);
            m.set_child(child);
        }
    }),
    ("switch a oneof", ARENAS, |mut m, i| {
        m.payload_mut().set_oneof_string(format!("{TEXT} {i:9}"));
        m.payload_mut()
            .set_oneof_nested_message(proto!(test_all_types::NestedMessage { bb: i }));
    }),
    ("merge and clear a list", ARENAS, |mut m, i| {
        m.payload_mut().merge_from(payload(i).as_view());
        m.payload_mut().repeated_string_mut().clear();
        m.payload_mut().repeated_int32_mut().clear();
    }),
];

/// Parse, change and drop `wire`. The result is the most memory held, in bytes
/// for each byte of input.
fn cost<T: Parse + Serialize>(wire: &[u8], edit: fn(&mut T)) -> isize {
    let start = heap::live();
    let ((), peak) = heap::peak(|| {
        let mut m = match T::parse(wire) {
            Ok(m) => m,
            // This kernel refuses input that needs far more memory than its size.
            Err(_) if TARGET == Fixed => return,
            Err(_) => panic!("valid input"),
        };
        edit(&mut m);
        std::hint::black_box(m.serialize().unwrap());
    });
    assert!(
        heap::live() - start < SLACK,
        "dropping the message frees its memory"
    );
    peak / wire.len() as isize
}

const SLACK: isize = 64 << 10;

/// Bytes that `work` adds after a warm-up.
fn growth(mut work: impl FnMut(i32)) -> isize {
    (0..200).for_each(&mut work);
    let start = heap::live();
    (200..2_200).for_each(&mut work);
    heap::live() - start
}

fn check(name: &str, grows: Grows, work: impl FnMut(i32)) {
    let grown = growth(work);
    assert_eq!(
        grown > SLACK,
        grows.contains(&TARGET),
        "{name}: grew by {grown} bytes"
    );
}

#[test]
fn edits_that_replace_values() {
    let _alone = alone();
    for (name, grows, step) in STEPS {
        let mut m = NestedTestAllTypes::new();
        m.set_payload(payload(0));
        let mut parsed = NestedTestAllTypes::parse(&m.serialize().unwrap()).unwrap();
        check(name, grows, |i| step(m.as_mut(), i));
        check(name, grows, |i| step(parsed.as_mut(), i));
    }
}

#[test]
fn maps_that_replace_entries() {
    let _alone = alone();
    let mut m = TestMap::new();
    check("replace strings", C, |i| {
        m.map_int32_bytes_mut().insert(i % 5, TEXT.as_bytes());
        m.map_string_string_mut()
            .insert(format!("{TEXT}{}", i % 5).as_str(), TEXT);
    });
    check("insert and remove", C, |i| {
        m.map_int32_bytes_mut().insert(i, TEXT.as_bytes());
        m.map_int32_bytes_mut().remove(i - 5);
    });
    let mut m = TestMapWithMessages::new();
    check("replace messages", ARENAS, |i| {
        m.map_int32_all_types_mut().insert(i % 5, payload(i));
    });
    check("clear and fill", ARENAS, |i| {
        m.map_int32_all_types_mut().clear();
        m.map_int32_all_types_mut().insert(i, payload(i));
    });
}

#[test]
fn messages_that_are_used_again() {
    let _alone = alone();
    let mut m = NestedTestAllTypes::new();
    m.set_payload(payload(1));
    m.child_mut().set_payload(payload(2));
    let wire = m.serialize().unwrap();
    check("parse into an owned message", C, |i| {
        m.clear_and_parse(&wire).unwrap();
        m.child_mut().payload_mut().set_optional_int32(i);
    });
    check("parse through a proxy", ARENAS, |i| {
        m.as_mut().clear_and_parse(&wire).unwrap();
        m.child_mut().payload_mut().set_optional_int32(i);
    });
    // A fresh copy leaves the replaced values behind on every target.
    check("clone, edit and replace", NONE, |i| {
        let mut copy = m.clone();
        copy.set_payload(payload(i));
        m = copy;
    });
}

#[test]
fn messages_that_die_on_another_thread() {
    let _alone = alone();
    let mut m = NestedTestAllTypes::new();
    m.set_payload(payload(1));
    let wire = m.serialize().unwrap();
    let (send, receive) = std::sync::mpsc::sync_channel::<NestedTestAllTypes>(4);
    let (done, wait) = std::sync::mpsc::sync_channel::<()>(4);
    let end = std::thread::spawn(move || {
        for m in receive {
            drop(m);
            done.send(()).unwrap();
        }
    });
    check("parse here, drop there", NONE, |i| {
        let mut m = NestedTestAllTypes::parse(&wire).unwrap();
        m.payload_mut().set_optional_int32(i);
        send.send(m).unwrap();
        wait.recv().unwrap();
    });
    drop(send);
    end.join().unwrap();
}

/// A mebibyte of `unit`.
fn fill(unit: &[u8]) -> Vec<u8> {
    unit.repeat((1 << 20) / unit.len())
}

/// The most bytes held for each byte of a mebibyte of hostile input. Limits
/// are for Google's C kernel, the pbrs kernel, native bindings and the kernel
/// with fixed offsets, and sit a little above what each needs.
#[test]
fn hostile_input_has_a_price_limit() {
    let _alone = alone();
    let price = |name: &str, limits: [isize; 4], cost: isize| {
        let limit = limits[TARGET as usize];
        assert!(
            cost <= limit,
            "{name}: {cost} bytes for each byte, limit {limit}"
        );
        // A limit far above the truth would hide a regression.
        assert!(
            cost * 2 + 4 >= limit,
            "{name}: {cost} bytes for each byte, lower the limit from {limit}"
        );
    };
    let entries: Vec<u8> = (0..150_000_u32)
        .flat_map(|i| {
            [
                10,
                4,
                8,
                i as u8 | 128,
                (i >> 7) as u8 | 128,
                (i >> 14) as u8,
            ]
        })
        .collect();
    price(
        "empty messages",
        [40, 95, 42, 55],
        cost::<NestedTestAllTypes>(&fill(&[0x1a, 0]), |m| {
            m.repeated_child_mut().get_mut(0).unwrap().clear()
        }),
    );
    price(
        "empty large messages",
        [305, 95, 400, 140],
        cost::<test_parsing_merge::RepeatedFieldsGenerator>(&fill(&[0x1a, 0]), |m| {
            m.field3_mut().get_mut(0).unwrap().set_optional_int32(1)
        }),
    );
    price(
        "empty strings",
        [20, 18, 35, 12],
        cost::<TestAllTypes>(&fill(&[0xe2, 2, 0]), |m| m.repeated_string_mut().push("a")),
    );
    price(
        "numbers",
        [12, 11, 7, 8],
        cost::<TestAllTypes>(&fill(&[0x80, 2, 1]), |m| m.repeated_int64_mut().push(1)),
    );
    price(
        "packed numbers",
        [36, 35, 20, 30],
        cost::<TestPackedTypes>(
            &[&[0xda, 5, 0x80, 0x80, 0x40][..], &fill(&[1])].concat(),
            |m| m.packed_int64_mut().push(1),
        ),
    );
    price(
        "the same map entry",
        [13, 30, 1, 4],
        cost::<TestMap>(&fill(&[0x72, 0]), |m| {
            m.map_string_string_mut().insert("a", "b");
        }),
    );
    price(
        "map entries with messages",
        [115, 48, 235, 150],
        cost::<TestMapWithMessages>(&entries, |m| m.map_int32_all_types_mut().clear()),
    );
    price(
        "unknown fields",
        [5, 33, 33, 3],
        cost::<TestEmptyMessage>(&fill(&[8, 1]), |m| *m = m.clone()),
    );
    price(
        "changing oneof members",
        [3, 30, 1, 9],
        cost::<TestAllTypes>(&fill(&[0x82, 7, 0, 0x8a, 7, 0]), |m| m.set_oneof_uint32(1)),
    );
    price(
        "parts of one child",
        [1, 1, 1, 1],
        cost::<NestedTestAllTypes>(&fill(&[0x0a, 0]), |m| {
            m.child_mut().payload_mut().set_optional_int32(1)
        }),
    );
}
