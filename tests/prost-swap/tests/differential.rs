//! Runs `FastMessage` and `prost::Message` on the same inputs and requires the
//! same decision, the same value and the same bytes.
//!
//! `PROST_SWAP_ROUNDS` sets how many inputs each type gets per test, and
//! `PROST_SWAP_SEED` changes them.

use prost_swap::cases::{CASES, default_values, rounds, seed};
use prost_swap::check::{Case, compare, frames, same_encoding};
use prost_swap::wire::{Rng, Schema, Style, mutate, padded_varint, varint};
use prost_swap::{SCHEMA, hashed, ordered};
use protobuf_tonic::FastMessage;

/// Runs every type on random input. Returns how much Prost accepted, in
/// percent, so that each test can show that it exercises what it claims to.
fn random(test: &str, style: &Style, change: impl Fn(&mut Vec<u8>, &mut Rng)) -> u64 {
    let schema = Schema::new(SCHEMA);
    let mut rng = Rng::named(seed(), test);
    let (mut accepted, mut total) = (0, 0);
    for case in CASES {
        for round in 0..rounds() {
            let style = Style {
                // Some sparse messages, some full, and some large.
                density: [style.density, 10, 95][round as usize % 3],
                budget: if round % 16 == 15 {
                    style.budget * 6
                } else {
                    style.budget
                },
                ..style.clone()
            };
            let mut wire = schema.message(case.name, &style, &mut rng);
            change(&mut wire, &mut rng);
            accepted += u64::from(case.run(&wire));
            total += 1;
        }
    }
    let percent = accepted * 100 / total;
    println!("{test}: {total} inputs, prost accepted {percent}%");
    percent
}

#[test]
fn default_values_encode_alike() {
    default_values().unwrap();
}

/// Tonic hands a decoder views of one receive buffer, and an encoder a buffer
/// that other messages share.
#[test]
fn messages_in_tonic_streams() {
    let schema = Schema::new(SCHEMA);
    let mut rng = Rng::named(seed(), "frames");
    for case in CASES {
        for round in 0..rounds().div_ceil(4) {
            let mut messages: Vec<Vec<u8>> = (0..1 + rng.below(6))
                .map(|_| {
                    let style = if rng.percent(50) {
                        &Style::VALID
                    } else {
                        &MERGED
                    };
                    schema.message(case.name, style, &mut rng)
                })
                .collect();
            if round % 3 == 0 {
                let last = messages.len() - 1;
                mutate(&mut messages[last], &mut rng);
            }
            // Pieces of the body arrive one byte, a few bytes or all at once.
            let piece = [1, 7, 100, 5000, usize::MAX][rng.below(5)];
            if let Err(why) = (case.frames)(&messages, piece) {
                panic!("{} ({}), pieces of {piece}: {why}", case.name, case.variant);
            }
        }
    }
}

#[test]
fn every_message_in_the_schemas_is_tested() {
    let schema = Schema::new(SCHEMA);
    for package in ["swap.v1.", "legacy.v1.", "records.", "cases."] {
        for name in schema.names(package) {
            assert!(
                CASES.iter().any(|case| case.name == name),
                "{name} has no case"
            );
        }
    }
}

#[test]
fn valid_messages() {
    assert_eq!(random("valid", &Style::VALID, |_, _| {}), 100);
}

const MERGED: Style = Style {
    again: 40,
    shuffle: true,
    repack: true,
    unknown: 50,
    ..Style::VALID
};

#[test]
fn reordered_repeated_split_and_unknown_fields() {
    assert_eq!(random("merged", &MERGED, |_, _| {}), 100);
}

#[test]
fn overlong_and_wide_varints() {
    let style = Style {
        overlong: 30,
        wide: 30,
        ..MERGED
    };
    assert_eq!(random("overlong", &style, |_, _| {}), 100);
}

#[test]
fn invalid_utf8() {
    let style = Style {
        bad_utf8: 15,
        ..MERGED
    };
    let accepted = random("utf8", &style, |_, _| {});
    assert!((20..95).contains(&accepted), "{accepted}");
}

#[test]
fn wrong_wire_types() {
    let style = Style {
        wrong_type: 3,
        budget: 60,
        ..MERGED
    };
    let accepted = random("wire types", &style, |_, _| {});
    assert!((5..95).contains(&accepted), "{accepted}");
}

#[test]
fn wrong_lengths_and_group_ends() {
    let style = Style {
        damage: 4,
        budget: 60,
        ..MERGED
    };
    let accepted = random("damage", &style, |_, _| {});
    assert!((5..95).contains(&accepted), "{accepted}");
}

#[test]
fn changed_bytes() {
    let style = Style {
        overlong: 5,
        budget: 60,
        ..MERGED
    };
    let accepted = random("changed", &style, mutate);
    assert!((2..95).contains(&accepted), "{accepted}");
}

#[test]
fn truncated_at_every_offset() {
    let schema = Schema::new(SCHEMA);
    let mut rng = Rng::named(seed(), "truncated");
    let style = Style {
        overlong: 10,
        budget: 24,
        ..MERGED
    };
    for case in CASES {
        for _ in 0..rounds().div_ceil(20) {
            let wire = schema.message(case.name, &style, &mut rng);
            for end in 0..wire.len().min(600) {
                case.run(&wire[..end]);
            }
        }
    }
}

fn raw(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn key(number: u32, wire_type: u32) -> Vec<u8> {
    let mut out = Vec::new();
    varint(u64::from(number << 3 | wire_type), &mut out);
    out
}

fn field(number: u32, body: &[u8]) -> Vec<u8> {
    let mut out = key(number, 2);
    varint(body.len() as u64, &mut out);
    out.extend_from_slice(body);
    out
}

#[test]
fn invalid_keys_in_every_position() {
    let mut keys: Vec<Vec<u8>> = vec![
        vec![],
        vec![0], // tag zero, each wire type
        vec![0x01],
        vec![0x02, 0],
        vec![0x03],
        vec![0x04],
        vec![0x05],
        vec![0x80, 0], // tag zero, overlong
        vec![0x0c],    // an end without a start
        vec![0x0e],    // wire types that do not exist
        vec![0x0f],
        vec![0x80], // cut varints
        vec![0xff; 9],
        vec![0xff; 10],
        vec![0xff; 11],
        vec![0x80; 12],
    ];
    // Field numbers past the limit, and keys past 32 bits that would wrap to
    // field 1.
    for value in [
        u64::from(u32::MAX),
        1 << 32,
        (1 << 32) | 8,
        (1 << 35) | 10,
        1 << 63,
        u64::MAX,
    ] {
        let mut out = Vec::new();
        varint(value, &mut out);
        out.extend_from_slice(&[0, 0, 0, 0]);
        keys.push(out);
    }
    // Every overlong length for the keys of fields 1 and 2000.
    for number in [1, 2000] {
        for len in 1..=11 {
            let mut out = Vec::new();
            padded_varint(u64::from(number << 3 | 2_u32), len, &mut out);
            out.push(0);
            keys.push(out);
        }
    }
    let schema = Schema::new(SCHEMA);
    let mut rng = Rng::new(7);
    for case in CASES {
        let valid = schema.message(
            case.name,
            &Style {
                budget: 10,
                ..Style::VALID
            },
            &mut rng,
        );
        for bad in &keys {
            case.run(bad);
            case.run(&raw(&[bad, &valid]));
            case.run(&raw(&[&valid, bad]));
            for number in [1, 2, 6, 17, 18, 9999] {
                case.run(&field(number, bad));
                case.run(&raw(&[&key(number, 3), bad, &key(number, 4)]));
            }
        }
    }
}

#[test]
fn every_varint_length_for_every_scalar() {
    let values = [
        0,
        1,
        0x7f,
        0x80,
        0x3fff,
        0x4000,
        u64::from(u32::MAX),
        1 << 32,
        1 << 63,
        u64::MAX,
    ];
    let mut bodies = Vec::new();
    for value in values {
        for len in 1..=11 {
            let mut body = Vec::new();
            padded_varint(value, len, &mut body);
            bodies.push(body);
        }
    }
    // The tenth byte holds one bit. More would not fit in 64.
    for last in [2, 3, 0x40, 0x7f] {
        for rest in [0x80, 0xff] {
            bodies.push(raw(&[&[rest; 9], &[last]]));
        }
    }
    for case in CASES {
        if ![
            "Singular", "Explicit", "Packed", "Unpacked", "Maps", "Choice", "Lists", "Defaults",
        ]
        .iter()
        .any(|name| case.name.ends_with(name))
        {
            continue;
        }
        for number in 1..=40 {
            for body in &bodies {
                case.run(&raw(&[&key(number, 0), body]));
                // A packed run, then a valid field for a bad length to eat.
                for before in [1, 37] {
                    let run = raw(&[&vec![1; before], body, &[2]]);
                    case.run(&raw(&[&field(number, &run), &key(number, 0), &[1]]));
                    for cut in before..=run.len() {
                        case.run(&raw(&[&field(number, &run[..cut]), &[0x80, 0x01, 0x05]]));
                    }
                }
                // A map entry with this value, and one with this key.
                case.run(&field(number, &raw(&[&key(2, 0), body])));
                case.run(&field(number, &raw(&[&key(1, 0), body])));
            }
            for len in 0..=33 {
                case.run(&field(number, &vec![0x41; len]));
                case.run(&field(number, &vec![0xc3; len]));
            }
        }
    }
}

fn group(number: u32, body: &[u8]) -> Vec<u8> {
    raw(&[&key(number, 3), body, &key(number, 4)])
}

#[test]
fn recursion_limit() {
    type Wrap = fn(Vec<u8>) -> Vec<u8>;
    // Each path repeats the first wrapper and applies the second one once.
    let paths: &[(&str, &str, Wrap, Wrap)] = &[
        ("swap.v1.Tree", "message", |b| field(2, &b), |b| b),
        ("swap.v1.Tree", "repeated", |b| field(3, &b), |b| b),
        (
            "swap.v1.Tree",
            "map value",
            |b| field(4, &field(2, &b)),
            |b| b,
        ),
        ("swap.v1.Tree", "oneof", |b| field(5, &b), |b| b),
        (
            "swap.v1.Tree",
            "alternating",
            |b| field(5, &field(4, &field(2, &b))),
            |b| b,
        ),
        ("swap.v1.Tree", "unknown group", |b| group(90, &b), |b| b),
        (
            "swap.v1.Tree",
            "unknown group in a child",
            |b| group(90, &b),
            |b| field(2, &b),
        ),
        (
            "swap.v1.Tree",
            "unknown group in an item",
            |b| group(90, &b),
            |b| field(3, &b),
        ),
        (
            "swap.v1.Tree",
            "unknown group in a oneof",
            |b| group(90, &b),
            |b| field(5, &b),
        ),
        (
            "swap.v1.Tree",
            "unknown group in a map entry",
            |b| group(90, &b),
            |b| field(4, &b),
        ),
        (
            "swap.v1.Tree",
            "unknown group in a map value",
            |b| group(90, &b),
            |b| field(4, &field(2, &b)),
        ),
        (
            "swap.v1.Maps",
            "map value",
            |b| field(31, &field(2, &b)),
            |b| b,
        ),
        ("swap.v1.Choice", "boxed oneof", |b| field(20, &b), |b| b),
        ("swap.v1.Everything", "message", |b| field(12, &b), |b| b),
        (
            "swap.v1.Foreign",
            "foreign child",
            |b| field(3, &b),
            |b| field(6, &b),
        ),
        (
            "swap.v1.Foreign",
            "foreign item",
            |b| field(3, &b),
            |b| field(7, &b),
        ),
        (
            "swap.v1.Foreign",
            "foreign oneof",
            |b| field(3, &b),
            |b| field(5, &b),
        ),
        (
            "swap.v1.WellKnown",
            "json list",
            |b| field(6, &field(1, &b)),
            |b| field(5, &b),
        ),
        (
            "legacy.v1.Groups",
            "group",
            |b| group(2, &field(2, &b)),
            |b| b,
        ),
        ("legacy.v1.Groups", "message", |b| field(6, &b), |b| b),
        (
            "legacy.v1.Groups",
            "map value",
            |b| field(7, &field(2, &b)),
            |b| b,
        ),
        (
            "legacy.v1.Groups",
            "unknown group in a group",
            |b| group(90, &b),
            |b| group(1, &b),
        ),
        ("cases.Node", "message", |b| field(2, &b), |b| b),
        ("cases.Empty", "unknown group", |b| group(1, &b), |b| b),
        (
            "cases.Rpc",
            "unknown group in a child",
            |b| group(77, &b),
            |b| field(5, &b),
        ),
    ];
    // A leaf that is read, skipped as a scalar, or skipped as an empty group.
    let leaves: [Vec<u8>; 4] = [
        vec![],
        vec![0x08, 1],
        raw(&[&key(70, 0), &[1]]),
        group(70, &[]),
    ];
    for (name, path, wrap, finish) in paths {
        for case in CASES.iter().filter(|case| case.name == *name) {
            for leaf in &leaves {
                let nest = |levels| finish((0..levels).fold(leaf.clone(), |inner, _| wrap(inner)));
                // The limit is 100 levels, and a wrapper is up to four of them.
                for levels in (0..55).chain(90..110) {
                    case.run(&nest(levels));
                }
                // The sweep must cross the limit, or it shows nothing.
                assert!(!case.run(&nest(110)), "{name} {path}");
                assert!(
                    leaf.first() == Some(&8) || case.run(&nest(3)),
                    "{name} {path}"
                );
                case.run(&nest(1000));
            }
        }
    }
}

#[test]
fn types_without_generated_code() {
    macro_rules! foreign {
        ($($name:literal $type:ty,)+) => {
            [$(Case { name: $name, variant: "prost",
                check: compare::<$type, $type>,
                frames: frames::<$type>,
            }),+]
        };
    }
    let cases = foreign! {
        "google.protobuf.Empty" (),
        "google.protobuf.BoolValue" bool,
        "google.protobuf.Int32Value" i32,
        "google.protobuf.Int64Value" i64,
        "google.protobuf.UInt32Value" u32,
        "google.protobuf.UInt64Value" u64,
        "google.protobuf.FloatValue" f32,
        "google.protobuf.DoubleValue" f64,
        "google.protobuf.StringValue" String,
        "google.protobuf.BytesValue" Vec<u8>,
        "google.protobuf.BytesValue" bytes::Bytes,
        "google.protobuf.Timestamp" prost_types::Timestamp,
        "google.protobuf.Duration" prost_types::Duration,
        "google.protobuf.Any" prost_types::Any,
        "google.protobuf.Struct" prost_types::Struct,
        "google.protobuf.Value" prost_types::Value,
        "google.protobuf.ListValue" prost_types::ListValue,
        "google.protobuf.FieldMask" prost_types::FieldMask,
    };
    let schema = Schema::new(SCHEMA);
    let mut rng = Rng::new(11);
    for case in &cases {
        for _ in 0..rounds() {
            let mut wire = schema.message(case.name, &MERGED, &mut rng);
            assert!(case.run(&wire));
            mutate(&mut wire, &mut rng);
            case.run(&wire);
        }
    }
}

/// Values that decoding cannot produce, or that are easier to read as code.
#[test]
fn values_built_in_code() {
    use hashed::{legacy, swap};
    let check = |result: Result<(), String>| result.unwrap();
    check(same_encoding(&swap::Singular {
        f_double: -0.0,
        f_float: -0.0,
        ..Default::default()
    }));
    check(same_encoding(&swap::Explicit {
        f_double: Some(-0.0),
        f_color: Some(-5),
        ..Default::default()
    }));
    check(same_encoding(&legacy::Defaults {
        f_int32: Some(0),
        required_default: 42,
        ..Default::default()
    }));
    // Empty children still take a key and a length.
    check(same_encoding(&swap::Everything {
        singular: Some(swap::Singular::default()),
        empties: vec![swap::Empty {}; 300],
        strings: vec![String::new(); 3],
        blobs: vec![vec![0; 70_000], vec![]],
        ..Default::default()
    }));
    // A length prefix can change size when a child crosses 127 or 16383 bytes.
    for len in (120..135).chain(16_375..16_390) {
        let small = swap::Small {
            id: 1,
            name: "x".repeat(len),
        };
        let singular = swap::Singular {
            small: Some(small),
            ..Default::default()
        };
        check(same_encoding(&swap::Everything {
            singular: Some(singular),
            ..Default::default()
        }));
    }
    // Encoding has no recursion limit.
    let mut tree = swap::Tree::default();
    for n in 0..300 {
        tree = swap::Tree {
            n,
            left: Some(Box::new(tree)),
            ..Default::default()
        };
    }
    check(same_encoding(&tree));
}

/// Large packed fields take different paths than short ones.
#[test]
fn long_packed_fields() {
    let mut rng = Rng::new(3);
    for case in CASES
        .iter()
        .filter(|c| c.name.ends_with("acked") || c.name.ends_with("Lists"))
    {
        for number in 1..=16 {
            for len in [1000, 1001, 4096, 20_003] {
                let mut body: Vec<u8> = (0..len).map(|_| rng.next() as u8 & 0x7f).collect();
                case.run(&field(number, &body));
                for byte in body.iter_mut().step_by(3) {
                    *byte |= 0x80;
                }
                *body.last_mut().expect("not empty") = 1;
                case.run(&raw(&[&field(number, &body), &field(number, &body)]));

                // Varints of every length, then one that is too large.
                let mut body = Vec::new();
                while body.len() < len {
                    let value = rng.next() >> rng.below(64);
                    let padding = if rng.percent(5) { rng.below(11) } else { 1 };
                    padded_varint(value, padding, &mut body);
                }
                case.run(&field(number, &body));
                let at = rng.below(body.len());
                body.splice(at..at, [0xff; 10]);
                case.run(&field(number, &body));
            }
        }
    }
}

/// `Bytes` fields may share the input, and must keep it alive.
#[test]
fn bytes_fields_outlive_the_input() {
    let payload = vec![7; 4096];
    let wire = field(15, &payload);
    let input = bytes::Bytes::from(wire);
    let message = ordered::swap::Singular::fast_decode(input.clone()).unwrap();
    drop(input);
    assert_eq!(message.f_bytes, payload);
}
