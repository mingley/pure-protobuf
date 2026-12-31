//! Schema names that match Rust's prelude are used as they are.
use googletest::prelude::*;
use parity_std_names_rust_proto as names;
use protobuf::prelude::*;
use protobuf::proto;

#[gtest]
fn prelude_names_are_not_renamed() {
    let msg = proto!(names::Uses {
        f1: names::Option { id: 1 },
        f7: names::Vec { id: 2 },
        options: [names::Option { id: 3 }, __ { id: 4 }],
        vecs: [("a", names::Vec { id: 5 })],
        result: names::Result { id: 6 },
        kinds: [names::kind::Box::One],
    });
    let msg = names::Uses::parse(&msg.serialize().unwrap()).unwrap();
    assert_that!(msg.f1().id(), eq(1));
    assert_that!(msg.f7().id(), eq(2));
    assert_that!(msg.options().get(1).unwrap().id(), eq(4));
    assert_that!(msg.vecs().get("a").unwrap().id(), eq(5));
    assert_that!(matches!(msg.pick(), names::uses::PickOneof::Result(r) if r.id() == 6), eq(true));
    assert_that!(msg.kinds().get(0), some(eq(names::kind::Box::One)));

    // A nested message hides the one of the same name in the package.
    let nested = proto!(names::kind::Self_ {
        option: names::kind::Option { name: "inner" },
        data: b"x",
    });
    assert_that!(nested.option().name(), eq("inner"));
    assert_that!(names::Value::new().id(), eq(0));
    assert_that!(names::Type::new().id(), eq(0));
}
