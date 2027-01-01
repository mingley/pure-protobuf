//! Input in two parts, cut at every place. A message whose bytes are not in one
//! piece must not be written by a copy of them.
use super::schema::{tag, varint};
use super::*;
use crate::kernel::extension::Registry;
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};

fn block(number: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    tag(&mut out, number, 2);
    varint(&mut out, body.len() as u64);
    out.extend(body);
    out
}

/// Parses `wire` in two parts that have nothing behind them. The first is long
/// enough to be parsed in place.
fn each_cut(t: &'static Table, options: Options, wire: &[u8], want: &[u8]) {
    for at in 60..=wire.len() {
        let (a, b) = wire.split_at(at);
        let parts = [a, b].map(|part| Bytes::from(part.to_vec().into_boxed_slice()));
        let message = Message::parse_pinned(t, parts.to_vec(), options).unwrap();
        assert_eq!(message.encode().unwrap(), want, "cut at {at}");
        assert_eq!(message.deep_clone().encode().unwrap(), want, "cut at {at}");
    }
}

/// Type 0 has a string (1) and a child of type 0 (2). Type 1 is a MessageSet,
/// which type 0 has as field 3. Extensions of type 0 are strings (100) and
/// numbers (101). An item of the MessageSet is of type 0.
#[test]
fn a_message_in_two_parts_forgets_its_input() {
    let field = FieldSpec::new;
    let one = |f| MessageSpec { fields: vec![f] };
    let mut set = TableSet::new(&[
        MessageSpec {
            fields: vec![
                field(1, Type::String, Label::Optional),
                field(2, Type::Message(0), Label::Optional),
                field(3, Type::Message(1), Label::Optional),
            ],
        },
        MessageSpec::default(),
        one(field(100, Type::String, Label::Optional)),
        one(field(101, Type::Fixed32, Label::Packed)),
        one(field(1000, Type::Message(0), Label::Optional)),
    ])
    .unwrap();
    set.set_message_set(1);
    // SAFETY: the messages go before the set and the registry.
    let table = |i| unsafe { set.get(i) };
    let mut registry = Registry::new();
    for (of, holder) in [(0, 2), (0, 3), (1, 4)] {
        assert!(registry.add(table(of), table(holder)));
    }
    let options = Options {
        // SAFETY: as above.
        registry: Some(unsafe { &*std::ptr::from_ref(&registry) }),
        ..Options::default()
    };
    let first = block(1, &[b'a'; 60]);
    // The last field of a child is an extension.
    for extension in [block(100, &[b'x'; 90]), block(101, &[7; 80])] {
        let wire = [first.clone(), block(2, &extension)].concat();
        each_cut(table(0), options, &wire, &wire);
    }
    // The last item of a MessageSet has no message, so it means nothing. Or it
    // has other fields behind the message, or an empty one.
    let long = block(9, &[7; 90]);
    let item = |body: &[u8]| [&[0x0b, 0x10, 0xe8, 7][..], body, &[0x0c]].concat();
    let text = block(3, &block(1, b"text"));
    for (written, read) in [
        (item(&long), vec![]),
        (item(&[&text[..], &long].concat()), item(&text)),
        (
            item(&[&long[..], &block(3, &[])].concat()),
            item(&block(3, &[])),
        ),
    ] {
        let wire = [first.clone(), block(3, &written)].concat();
        let want = [first.clone(), block(3, &read)].concat();
        for at in 60..=wire.len() {
            let (a, b) = wire.split_at(at);
            let parts = [a, b].map(|part| Bytes::from(part.to_vec().into_boxed_slice()));
            let message = Message::parse_pinned(table(0), parts.to_vec(), options).unwrap();
            let out = message.encode().unwrap();
            assert!(out == wire || out == want, "cut at {at}: {out:02x?}");
            assert_eq!(message.deep_clone().encode().unwrap(), want, "cut at {at}");
        }
    }
}
