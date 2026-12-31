//! Random schemas, the same schema for the reflective messages of this crate,
//! and random input for both.
use super::Rng;
use crate::dynamic::{EnumDescriptor, FieldDescriptor};
use crate::kernel::extension::Registry;
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use crate::{Cardinality, DescriptorPool, DynamicMessage, FieldType, MessageDescriptor, Presence};
use std::sync::Arc;

pub(super) struct Schema {
    pub(super) specs: Vec<MessageSpec>,
    pub(super) tables: TableSet,
    /// The same types with some fields as extensions, and which ones.
    pub(super) extended: TableSet,
    pub(super) registry: Registry,
    pool: Arc<DescriptorPool>,
}

const SCALARS: [Type; 14] = [
    Type::Double,
    Type::Float,
    Type::Int64,
    Type::Uint64,
    Type::Int32,
    Type::Fixed64,
    Type::Fixed32,
    Type::Bool,
    Type::Uint32,
    Type::Enum,
    Type::Sfixed32,
    Type::Sfixed64,
    Type::Sint32,
    Type::Sint64,
];
const KEYS: [Type; 12] = [
    Type::Int64,
    Type::Uint64,
    Type::Int32,
    Type::Fixed64,
    Type::Fixed32,
    Type::Bool,
    Type::Uint32,
    Type::Sfixed32,
    Type::Sfixed64,
    Type::Sint32,
    Type::Sint64,
    Type::String,
];
const ENUM: [i32; 7] = [0, 1, 5, 63, 64, 1000, -3];

/// Up to four messages, and the entries of their maps after them.
pub(super) fn random(rng: &mut Rng) -> Vec<MessageSpec> {
    let messages = 1 + rng.below(4);
    let mut specs = vec![MessageSpec::default(); messages];
    for me in 0..messages {
        let counts = [1, 3, 8, 20, 64, 65, 62, 63, 130, 200];
        let count = rng.pick(if cfg!(miri) { &counts[..6] } else { &counts });
        let mut number = 0;
        // 1 to 3 steps keep numbers dense, larger ones reach long tags.
        let step = rng.pick(&[1, 1, 3, 40, 3000, 2_000_000]);
        let required = rng.one_in(4);
        for _ in 0..count {
            number += 1 + rng.below(step) as u32;
            let (mut ty, mut values) = (rng.pick(&SCALARS), None);
            match rng.below(10) {
                0..2 => ty = Type::String,
                2 => ty = Type::Bytes,
                3..5 => ty = Type::Message(rng.below(messages)),
                5 => ty = Type::Group(rng.below(messages)),
                _ => {}
            }
            let child = matches!(ty, Type::Message(_) | Type::Group(_));
            let scalar = SCALARS.contains(&ty);
            if ty == Type::Enum && rng.one_in(2) {
                values = Some(ENUM.to_vec());
            }
            let mut label = rng.pick(&[
                Label::Optional,
                Label::Optional,
                Label::Implicit,
                Label::Repeated,
                Label::Packed,
                Label::Map,
                Label::Required,
            ]);
            if label == Label::Required && !(required && rng.one_in(6))
                || child && label == Label::Implicit
            {
                label = Label::Optional;
            }
            if label == Label::Packed && !scalar {
                label = Label::Repeated;
            }
            // The oracle does not take an implicit closed enum.
            if values.is_some() && label == Label::Implicit {
                label = Label::Optional;
            }
            let mut field = FieldSpec {
                number,
                ty,
                label,
                oneof: None,
                values,
            };
            if label == Label::Map {
                let key = FieldSpec::new(1, rng.pick(&KEYS), Label::Optional);
                let mut value = FieldSpec {
                    number: 2,
                    label: Label::Optional,
                    ..field
                };
                if let Type::Group(i) = value.ty {
                    value.ty = Type::Message(i);
                }
                field = FieldSpec::new(number, Type::Message(specs.len()), Label::Map);
                specs.push(MessageSpec {
                    fields: vec![key, value],
                });
            } else if label == Label::Optional && rng.one_in(3) {
                field.oneof = Some(rng.below(3) as u32);
            }
            specs[me].fields.push(field);
        }
    }
    specs
}

fn field_type(ty: Type) -> FieldType {
    match ty {
        Type::Double => FieldType::Double,
        Type::Float => FieldType::Float,
        Type::Int64 => FieldType::Int64,
        Type::Uint64 => FieldType::Uint64,
        Type::Int32 => FieldType::Int32,
        Type::Fixed64 => FieldType::Fixed64,
        Type::Fixed32 => FieldType::Fixed32,
        Type::Bool => FieldType::Bool,
        Type::String => FieldType::String,
        Type::Bytes => FieldType::Bytes,
        Type::Uint32 => FieldType::Uint32,
        Type::Enum => FieldType::Enum,
        Type::Sfixed32 => FieldType::Sfixed32,
        Type::Sfixed64 => FieldType::Sfixed64,
        Type::Sint32 => FieldType::Sint32,
        Type::Sint64 => FieldType::Sint64,
        Type::Message(_) => FieldType::Message,
        Type::Group(_) => FieldType::Group,
    }
}
fn descriptor(specs: &[MessageSpec], me: usize) -> MessageDescriptor {
    let mut out = MessageDescriptor::builder(format!("t.M{me}"));
    out = out.map_entry(is_entry(specs, me));
    for f in &specs[me].fields {
        let cardinality = match f.label {
            Label::Optional | Label::Implicit => Cardinality::Optional,
            Label::Required => Cardinality::Required,
            Label::Repeated | Label::Packed | Label::Map => Cardinality::Repeated,
        };
        let presence = match f.label {
            Label::Optional | Label::Required => Presence::Explicit,
            _ => Presence::Implicit,
        };
        let name = format!("f{}", f.number);
        let mut d = FieldDescriptor::new(name, f.number, field_type(f.ty), cardinality, presence);
        d.packed = f.label == Label::Packed;
        d.is_map = f.label == Label::Map;
        d.oneof_index = f.oneof;
        if let Type::Message(i) | Type::Group(i) = f.ty {
            d.type_name = Some(format!("t.M{i}"));
            if d.is_map {
                // The writer looks for the types of keys and values here.
                d.message = Some(Arc::new(descriptor(specs, i)));
            }
        }
        if let Some(values) = &f.values {
            d.enum_ty = Some(Arc::new(EnumDescriptor {
                full_name: "t.E".into(),
                values: values.iter().map(|&v| (v, format!("V{v}"))).collect(),
                closed: true,
                ..Default::default()
            }));
        }
        out = out.field(d);
    }
    let mut desc = out.build();
    for oneof in 0..3 {
        let members = specs[me].fields.iter().filter(|f| f.oneof == Some(oneof));
        desc.oneofs.push(members.map(|f| f.number).collect());
    }
    desc
}

fn is_entry(specs: &[MessageSpec], me: usize) -> bool {
    let refers = |f: &FieldSpec| f.label == Label::Map && f.ty == Type::Message(me);
    specs.iter().flat_map(|m| &m.fields).any(refers)
}
/// Makes extensions of every other field that can be one.
fn extended(specs: &[MessageSpec]) -> (TableSet, Registry) {
    let mut all = specs.to_vec();
    let mut holders = Vec::new();
    for (me, message) in all.iter_mut().enumerate() {
        if is_entry(specs, me) {
            continue;
        }
        message.fields.retain(|f| {
            let list = matches!(f.label, Label::Repeated | Label::Packed);
            let fits = list || f.label == Label::Optional && f.oneof.is_none();
            let moves = fits && f.number % 2 == 0;
            if moves {
                holders.push((me, f.clone()));
            }
            !moves
        });
    }
    let fields = holders.iter().map(|(_, f)| vec![f.clone()]);
    all.extend(fields.map(|fields| MessageSpec { fields }));
    let set = TableSet::new(&all).unwrap();
    let mut registry = Registry::new();
    for (i, (me, _)) in holders.iter().enumerate() {
        // SAFETY: the registry goes with the schema.
        let (t, holder) = unsafe { (set.get(*me), set.get(specs.len() + i)) };
        assert!(registry.add(t, holder));
    }
    (set, registry)
}

impl Schema {
    pub(super) fn new(specs: Vec<MessageSpec>) -> Schema {
        let mut pool = DescriptorPool::new();
        for me in 0..specs.len() {
            pool.register_message(descriptor(&specs, me));
        }
        let tables = TableSet::new(&specs).unwrap();
        let (extended, registry) = extended(&specs);
        Schema {
            specs,
            tables,
            extended,
            registry,
            pool: Arc::new(pool),
        }
    }
    /// What this crate's reflective parser makes of the input.
    pub(super) fn oracle(&self, me: usize, wire: &[u8]) -> Option<DynamicMessage> {
        let desc = self.pool.get_message(&format!("t.M{me}")).unwrap();
        DynamicMessage::parse_with_pool(desc, Some(self.pool.clone()), wire).ok()
    }
}

pub(super) fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v > 127 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}
pub(super) fn tag(out: &mut Vec<u8>, number: u32, wire_type: u32) {
    varint(out, (number as u64) << 3 | wire_type as u64);
}
/// A varint that sometimes takes more bytes than it needs.
fn loose_varint(rng: &mut Rng, out: &mut Vec<u8>, v: u64, longest: usize) {
    let start = out.len();
    varint(out, v);
    if rng.one_in(20) {
        while out.len() - start < 1 + rng.below(longest) {
            *out.last_mut().unwrap() |= 128;
            out.push(0);
        }
    }
}
fn text(rng: &mut Rng) -> Vec<u8> {
    let len = rng.pick(&[0, 1, 3, 7, 12, 16, 17, 31, 32, 33, 60, 127, 128, 200, 1000]);
    let long = len > 200 && !rng.one_in(4);
    let len = if long { 5 } else { len };
    let mut s = String::new();
    let wide = rng.one_in(4);
    while s.len() < len {
        s.push(if wide {
            rng.pick(&['a', 'é', '漢', '😀'])
        } else {
            (b'a' + rng.below(26) as u8) as char
        });
    }
    s.into_bytes()
}
fn scalar(rng: &mut Rng, ty: Type, out: &mut Vec<u8>) {
    let v = match rng.below(5) {
        0 => 0,
        1 => rng.next(),
        2 => rng.next() >> rng.below(64),
        3 => (rng.next() as i32 >> rng.below(31)) as i64 as u64,
        _ => rng.below(128) as u64,
    };
    match ty {
        Type::Double | Type::Fixed64 | Type::Sfixed64 => out.extend(v.to_le_bytes()),
        Type::Float | Type::Fixed32 | Type::Sfixed32 => out.extend((v as u32).to_le_bytes()),
        Type::Bool if !rng.one_in(20) => out.push(v as u8 & 1),
        Type::Enum if !rng.one_in(6) => varint(out, rng.pick(&ENUM) as i64 as u64),
        _ => loose_varint(rng, out, v, 10),
    }
}
pub(super) fn is_scalar(ty: Type) -> bool {
    SCALARS.contains(&ty)
}
pub(super) fn wire_type(ty: Type) -> u32 {
    match ty {
        Type::Double | Type::Fixed64 | Type::Sfixed64 => 1,
        Type::Float | Type::Fixed32 | Type::Sfixed32 => 5,
        Type::String | Type::Bytes | Type::Message(_) => 2,
        Type::Group(_) => 3,
        _ => 0,
    }
}

/// Mostly valid input for message `me`, with fewer than `size` optional fields.
/// `left` bounds the number of fields in the whole tree.
pub(super) fn input(
    rng: &mut Rng,
    specs: &[MessageSpec],
    me: usize,
    depth: usize,
    size: usize,
    left: &mut usize,
) -> Vec<u8> {
    let mut out = Vec::new();
    let fields = &specs[me].fields;
    // Required fields first, then random ones in random order.
    let mut plan: Vec<&FieldSpec> = fields
        .iter()
        .filter(|f| f.label == Label::Required && !rng.one_in(200))
        .collect();
    for _ in 0..rng.below(if depth == 0 { size } else { size.min(6) }) {
        plan.push(&fields[rng.below(fields.len())]);
    }
    for f in plan {
        if *left == 0 {
            break;
        }
        *left -= 1;
        if rng.one_in(12) {
            unknown(rng, &mut out, 0);
        }
        let list = matches!(f.label, Label::Repeated | Label::Packed | Label::Map);
        let child = matches!(f.ty, Type::Message(_) | Type::Group(_));
        if child && depth > 3 && f.label != Label::Required || depth > 12 {
            continue;
        }
        let wt = wire_type(f.ty);
        let scalar_list = list && !child && !matches!(f.ty, Type::String | Type::Bytes);
        let count = if list {
            rng.pick(&[1, 1, 2, 5, 9, 40])
        } else {
            1
        };
        let count = if child { count.min(3) } else { count };
        if scalar_list && (f.label == Label::Packed) != rng.one_in(6) {
            let mut payload = Vec::new();
            (0..count - 1).for_each(|_| scalar(rng, f.ty, &mut payload));
            tag(&mut out, f.number, 2);
            loose_varint(rng, &mut out, payload.len() as u64, 5);
            out.extend(payload);
            continue;
        }
        for _ in 0..count {
            tag(&mut out, f.number, wt);
            match f.ty {
                Type::String | Type::Bytes => {
                    let v = text(rng);
                    loose_varint(rng, &mut out, v.len() as u64, 5);
                    out.extend(v);
                }
                Type::Message(i) => {
                    let v = input(rng, specs, i, depth + 1, size, left);
                    loose_varint(rng, &mut out, v.len() as u64, 5);
                    out.extend(v);
                }
                Type::Group(i) => {
                    out.extend(input(rng, specs, i, depth + 1, size, left));
                    tag(&mut out, f.number, 4);
                }
                ty => scalar(rng, ty, &mut out),
            }
        }
    }
    out
}
/// Some field that is probably not in the schema.
pub(super) fn unknown(rng: &mut Rng, out: &mut Vec<u8>, depth: usize) {
    let most = rng.pick(&[15, 2000, 1 << 20, (1 << 29) - 1]);
    let number = 1 + rng.below(most) as u32;
    match rng.below(if depth < 4 { 6 } else { 4 }) {
        0 => {
            tag(out, number, 0);
            let v = rng.next() >> rng.below(64);
            loose_varint(rng, out, v, 10);
        }
        1 => {
            tag(out, number, 1);
            out.extend(rng.next().to_le_bytes());
        }
        2 => {
            tag(out, number, 5);
            out.extend((rng.next() as u32).to_le_bytes());
        }
        3 => {
            tag(out, number, 2);
            let v = text(rng);
            varint(out, v.len() as u64);
            out.extend(v);
        }
        _ => {
            tag(out, number, 3);
            (0..rng.below(4)).for_each(|_| unknown(rng, out, depth + 1));
            tag(out, number, 4);
        }
    }
}
/// Damages the input a little.
pub(super) fn mutate(rng: &mut Rng, wire: &mut Vec<u8>) {
    for _ in 0..rng.pick(&[1, 1, 2, 4]) {
        let at = rng.below(wire.len() + 1);
        match rng.below(7) {
            0 if at < wire.len() => wire[at] = rng.next() as u8,
            1 if at < wire.len() => wire[at] ^= 1 << rng.below(8),
            2 => {
                let end = (at + rng.below(9)).min(wire.len());
                wire.drain(at..end);
            }
            3 => {
                let end = (at + rng.below(60)).min(wire.len());
                let copy = wire[at..end].to_vec();
                wire.extend(copy);
            }
            4 => wire.truncate(at),
            5 => unknown(rng, wire, 0),
            _ => {
                let mut bytes = Vec::new();
                unknown(rng, &mut bytes, 0);
                wire.splice(at..at, bytes);
            }
        }
    }
}
