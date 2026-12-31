//! Writes random wire bytes for a message described by a descriptor set.

use prost::Message;
use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{DescriptorProto, FileDescriptorSet};
use std::collections::HashMap;

/// SplitMix64. The same seed gives the same inputs on every machine.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// Derives a generator from a test's name so tests do not share inputs.
    pub fn named(seed: u64, name: &str) -> Self {
        let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        Self(seed ^ hash)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn percent(&mut self, chance: u8) -> bool {
        self.next() % 100 < u64::from(chance)
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

struct Field {
    number: u32,
    kind: Type,
    repeated: bool,
    packed: bool,
    child: Option<usize>,
}

/// Messages by name, with the fields of each.
pub struct Schema {
    names: HashMap<String, usize>,
    messages: Vec<Vec<Field>>,
}

impl Schema {
    /// Reads a serialized `FileDescriptorSet` that includes its imports.
    pub fn new(set: &[u8]) -> Self {
        let set = FileDescriptorSet::decode(set).expect("valid descriptor set");
        let mut all = Vec::new();
        for file in &set.file {
            let proto3 = file.syntax() == "proto3";
            for message in &file.message_type {
                collect(&format!(".{}", file.package()), message, proto3, &mut all);
            }
        }
        let names: HashMap<_, _> = all
            .iter()
            .enumerate()
            .map(|(index, (name, ..))| (name[1..].to_owned(), index))
            .collect();
        let messages = all
            .iter()
            .map(|(_, message, proto3)| {
                message
                    .field
                    .iter()
                    .map(|field| Field {
                        number: u32::try_from(field.number()).expect("positive number"),
                        kind: field.r#type(),
                        repeated: field.label() == Label::Repeated,
                        packed: field
                            .options
                            .as_ref()
                            .and_then(|options| options.packed)
                            .unwrap_or(*proto3),
                        child: matches!(field.r#type(), Type::Message | Type::Group)
                            .then(|| names[&field.type_name()[1..]]),
                    })
                    .collect()
            })
            .collect();
        Self { names, messages }
    }

    /// Every message name in `package`, except map entries' own names.
    pub fn names(&self, package: &str) -> Vec<&str> {
        let mut names: Vec<_> = self
            .names
            .keys()
            .map(String::as_str)
            .filter(|name| name.starts_with(package) && !name.ends_with("Entry"))
            .collect();
        names.sort_unstable();
        names
    }

    /// Random bytes for the message called `name`.
    pub fn message(&self, name: &str, style: &Style, rng: &mut Rng) -> Vec<u8> {
        let mut budget = style.budget;
        self.write(self.names[name], style, rng, 0, &mut budget)
    }

    fn write(
        &self,
        index: usize,
        style: &Style,
        rng: &mut Rng,
        depth: usize,
        budget: &mut usize,
    ) -> Vec<u8> {
        let mut chunks = Vec::new();
        for field in &self.messages[index] {
            if *budget == 0 || !rng.percent(style.density) {
                continue;
            }
            // Recursive messages would otherwise grow without end.
            if field.child.is_some() && depth > 5 {
                continue;
            }
            let count = if field.repeated {
                if rng.percent(5) {
                    20 + rng.below(40)
                } else {
                    1 + rng.below(5)
                }
            } else if rng.percent(style.again) {
                2 + rng.below(2)
            } else {
                1
            };
            let count = count.min(*budget);
            *budget -= count;
            self.field(field, count, style, rng, depth, budget, &mut chunks);
        }
        if style.unknown > 0 {
            for _ in 0..rng.below(4) {
                if rng.percent(style.unknown) {
                    let mut chunk = Vec::new();
                    unknown(style, rng, 0, &mut chunk);
                    chunks.push(chunk);
                }
            }
        }
        if style.shuffle {
            rng.shuffle(&mut chunks);
        }
        chunks.concat()
    }

    #[allow(clippy::too_many_arguments, reason = "the recursion's whole state")]
    fn field(
        &self,
        field: &Field,
        count: usize,
        style: &Style,
        rng: &mut Rng,
        depth: usize,
        budget: &mut usize,
        chunks: &mut Vec<Vec<u8>>,
    ) {
        let packable = field.repeated
            && !matches!(
                field.kind,
                Type::String | Type::Bytes | Type::Message | Type::Group
            );
        let mut left = count;
        while left > 0 {
            let mut chunk = Vec::new();
            let packed = packable
                && if style.repack {
                    rng.percent(50)
                } else {
                    field.packed
                };
            if packed {
                let run = if style.repack {
                    1 + rng.below(left)
                } else {
                    left
                };
                let mut body = Vec::new();
                for _ in 0..run {
                    scalar(field.kind, style, rng, &mut body);
                }
                if rng.percent(style.damage) {
                    body.truncate(rng.below(body.len() + 1));
                }
                key(field.number, 2, style, rng, &mut chunk);
                delimited(&body, style, rng, &mut chunk);
                left -= run;
            } else if rng.percent(style.wrong_type) {
                let wire_type = rng.pick(&[0, 1, 2, 3, 4, 5, 6, 7]);
                key(field.number, wire_type, style, rng, &mut chunk);
                payload(wire_type, field.number, style, rng, 0, &mut chunk);
                left -= 1;
            } else {
                match (field.kind, field.child) {
                    (Type::Group, Some(child)) => {
                        key(field.number, 3, style, rng, &mut chunk);
                        chunk.extend(self.write(child, style, rng, depth + 1, budget));
                        let end = if rng.percent(style.damage) {
                            field.number + 1
                        } else {
                            field.number
                        };
                        key(end, 4, style, rng, &mut chunk);
                    }
                    (_, Some(child)) => {
                        let body = self.write(child, style, rng, depth + 1, budget);
                        key(field.number, 2, style, rng, &mut chunk);
                        delimited(&body, style, rng, &mut chunk);
                    }
                    (Type::String | Type::Bytes, None) => {
                        let body = text(field.kind == Type::String, style, rng);
                        key(field.number, 2, style, rng, &mut chunk);
                        delimited(&body, style, rng, &mut chunk);
                    }
                    (kind, None) => {
                        key(field.number, wire_type(kind), style, rng, &mut chunk);
                        scalar(kind, style, rng, &mut chunk);
                    }
                }
                left -= 1;
            }
            chunks.push(chunk);
        }
    }
}

fn collect<'a>(
    scope: &str,
    message: &'a DescriptorProto,
    proto3: bool,
    all: &mut Vec<(String, &'a DescriptorProto, bool)>,
) {
    let name = format!("{scope}.{}", message.name());
    for nested in &message.nested_type {
        collect(&name, nested, proto3, all);
    }
    all.push((name, message, proto3));
}

/// What the writer may do. Percentages apply to each field or value.
#[derive(Clone)]
pub struct Style {
    /// Most values in one message, children included.
    pub budget: usize,
    /// Chance that a field is present.
    pub density: u8,
    /// Chance that a singular field appears more than once.
    pub again: u8,
    /// Put fields in random order.
    pub shuffle: bool,
    /// Ignore the declared packing and split packed runs.
    pub repack: bool,
    /// Chance of a varint with more bytes than it needs.
    pub overlong: u8,
    /// Chance of a varint wider than its field.
    pub wide: u8,
    /// Chance of an unknown field.
    pub unknown: u8,
    /// Chance of a string that is not UTF-8.
    pub bad_utf8: u8,
    /// Chance of a known field with a random wire type.
    pub wrong_type: u8,
    /// Chance of a wrong length, a cut packed run or a wrong group end.
    pub damage: u8,
}

impl Style {
    /// What an encoder writes: declared packing and minimal varints, in order.
    pub const VALID: Self = Self {
        budget: 160,
        density: 60,
        again: 0,
        shuffle: false,
        repack: false,
        overlong: 0,
        wide: 0,
        unknown: 0,
        bad_utf8: 0,
        wrong_type: 0,
        damage: 0,
    };
}

pub fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Writes `value` in exactly `len` bytes, or more if it does not fit.
pub fn padded_varint(value: u64, len: usize, out: &mut Vec<u8>) {
    let start = out.len();
    varint(value, out);
    while out.len() - start < len {
        *out.last_mut().expect("a varint has a byte") |= 0x80;
        out.push(0);
    }
}

fn styled_varint(value: u64, style: &Style, rng: &mut Rng, out: &mut Vec<u8>) {
    let len = if rng.percent(style.overlong) {
        1 + rng.below(10)
    } else {
        1
    };
    padded_varint(value, len, out);
}

fn key(number: u32, wire_type: u32, style: &Style, rng: &mut Rng, out: &mut Vec<u8>) {
    styled_varint(u64::from(number << 3 | wire_type), style, rng, out);
}

fn delimited(body: &[u8], style: &Style, rng: &mut Rng, out: &mut Vec<u8>) {
    let mut len = body.len() as u64;
    if rng.percent(style.damage) {
        len = match rng.below(4) {
            0 => len.saturating_sub(1),
            1 => len + 1,
            2 => len + rng.next() % 40,
            _ => rng.pick(&[1 << 31, 1 << 32, 1 << 63, u64::MAX, u64::MAX - 8]),
        };
    }
    styled_varint(len, style, rng, out);
    out.extend_from_slice(body);
}

fn wire_type(kind: Type) -> u32 {
    match kind {
        Type::Double | Type::Fixed64 | Type::Sfixed64 => 1,
        Type::Float | Type::Fixed32 | Type::Sfixed32 => 5,
        Type::String | Type::Bytes | Type::Message => 2,
        Type::Group => 3,
        _ => 0,
    }
}

fn scalar(kind: Type, style: &Style, rng: &mut Rng, out: &mut Vec<u8>) {
    // Values next to each varint length and to each type's limits.
    let shift = rng.below(64) as u32;
    let edge = (1_u64 << shift)
        .wrapping_add(rng.next() % 3)
        .wrapping_sub(1);
    let value = match rng.below(5) {
        0 => 0,
        1 => rng.next() % 128,
        2 => edge,
        3 => edge.wrapping_neg(),
        _ => rng.next(),
    };
    let wide = rng.percent(style.wide);
    match kind {
        Type::Double | Type::Fixed64 | Type::Sfixed64 => {
            let special = [
                0.0,
                -0.0,
                1.5,
                f64::INFINITY,
                f64::NAN,
                -f64::NAN,
                f64::MIN_POSITIVE,
            ];
            let bits = if kind == Type::Double && rng.percent(50) {
                rng.pick(&special).to_bits()
            } else {
                value
            };
            out.extend_from_slice(&bits.to_le_bytes());
        }
        Type::Float | Type::Fixed32 | Type::Sfixed32 => {
            let special = [
                0.0,
                -0.0,
                1.5,
                f32::NEG_INFINITY,
                f32::NAN,
                -f32::NAN,
                f32::MAX,
            ];
            let bits = if kind == Type::Float && rng.percent(50) {
                rng.pick(&special).to_bits()
            } else {
                value as u32
            };
            out.extend_from_slice(&bits.to_le_bytes());
        }
        _ if wide => styled_varint(value, style, rng, out),
        Type::Bool => styled_varint(value & 1, style, rng, out),
        Type::Int32 => styled_varint(value as i32 as i64 as u64, style, rng, out),
        Type::Enum => {
            let known = rng.pick(&[0, 1, 2, i64::from(i32::MAX), -1]);
            let value = if rng.percent(80) {
                known
            } else {
                value as i32 as i64
            };
            styled_varint(value as u64, style, rng, out);
        }
        Type::Uint32 | Type::Sint32 => styled_varint(value & 0xffff_ffff, style, rng, out),
        _ => styled_varint(value, style, rng, out),
    }
}

fn text(utf8: bool, style: &Style, rng: &mut Rng) -> Vec<u8> {
    // Lengths on both sides of register widths and of a one-byte length.
    let len = match rng.below(6) {
        0 => 0,
        1 => rng.pick(&[7, 8, 9, 14, 15, 16, 17, 31, 32, 33, 63, 64, 65]),
        2 if rng.percent(20) => rng.pick(&[127, 128, 129, 300]),
        _ => rng.below(14),
    };
    if !utf8 {
        return (0..len).map(|_| rng.next() as u8).collect();
    }
    let mut out = Vec::new();
    let ascii = rng.percent(70);
    while out.len() < len {
        let c = if ascii {
            'a'
        } else {
            rng.pick(&['z', 'é', '€', '😀', '\0', '\u{7ff}', '\u{ffff}'])
        };
        out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    }
    if rng.percent(style.bad_utf8) {
        let bad: &[u8] = rng.pick(&[
            &[0xff][..],
            &[0x80],
            &[0xc0, 0x80],
            &[0xed, 0xa0, 0x80],
            &[0xf4, 0x90, 0x80, 0x80],
            &[0xf8, 0x88, 0x80, 0x80, 0x80],
            &[0xe2, 0x82],
            &[0xf0, 0x9f, 0x98],
        ]);
        // At the end, a cut character must not borrow the next field's bytes.
        let at = if rng.percent(50) { out.len() } else { 0 };
        out.splice(at..at, bad.iter().copied());
    }
    out
}

fn unknown(style: &Style, rng: &mut Rng, depth: usize, out: &mut Vec<u8>) {
    let number = match rng.below(3) {
        0 => 150 + rng.below(40) as u32,
        1 => 6000 + rng.below(100) as u32,
        _ => (1 << 29) - 2 - rng.below(9) as u32,
    };
    let wire_type = rng.pick(&[0, 1, 2, 3, 5]);
    key(number, wire_type, style, rng, out);
    payload(wire_type, number, style, rng, depth, out);
}

fn payload(
    wire_type: u32,
    number: u32,
    style: &Style,
    rng: &mut Rng,
    depth: usize,
    out: &mut Vec<u8>,
) {
    match wire_type {
        0 => styled_varint(rng.next() >> rng.below(64), style, rng, out),
        1 => out.extend_from_slice(&rng.next().to_le_bytes()),
        2 => delimited(&text(false, style, rng), style, rng, out),
        3 => {
            if depth < 4 {
                for _ in 0..rng.below(4) {
                    unknown(style, rng, depth + 1, out);
                }
            }
            let end = if rng.percent(style.damage) {
                number + 1
            } else {
                number
            };
            key(end, 4, style, rng, out);
        }
        5 => out.extend_from_slice(&(rng.next() as u32).to_le_bytes()),
        _ => {}
    }
}

/// Changes bytes without regard to structure.
pub fn mutate(wire: &mut Vec<u8>, rng: &mut Rng) {
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(wire.len() + 1);
        let end = (at + 1 + rng.below(8)).min(wire.len());
        match rng.below(7) {
            0 if at < wire.len() => wire[at] ^= 1 << rng.below(8),
            1 if at < wire.len() => wire[at] = rng.next() as u8,
            2 => wire.insert(at, rng.pick(&[0, 1, 0x7f, 0x80, 0xff, 0x0a])),
            3 if at < end => drop(wire.drain(at..end)),
            4 if at < end => {
                let copy = wire[at..end].to_vec();
                let to = rng.below(wire.len() + 1);
                wire.splice(to..to, copy);
            }
            5 if at < wire.len() => wire[at] = wire[at].wrapping_add(1),
            6 => wire.truncate(at),
            _ => {}
        }
    }
}
