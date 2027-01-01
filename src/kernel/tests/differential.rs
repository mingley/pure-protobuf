//! Random schemas and damaged input, compared with this crate's reflective
//! messages: what is accepted, the content, and what is written again.
use super::schema::{self, Schema};
use super::{Message, Rng, parse_all_with, scattered};
use crate::Serialize;
use crate::dynamic::{DynamicMessage, FieldValue, Value};
use crate::kernel::parse::Options;
use crate::kernel::spec::{Label, MessageSpec, Type};
use crate::kernel::table::Table;
use crate::kernel::{Failure, encode, merge};
use crate::wire::{self, FieldList, UnknownField};

/// Writes `m` in every way without help from the input, and checks that all
/// agree. Returns the bytes.
fn write_all(rng: &mut Rng, mut m: Message) -> Vec<u8> {
    let t = m.table();
    let (_, root) = m.edit();
    // SAFETY: the root has type `t` and one owner.
    unsafe {
        encode::forget_input(root, t);
        let out = m.encode().unwrap();
        assert_eq!(encode::encoded_len(root, t), Ok(out.len()));
        let mut buffer = Vec::with_capacity(rng.below(2 * out.len() + 10));
        buffer.extend(b"12345");
        encode::append(root, t, &mut buffer).unwrap();
        assert_eq!((&buffer[..5], &buffer[5..]), (&b"12345"[..], &out[..]));
        let split = rng.pick(&[1, 128, 200, 5000]);
        let segments = encode::to_segments(root, t, split).unwrap();
        assert_eq!(segments.len(), out.len());
        assert_eq!(segments.iter().collect::<Vec<_>>().concat(), out);
        out
    }
}

/// Where two messages differ.
///
/// A map entry with an unknown enum value is an unknown field as a whole. When
/// its bytes are written again, they are not the same: known fields go first and
/// once. Among the other unknown fields it goes to the front.
fn difference(a: &DynamicMessage, b: &DynamicMessage) -> Option<String> {
    let entry = |f: &UnknownField| match f {
        UnknownField::LengthDelimited { number, .. } => {
            a.descriptor().field(*number)?.is_map.then_some(*number)
        }
        _ => None,
    };
    let (u, v) = (&a.unknown_fields().fields, &b.unknown_fields().fields);
    let entries = |all: &FieldList| all.iter().filter_map(entry).collect::<Vec<_>>();
    let others = |all: &FieldList| {
        let others = all.iter().filter(|&f| entry(f).is_none());
        others.cloned().collect::<Vec<_>>()
    };
    if entries(u) != entries(v) || others(u) != others(v) {
        return Some(format!("unknown {u:?} != {v:?}"));
    }
    let child = |v: &FieldValue| match v {
        FieldValue::Singular(Value::Message(m)) => vec![m.clone()],
        FieldValue::Repeated(all) => all.iter().filter_map(message).collect(),
        FieldValue::Map(all) => all.values().filter_map(message).collect(),
        FieldValue::Singular(_) => Vec::new(),
    };
    let numbers = |m: &DynamicMessage| m.raw_fields().keys().copied().collect::<Vec<_>>();
    if numbers(a) != numbers(b) {
        return Some(format!("fields {:?} != {:?}", numbers(a), numbers(b)));
    }
    for ((number, x), y) in a.raw_fields().iter().zip(b.raw_fields().values()) {
        if x == y {
            continue;
        }
        let (c, d) = (child(x), child(y));
        if c.is_empty() || c.len() != d.len() {
            return Some(format!("{number}: {x:?} != {y:?}"));
        }
        // Reflection merges two values of one map entry after parsing both. If
        // the second one switched a oneof there and back, it does not notice.
        let merged = matches!(x, FieldValue::Map(_));
        if merged
            && c.iter()
                .any(|m| m.descriptor().oneofs.iter().any(|o| o.len() > 1))
        {
            continue;
        }
        let below = c.iter().zip(&d).find_map(|(c, d)| difference(c, d));
        if let Some(below) = below {
            return Some(format!("{number}: {below}"));
        }
    }
    None
}
fn message(v: &Value) -> Option<DynamicMessage> {
    if let Value::Message(m) = v {
        Some(m.clone())
    } else {
        None
    }
}

/// The fields of a message in the order of their numbers, and unknown ones last.
/// Those of a map entry stay, since their order counts.
fn sort(specs: &[MessageSpec], me: usize, wire: &[u8]) -> Vec<u8> {
    let maps = specs.iter().flat_map(|m| &m.fields);
    let is_entry = maps
        .into_iter()
        .any(|f| f.label == Label::Map && f.ty == Type::Message(me));
    let mut fields: Vec<(u32, Vec<u8>)> = Vec::new();
    for field in fields_of(wire) {
        let mut pos = 0;
        let (number, wire_type) = wire::decode_tag(field, &mut pos).unwrap();
        let known = specs[me].fields.iter().find(|f| f.number == number);
        let known = known.filter(|f| {
            let packed = wire_type == 2 && matches!(f.label, Label::Repeated | Label::Packed);
            schema::wire_type(f.ty) == wire_type || packed && schema::is_scalar(f.ty)
        });
        // One value that a closed enum does not have is an unknown field.
        let known = known.filter(|f| match &f.values {
            Some(values) if wire_type == 0 => {
                let v = wire::decode_varint(field, &mut { pos }).unwrap();
                values.contains(&(v as i32))
            }
            _ => true,
        });
        let mut bytes = field.to_vec();
        match known.map(|f| f.ty) {
            Some(Type::Message(i)) => {
                let body = sort(specs, i, wire::read_len_bytes(field, &mut pos).unwrap());
                bytes.splice(field.len() - body.len().., body);
            }
            Some(Type::Group(i)) => {
                let mut end = pos;
                loop {
                    let mut at = end;
                    let (number, wire_type) = wire::decode_tag(field, &mut at).unwrap();
                    if wire_type == 4 {
                        break;
                    }
                    wire::skip_field_with_number_and_depth(field, &mut at, number, wire_type, 0)
                        .unwrap();
                    end = at;
                }
                bytes.splice(pos..end, sort(specs, i, &field[pos..end]));
            }
            _ => {}
        }
        fields.push((known.map_or(u32::MAX, |f| f.number), bytes));
    }
    if !is_entry {
        fields.sort_by_key(|f| f.0);
    }
    fields.into_iter().flat_map(|f| f.1).collect()
}

fn has_map(m: &DynamicMessage) -> bool {
    m.raw_fields().values().any(|v| match v {
        FieldValue::Map(_) => true,
        FieldValue::Singular(v) => message(v).is_some_and(|m| has_map(&m)),
        FieldValue::Repeated(all) => all.iter().filter_map(message).any(|m| has_map(&m)),
    })
}

/// Whether some map entry has a field besides its key and its value. For this
/// crate's reflection it is an entry like others. Here and in upb it is not part
/// of the map: `tests::maps` checks that.
fn has_odd_entry(schema: &Schema, wire: &[u8]) -> bool {
    // (message type, fields)
    let mut todo = vec![(0, wire)];
    while let Some((me, wire)) = todo.pop() {
        let fields = &schema.specs[me].fields;
        for field in fields_of(wire) {
            let mut pos = 0;
            let Ok((number, wire_type)) = wire::decode_tag(field, &mut pos) else {
                continue;
            };
            let Some(f) = fields.iter().find(|f| f.number == number) else {
                continue;
            };
            let (child, body) = match (f.ty, wire_type) {
                (Type::Message(i), 2) => (i, wire::read_len_bytes(field, &mut pos).unwrap_or(&[])),
                (Type::Group(i), 3) => {
                    let mut end = Vec::new();
                    schema::tag(&mut end, number, 4);
                    (i, field[pos..].strip_suffix(&end[..]).unwrap_or(&[]))
                }
                _ => continue,
            };
            if f.label == Label::Map {
                let known = |field: &&[u8]| {
                    let tag = wire::decode_tag(field, &mut 0).unwrap_or_default();
                    let fields = &schema.specs[child].fields;
                    let mut fields = fields.iter().map(|f| (f.number, schema::wire_type(f.ty)));
                    fields.any(|f| f == tag)
                };
                if !fields_of(body).iter().all(known) {
                    return true;
                }
            }
            todo.push((child, body));
        }
    }
    false
}

/// Panics when a parser disagrees with the oracle.
fn check(rng: &mut Rng, schema: &Schema, wire: &[u8]) {
    // Reflection keeps an implicit zero that a merge brought. Writing drops it.
    let expected = schema
        .oracle(0, wire)
        .map(|m| schema.oracle(0, &m.serialize().unwrap()).unwrap());
    // SAFETY: the messages are dropped before the schema.
    let (t, extended) = unsafe { (schema.tables.get(0), schema.extended.get(0)) };
    let plain = check_table(rng, schema, wire, t, Options::default(), expected.as_ref());
    // SAFETY: as above. No parser keeps the registry.
    let registry = unsafe { &*std::ptr::from_ref(&schema.registry) };
    let options = Options {
        registry: Some(registry),
        ..Options::default()
    };
    let with = check_table(rng, schema, wire, extended, options, expected.as_ref());
    assert_eq!(plain, with, "with extensions");
}
fn check_table(
    rng: &mut Rng,
    schema: &Schema,
    wire: &[u8],
    t: &'static Table,
    options: Options,
    expected: Option<&DynamicMessage>,
) -> Result<(), Failure> {
    let mut rng2 = Rng(rng.next());
    let mut written: Option<Vec<u8>> = None;
    let result = parse_all_with(options, rng, t, wire, |how, m| {
        let Some(expected) = expected else { return };
        let direct = m.encode().unwrap();
        let out = write_all(&mut rng2, m.deep_clone());
        // SAFETY: the root is live.
        let copied = !unsafe { (*m.root()).src }.is_null();
        // An unchanged message is its input, if that has all fields in the form
        // in which they are written. Only their order can differ.
        if copied {
            assert_eq!(direct, wire);
        }
        let sorted = |wire: &[u8]| sort(&schema.specs, 0, wire);
        assert_eq!(sorted(&direct), sorted(&out), "copied, but not canonical");
        // And it is not encoded without need, except where the input was cut.
        if how == "copied" && !has_odd_entry(schema, wire) {
            assert_eq!(copied, sorted(wire) == sorted(&out), "copied: {copied}");
        }
        let mut compact = m.clone();
        compact.compact();
        drop(m);
        assert_eq!(write_all(&mut rng2, compact), out);
        // Every way to parse gives the same message. A large map can keep entries
        // that later ones replace, which depends on where the input was cut.
        let first = written.get_or_insert_with(|| out.clone());
        if *first != out {
            let [first, out] = [&first[..], &out].map(|wire| schema.oracle(0, wire).unwrap());
            assert!(has_map(&first));
            assert_eq!(difference(&first, &out), None);
        }
        if has_odd_entry(schema, &out) {
            return;
        }
        let again = schema.oracle(0, &out).expect("the output is valid");
        if let Some(what) = difference(&again, expected) {
            panic!("{what}\nwrote {out:02x?}");
        }
    });
    if let (Ok(()), Some(expected)) = (result, &expected) {
        if !has_odd_entry(schema, wire) {
            check_merge(rng, schema, wire, expected);
        }
    }
    // Entries that a later one with the same key replaces are still checked for
    // required fields, as in upb. Reflection has dropped them by then.
    // The same goes for entries that became unknown fields.
    let map = || expected.is_some_and(|m| has_map(m) || has_odd_entry(schema, wire));
    let replaced = result == Err(Failure::Incomplete) && map();
    assert!(
        result.is_ok() == expected.is_some() || replaced,
        "{result:?}"
    );
    result
}

/// Merges the messages of two halves of the input, which means the same as one
/// parse. One of them can have changed since, and be shared.
fn check_merge(rng: &mut Rng, schema: &Schema, wire: &[u8], expected: &DynamicMessage) {
    // SAFETY: the messages are dropped before the schema.
    let t = unsafe { schema.tables.get(0) };
    let fields = fields_of(wire);
    let (first, second) = fields.split_at(rng.below(fields.len() + 1));
    let options = Options {
        partial: true,
        ..Options::default()
    };
    let parse = |fields: &[&[u8]]| Message::parse(t, &fields.concat(), options);
    let (Ok(mut to), Ok(mut from)) = (parse(first), parse(second)) else {
        panic!("both halves are valid");
    };
    if rng.one_in(2) {
        from = from.deep_clone();
    }
    if rng.one_in(2) {
        from.compact();
    }
    // SAFETY: the root is live.
    let write = |m: &Message| unsafe { encode::to_vec_partial(m.root(), t) };
    // SAFETY: the roots are live.
    if !unsafe { merge::is_plain(to.root(), from.root(), t) } {
        return;
    }
    let shared = rng.one_in(2).then(|| [to.clone(), from.clone()]);
    let before = shared.iter().flatten().map(write).collect::<Vec<_>>();
    let (h, m) = to.edit();
    // SAFETY: both have one owner now, and `give` ends the use of `from`.
    unsafe {
        let from = from.give(h);
        merge::merge(h, m, from, t, true);
    }
    let after = shared.iter().flatten().map(write).collect::<Vec<_>>();
    assert!(before == after, "a merge changed a shared message");
    to.compact();
    let out = write_all(rng, to);
    let again = schema.oracle(0, &out).expect("the output is valid");
    if let Some(what) = difference(&again, expected) {
        panic!("merge: {what}\nwrote {out:02x?}");
    }
}

/// Removes fields and bytes from a failing input as long as it still fails.
fn shrink(wire: Vec<u8>, tries: &mut usize, fails: &dyn Fn(&[u8]) -> bool) -> Vec<u8> {
    let mut parts = split(&wire);
    let mut step = parts.len();
    while step > 0 && *tries > 0 {
        let mut at = 0;
        while at < parts.len() && *tries > 0 {
            *tries -= 1;
            let mut less = parts.clone();
            less.drain(at..(at + step).min(parts.len()));
            if fails(&less.concat()) {
                parts = less
            } else {
                at += step
            }
        }
        step /= 2;
    }
    for i in 0..parts.len() {
        let mut pos = 0;
        let Ok((number, wire_type)) = wire::decode_tag(&parts[i], &mut pos) else {
            continue;
        };
        let mut end = Vec::new();
        let field = parts[i].clone();
        let body = match wire_type {
            2 => wire::read_len_bytes(&field, &mut pos).unwrap_or(&[]),
            3 => {
                schema::tag(&mut end, number, 4);
                field[pos..].strip_suffix(&end[..]).unwrap_or(&[])
            }
            _ => continue,
        };
        let around = |body: &[u8]| {
            let mut field = Vec::new();
            schema::tag(&mut field, number, wire_type);
            if wire_type == 2 {
                schema::varint(&mut field, body.len() as u64);
            }
            [&field, body, &end].concat()
        };
        let with =
            |body: &[u8]| [parts[..i].concat(), around(body), parts[i + 1..].concat()].concat();
        if fails(&with(body)) {
            let body = shrink(body.to_vec(), tries, &|body| fails(&with(body)));
            parts[i] = around(&body);
        }
    }
    parts.concat()
}
fn split(wire: &[u8]) -> Vec<Vec<u8>> {
    fields_of(wire).into_iter().map(<[u8]>::to_vec).collect()
}
/// The fields of a message, or single bytes where it has none.
fn fields_of(mut wire: &[u8]) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    while !wire.is_empty() {
        let mut pos = 0;
        let field = wire::decode_tag(wire, &mut pos);
        let end = field.and_then(|(number, wire_type)| {
            wire::skip_field_with_number_and_depth(wire, &mut pos, number, wire_type, 0)
        });
        let (part, rest) = wire.split_at(if end.is_ok() { pos.min(wire.len()) } else { 1 });
        parts.push(part);
        wire = rest;
    }
    parts
}

fn round(rng: &mut Rng, schema: &Schema, inputs: usize) {
    for size in 0..inputs {
        // Small inputs come first, since their failures are easy to read.
        let mut wire = schema::input(rng, &schema.specs, 0, 0, 2 + size / 2, &mut 400);
        if !rng.one_in(3) {
            schema::mutate(rng, &mut wire);
        }
        let seed = rng.next();
        let run = || check(&mut Rng(seed), schema, &wire);
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err() {
            let fails = |wire: &[u8]| {
                let run = || check(&mut Rng(seed), schema, wire);
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err()
            };
            let wire = shrink(wire, &mut 5000, &fails);
            let numbers: Vec<_> = schema.specs.iter().map(|m| m.fields.len()).collect();
            eprintln!("smallest input {wire:02x?}, fields {numbers:?}");
            for at in 0..wire.len() {
                let Ok((number, _)) = wire::decode_tag(&wire, &mut { at }) else {
                    continue;
                };
                for (i, m) in schema.specs.iter().enumerate() {
                    if let Some(f) = m.fields.iter().find(|f| f.number == number) {
                        eprintln!("byte {at} in {i}: {f:?}");
                    }
                }
            }
            check(&mut Rng(seed), schema, &wire);
        }
    }
}

/// One input for one of 256 schemas. Every choice comes from the fuzzer.
#[cfg(fuzzing)]
pub(super) fn any(rng: &mut Rng) {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    thread_local! {
        static SCHEMAS: RefCell<HashMap<u64, Rc<Schema>>> =
            RefCell::default();
    }
    let seed = rng.below(256) as u64;
    let new = || {
        let specs = super::fuzz::without(|| schema::random(&mut Rng(seed)));
        Rc::new(Schema::new(specs))
    };
    let schema = SCHEMAS.with_borrow_mut(|all| all.entry(seed).or_insert_with(new).clone());
    let mut wire = match rng.below(3) {
        // The bytes themselves, with the choices of `check` drawn at random.
        0 => super::fuzz::rest(),
        _ => schema::input(rng, &schema.specs, 0, 0, 20, &mut 100),
    };
    if rng.one_in(2) {
        schema::mutate(rng, &mut wire);
    }
    check(rng, &schema, &wire);
}

#[test]
fn agrees_with_reflection() {
    let (schemas, inputs) = if cfg!(miri) { (5, 2) } else { (250, 60) };
    let seed = std::env::var("KERNEL_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let mut rng = Rng(seed);
    for i in 0..schemas {
        let schema = Schema::new(schema::random(&mut rng));
        scattered(i % 2 == 1, || round(&mut rng, &schema, inputs));
    }
}
