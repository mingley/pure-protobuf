//! Drive Google's generated bindings and the native ones through the same
//! edits. Both must agree on every value, and the arena kernel must never
//! touch memory it does not own (checked by the address sanitizer).

#![no_main]

use libfuzzer_sys::fuzz_target;
use protobuf::prelude::*;
use protobuf::{AsView, DescriptorPool, DynamicMessage, FieldType, MessageDescriptor};
use std::sync::{Arc, OnceLock};

include!(concat!(env!("OUT_DIR"), "/modules.rs"));

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn byte(&mut self) -> u8 {
        let Some((&first, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        first
    }
    fn bytes(&mut self) -> &'a [u8] {
        let len = usize::from(self.byte()).min(self.0.len());
        let (head, rest) = self.0.split_at(len);
        self.0 = rest;
        head
    }
    /// Valid text whose length crosses the inline limits of both kernels.
    fn text(&mut self) -> String {
        let n = self.byte();
        String::from(char::from(b'a' + n % 26)).repeat(usize::from(n) % 40)
    }
}

macro_rules! edits {
    ($message:ty, $nested:ty) => {
        fn owned(view: impl AsView<Proxied = $nested>) -> $nested {
            let mut message = <$nested>::new();
            message.copy_from(view);
            message
        }

        pub fn accepts(data: &[u8]) -> bool {
            <$message>::parse(data).is_ok()
        }

        pub fn run(data: &[u8], mut check: impl FnMut(&[u8])) -> Option<Vec<u8>> {
            let mut input = Input(data);
            let mut slots = [<$message>::new(), <$message>::new(), <$message>::new()];
            let mut bounds = [0; 3];
            while !input.0.is_empty() {
                let before = input.0.len();
                let op = input.byte();
                let to = usize::from(input.byte());
                let (to, from) = (to % 3, to / 3 % 3);
                let n = i32::from(input.byte());
                let at = n as usize;
                match op % 48 {
                    0 | 1 => {
                        let wire = wire(&mut input);
                        check(wire);
                        if let Ok(parsed) = <$message>::parse(wire) {
                            slots[to] = parsed;
                        }
                    }
                    2 => {
                        // A failed merge may keep a prefix, so start over.
                        if slots[to].merge_from_bytes(wire(&mut input)).is_err() {
                            slots[to] = <$message>::new();
                        }
                    }
                    3 => {
                        let source = slots[from].clone();
                        slots[to].merge_from(&source);
                    }
                    4 => {
                        let source = slots[from].clone();
                        slots[to].copy_from(&source);
                    }
                    5 => {
                        let source = std::mem::take(&mut slots[from]);
                        slots[to].set_recursive_message(source);
                    }
                    6 => {
                        let source = slots[from].clone();
                        slots[to].recursive_message_mut().merge_from(&source);
                    }
                    7 => {
                        let mut child = <$message>::new();
                        child.copy_from(slots[from].recursive_message());
                        slots[to] = child;
                    }
                    8 => slots[to].clear_recursive_message(),
                    9 => slots[to].clear(),
                    10 => slots[to].set_optional_string(input.text()),
                    11 => slots[to].set_optional_bytes(input.bytes()),
                    12 => {
                        let text = slots[from].optional_string().to_string();
                        slots[to].repeated_string_mut().push(text);
                    }
                    13 => slots[to].repeated_int32_mut().push(n),
                    14 => {
                        let mut values = slots[to].repeated_int32_mut();
                        if at < values.len() {
                            values.set(at, -n);
                        }
                    }
                    15 => {
                        let source = slots[from].clone();
                        slots[to]
                            .repeated_string_mut()
                            .copy_from(source.repeated_string());
                    }
                    16 => {
                        let source = slots[from].clone();
                        let mut values = slots[to].repeated_nested_message_mut();
                        values.clear();
                        values.extend(source.repeated_nested_message().iter().map(owned));
                    }
                    17 => {
                        let source = slots[from].clone();
                        let mut values = slots[to].repeated_nested_message_mut();
                        for value in source.repeated_nested_message() {
                            values.push(owned(value));
                        }
                    }
                    18 => {
                        let text = input.text();
                        let mut values = slots[to].repeated_string_mut();
                        if at < values.len() {
                            values.set(at, text);
                        }
                    }
                    19 => {
                        slots[to].repeated_string_mut().clear();
                        slots[to].repeated_nested_message_mut().clear();
                    }
                    20 => {
                        slots[to].map_int32_int32_mut().insert(n, n + 1);
                    }
                    21 => {
                        slots[to].map_int32_int32_mut().remove(n);
                    }
                    22 => {
                        let (key, value) = (input.text(), input.text());
                        slots[to]
                            .map_string_string_mut()
                            .insert(key.as_str(), value);
                    }
                    23 => {
                        let key = input.text();
                        slots[to].map_string_string_mut().remove(key.as_str());
                    }
                    24 => {
                        let key = input.text();
                        let child = slots[from].repeated_nested_message().get(at).map(owned);
                        if let Some(child) = child {
                            slots[to]
                                .map_string_nested_message_mut()
                                .insert(key.as_str(), child);
                        }
                    }
                    25 => {
                        let source = slots[from].clone();
                        let mut values = slots[to].map_string_nested_message_mut();
                        values.clear();
                        for (key, value) in source.map_string_nested_message() {
                            values.insert(key, owned(value));
                        }
                    }
                    26 => {
                        slots[to].map_string_nested_message_mut().clear();
                        slots[to].map_string_string_mut().clear();
                    }
                    27 => slots[to].set_oneof_string(input.text()),
                    28 => slots[to].oneof_nested_message_mut().set_a(n),
                    29 => slots[to].set_oneof_uint32(n as u32),
                    30 => {
                        let mut values = slots[to].repeated_nested_message_mut();
                        if let Some(mut value) = values.get_mut(at) {
                            value.set_a(n);
                            value.corecursive_mut().set_optional_int32(n);
                        }
                    }
                    31 => {
                        let child = owned(slots[from].optional_nested_message());
                        slots[to].set_oneof_nested_message(child);
                    }
                    32 => {
                        let source = slots[from].clone();
                        slots[to]
                            .map_int32_int32_mut()
                            .copy_from(source.map_int32_int32());
                    }
                    33 => {
                        let mut other = std::mem::take(&mut slots[from]);
                        std::mem::swap(&mut slots[to], &mut other);
                        slots[from] = other;
                        bounds.swap(to, from);
                    }
                    34 if to != from => {
                        // Swap a part through a third message.
                        let mut a = std::mem::take(&mut slots[to]);
                        let mut spare = <$message>::new();
                        spare.take_from(a.recursive_message_mut());
                        a.recursive_message_mut()
                            .take_from(slots[from].recursive_message_mut());
                        slots[from]
                            .recursive_message_mut()
                            .take_from(spare.as_mut());
                        slots[to] = a;
                        bounds[from] += bounds[to];
                    }
                    35 if to != from => {
                        // Only the proxies change places.
                        let mut a = std::mem::take(&mut slots[to]);
                        {
                            let mut x = a.recursive_message_mut();
                            let mut y = slots[from].recursive_message_mut();
                            std::mem::swap(&mut x, &mut y);
                            x.set_optional_int32(n);
                            y.repeated_string_mut().push(input.text());
                        }
                        {
                            let mut x = a.repeated_string_mut();
                            let mut y = slots[from].repeated_string_mut();
                            std::mem::swap(&mut x, &mut y);
                            x.push("x");
                            y.push("a longer text for the other one");
                        }
                        slots[to] = a;
                    }
                    36 => {
                        let source = slots[from].clone();
                        slots[to].set_repeated_string(source.repeated_string());
                        slots[to].set_repeated_int32(source.repeated_int32());
                    }
                    37 => {
                        let source = slots[from].clone();
                        slots[to].set_map_string_string(source.map_string_string());
                    }
                    38 => {
                        // Views of a clone stay while the original changes.
                        let source = slots[to].clone();
                        let before: Vec<String> = source
                            .repeated_string()
                            .iter()
                            .map(|v| v.to_string())
                            .collect();
                        let (view, child) = (source.repeated_string(), source.recursive_message());
                        let had = child.serialize().ok()?;
                        slots[to].repeated_string_mut().push(input.text());
                        slots[to].recursive_message_mut().clear();
                        slots[to].map_int32_int32_mut().insert(n, 1);
                        assert!(view.iter().map(|v| v.to_string()).eq(before));
                        // The order in maps depends on the message.
                        assert_eq!(child.serialize().ok()?.len(), had.len());
                    }
                    39 => {
                        // Enough entries for an index.
                        let mut map = slots[to].map_int32_int32_mut();
                        for i in 0..n % 32 {
                            map.insert(n + i * 3, i);
                        }
                    }
                    40 => {
                        let map = slots[to].map_int32_int32();
                        let found = (0..300).filter(|&key| map.get(key).is_some()).count();
                        slots[to].set_optional_int32(found as i32);
                    }
                    41 => {
                        let key = input.text();
                        let mut map = slots[to].map_string_nested_message_mut();
                        if let Some(mut value) = map.get_mut(key.as_str()) {
                            value.set_a(n);
                            value.corecursive_mut().repeated_string_mut().push("deep");
                        }
                    }
                    42 => {
                        // Adopt a parsed message, and then a part of it again.
                        let child = slots[to].recursive_message().to_owned();
                        slots[to] = child;
                    }
                    43 => {
                        let child = owned(slots[from].optional_nested_message());
                        let mut values = slots[to].repeated_nested_message_mut();
                        if at < values.len() {
                            values.set(at, child);
                        }
                    }
                    44 => slots[to].set_oneof_bytes(input.bytes()),
                    45 => {
                        let source = slots[from].clone();
                        slots[to].set_repeated_nested_message(source.repeated_nested_message());
                    }
                    46 => {
                        // Shares its memory with a message that goes first.
                        let source = slots[from].clone();
                        let mut parent = <$message>::new();
                        parent.set_recursive_message(source.recursive_message());
                        parent
                            .recursive_message_mut()
                            .merge_from(source.recursive_message());
                        drop(source);
                        slots[to] = parent;
                    }
                    _ => {
                        // Fails only for trees deeper than the parse limit.
                        let bytes = slots[from].serialize().ok()?;
                        slots[to] = <$message>::parse(&bytes).unwrap_or_default();
                    }
                }
                // Copies can double a message at every step. Bound the size
                // without asking either kernel, whose lengths may differ
                // while a native map holds shadowed entries.
                bounds[to] += bounds[from] + before - input.0.len() + 80;
                if bounds[to] > 1 << 13 {
                    slots[to] = <$message>::new();
                    bounds[to] = 0;
                }
            }
            let mut out = Vec::new();
            for slot in &slots {
                let _ = format!("{slot:?}");
                protobuf::rt::encode_len_field(&mut out, 1, &slot.serialize().ok()?);
            }
            Some(out)
        }
    };
}

mod google {
    use super::*;
    use crate::test_messages_proto3_rust_proto::{test_all_types_proto3, TestAllTypesProto3};
    edits!(TestAllTypesProto3, test_all_types_proto3::NestedMessage);
}
mod native {
    use super::*;
    use protobuf::gencode::{NestedMessage, TestAllTypesProto3};
    edits!(TestAllTypesProto3, NestedMessage);
}

fn schema() -> &'static (Arc<DescriptorPool>, Arc<MessageDescriptor>) {
    static SCHEMA: OnceLock<(Arc<DescriptorPool>, Arc<MessageDescriptor>)> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        let pool = protobuf::gencode::conformance_pool();
        let desc = pool
            .get_message("protobuf_test_messages.proto3.TestAllTypesProto3")
            .expect("conformance message");
        (pool, desc)
    })
}

/// Read wire data, or nothing if a map entry in it has other fields than its
/// key and value. Google's kernel keeps such an entry as an unknown field,
/// outside the map, while native messages store it without those fields.
fn wire<'a>(input: &mut Input<'a>) -> &'a [u8] {
    let bytes = input.bytes();
    if plain_entries(&schema().1, bytes) {
        bytes
    } else {
        &[]
    }
}

fn wire_type_of(ty: FieldType) -> u32 {
    use protobuf::rt::{WIRE_I32, WIRE_I64, WIRE_LEN, WIRE_VARINT};
    match ty {
        FieldType::Double | FieldType::Fixed64 | FieldType::Sfixed64 => WIRE_I64,
        FieldType::Float | FieldType::Fixed32 | FieldType::Sfixed32 => WIRE_I32,
        FieldType::String | FieldType::Bytes | FieldType::Message | FieldType::Group => WIRE_LEN,
        _ => WIRE_VARINT,
    }
}

fn plain_entries(desc: &MessageDescriptor, bytes: &[u8]) -> bool {
    let mut pos = 0;
    while pos < bytes.len() {
        let Ok((number, wire_type)) = protobuf::rt::decode_tag(bytes, &mut pos) else {
            return true;
        };
        let start = pos;
        if protobuf::rt::skip_field_with_number_and_depth(bytes, &mut pos, number, wire_type, 0)
            .is_err()
        {
            // The parsers reject this input too, or stop here.
            return !desc.is_map_entry;
        }
        let field = desc.field(number);
        if desc.is_map_entry && field.is_none_or(|f| wire_type_of(f.field_type) != wire_type) {
            return false;
        }
        let Some(child) = field.and_then(|f| f.type_name.as_deref()) else {
            continue;
        };
        let Some(child) = schema().0.get_message(child.trim_start_matches('.')) else {
            continue;
        };
        let mut body = start;
        if wire_type == protobuf::rt::WIRE_LEN
            && protobuf::rt::decode_varint(bytes, &mut body).is_ok()
            && !plain_entries(&child, &bytes[body..pos])
        {
            return false;
        }
    }
    true
}

/// Order fields and map entries the same way for both kernels.
fn canonical(framed: &[u8]) -> Vec<Vec<u8>> {
    let (pool, desc) = schema();
    let mut messages = Vec::new();
    let mut pos = 0;
    while pos < framed.len() {
        protobuf::rt::decode_varint(framed, &mut pos).expect("tag");
        let len = protobuf::rt::decode_varint(framed, &mut pos).expect("length") as usize;
        let message = DynamicMessage::parse_with_pool(
            desc.clone(),
            Some(pool.clone()),
            &framed[pos..pos + len],
        )
        .expect("kernel output parses");
        messages.push(message.serialize().expect("serialize dynamic"));
        pos += len;
    }
    messages
}

fuzz_target!(|data: &[u8]| {
    let google = google::run(data, |wire| {
        assert_eq!(
            google::accepts(wire),
            native::accepts(wire),
            "kernels disagree on whether this input is valid"
        );
    });
    let native = native::run(data, |_| {});
    assert_eq!(
        google.map(|m| canonical(&m)),
        native.map(|m| canonical(&m)),
        "kernels disagree after the same edits"
    );
});
