//! Describes the messages of a generated file for the fixed-offset kernel.
//!
//! protoc describes a message by a short string that its runtime decodes when
//! the program starts. This decodes the same strings while the program is
//! built, and writes each message as a `message_layout!` call:
//!
//! ```text
//! ::protobuf::__internal::runtime::message_layout! { Person { hash: 7 >> 31, is: [] }
//!     1 = Str [];
//!     2 = Msg(super::person_proto::Phone) [REPEATED];
//!     4 = V32 [SIGNED], oneof 0b1000 [];
//! }
//! ```
//!
//! The default kernel ignores the call. The new one makes a static table from
//! it. The memory layout depends on the target, so the compiler works it out.

use std::collections::HashMap;
use std::fmt::Write;

const RUNTIME: &str = "::protobuf::__internal::runtime::";
const TABLE_IMPL: &str = "unsafe impl ::protobuf::__internal::runtime::AssociatedMiniTable for ";
const ENUM_IMPL: &str = "unsafe impl ::protobuf::__internal::runtime::AssociatedMiniTableEnum for ";

/// One message, as protoc wrote it.
struct Described {
    descriptor: String,
    /// The type of each message field, in the order of the fields.
    messages: Vec<String>,
    enums: Vec<String>,
    /// The modules around the text, which its paths start from.
    modules: Vec<String>,
}

/// The descriptions in one file, by the symbol of the message's table. Messages
/// that contain each other are all described at one of them.
#[derive(Default)]
pub(super) struct Layouts {
    messages: HashMap<String, Described>,
    /// The Rust name of the type.
    types: HashMap<String, String>,
    /// Descriptor strings of closed enums by the line of their `impl`.
    enums: HashMap<usize, String>,
    /// Modules around each `impl` of a message, by line, and the symbol.
    impls: HashMap<usize, (Vec<String>, String)>,
}

/// The name of the module that a line opens.
fn module(line: &str) -> Option<&str> {
    let name = line.strip_prefix("pub mod ")?.split_once(" {")?.0;
    (!name.contains(' ')).then_some(name)
}
fn quoted(line: &str, call: &str) -> Option<String> {
    let rest = line.split_once(call)?.1.split_once('"')?.1;
    // The strings contain no quotes. A backslash is not part of the alphabet.
    Some(rest.split_once('"')?.0.to_owned())
}
fn symbol(path: &str) -> &str {
    let path = path.trim().trim_end_matches(".0");
    path.rsplit("::").next().unwrap_or(path)
}
/// Items of `&[a, b, ]`.
fn items(list: &str) -> Vec<String> {
    let items = list.split(',').map(str::trim);
    items.filter(|s| !s.is_empty()).map(str::to_owned).collect()
}
/// `T` of `<T as Trait>::mini_table()`.
fn type_of(item: &str) -> Option<&str> {
    Some(item.strip_prefix('<')?.split_once(" as ")?.0)
}

impl Layouts {
    pub(super) fn read(source: &str) -> Self {
        let mut found = Layouts::default();
        let mut modules: Vec<String> = Vec::new();
        let mut lines = source.lines().enumerate();
        while let Some((number, line)) = lines.next() {
            let code = line.trim();
            if let Some(name) = module(code) {
                modules.push(name.to_owned());
                continue;
            }
            if let Some(name) = code.strip_prefix("}  // pub mod ") {
                if modules.last().is_some_and(|last| last == name) {
                    modules.pop();
                }
                continue;
            }
            if let Some(name) = code.strip_prefix(ENUM_IMPL) {
                if name.ends_with('{') {
                    let body = lines.by_ref().map(|line| line.1);
                    let mut body = body.take_while(|line| line.trim() != "}");
                    if let Some(text) = body.find_map(|l| quoted(l, "build_enum_mini_table(")) {
                        found.enums.insert(number, text);
                    }
                }
                continue;
            }
            let Some(name) = code.strip_prefix(TABLE_IMPL) else {
                continue;
            };
            let body = lines.by_ref().map(|line| line.1);
            let body: Vec<&str> = body.take_while(|line| *line != "}").collect();
            let name = name.trim_end_matches(" {");
            found.table(number, name, &body.join("\n"), &modules);
        }
        found
    }

    fn table(&mut self, number: usize, name: &str, body: &str, modules: &[String]) {
        let tail = body.rsplit_once("MiniTableInitPtr(");
        let Some((own, _)) = tail.and_then(|(_, rest)| rest.split_once(')')) else {
            return;
        };
        let own = symbol(own).to_owned();
        self.types.insert(own.clone(), name.to_owned());
        self.impls.insert(number, (modules.to_vec(), own));
        // `path_msg_init.0 =`, and the description on the next line.
        let mut lines = body.lines();
        while let Some(line) = lines.next() {
            let Some(left) = line.trim().strip_suffix(".0 =") else {
                continue;
            };
            let call = lines.next().unwrap_or("");
            let Some(descriptor) = quoted(call, "build_mini_table") else {
                continue;
            };
            let described = Described {
                descriptor,
                messages: Vec::new(),
                enums: Vec::new(),
                modules: modules.to_vec(),
            };
            self.messages.insert(symbol(left).to_owned(), described);
        }
        // `link_mini_table(path_msg_init.0, &[...], &[...]);`
        for call in body.split("::link_mini_table(").skip(1) {
            let call = call.split(");").next().unwrap_or("");
            let mut parts = call.split("&[");
            let name = parts.next().unwrap_or("").trim_end_matches([' ', ',']);
            let Some(described) = self.messages.get_mut(symbol(name)) else {
                continue;
            };
            let mut list = || items(parts.next().unwrap_or("").split(']').next().unwrap_or(""));
            described.messages = list();
            described.enums = list();
        }
    }

    /// The type that an item of a list stands for, seen from the modules `to`.
    fn path(&self, item: &str, from: &[String], to: &[String]) -> Option<String> {
        let own;
        let path = match type_of(item) {
            Some(path) => path,
            // A message that is described together with this one.
            None => {
                let symbol = symbol(item);
                let module = item.trim().rsplit_once("::")?.0;
                own = format!("{module}::{}", self.types.get(symbol)?);
                &own
            }
        };
        if from == to || !path.starts_with("super::") {
            return Some(path.to_owned());
        }
        // Go up to the file, and down again.
        let mut rest = path;
        let mut up = 0usize;
        while let Some(shorter) = rest.strip_prefix("super::") {
            rest = shorter;
            up += 1;
        }
        let mut result = "super::".repeat(to.len() + up.saturating_sub(from.len()));
        for name in &from[..from.len().saturating_sub(up)] {
            let _ = write!(result, "{name}::");
        }
        result.push_str(rest);
        Some(result)
    }

    /// The call for the `impl` that starts at this line, if there is one.
    pub(super) fn call(&self, line: usize) -> Option<String> {
        if let Some(descriptor) = self.enums.get(&line) {
            return enum_call(descriptor);
        }
        let (modules, symbol) = self.impls.get(&line)?;
        let described = self.messages.get(symbol)?;
        let name = self.types.get(symbol)?;
        let message = decode(described.descriptor.as_bytes())?;
        let (mul, shift) = choose_hash(&message.fields);
        let mut call = format!(
            "  {RUNTIME}message_layout! {{ {name} {{ hash: {mul} >> {shift}, is: [{}] }}\n",
            message.properties().join(" "),
        );
        let (mut messages, mut enums) = (described.messages.iter(), described.enums.iter());
        for (i, field) in message.fields.iter().enumerate() {
            let _ = write!(call, "    {} = {}", field.number, field.kind);
            let child = match field.kind {
                "Msg" | "Group" => Some(messages.next()?),
                "Enum" => Some(enums.next()?),
                _ => None,
            };
            if let Some(child) = child {
                let path = self.path(child, &described.modules, modules)?;
                let _ = write!(call, "({path})");
            }
            // The kernel has to know whether the message in a map entry has
            // required fields. Only the compiler can look that up.
            let value = message.map && field.kind == "Msg";
            let flags = if value {
                "ENTRY_VALUE"
            } else {
                &field.flags.join(" ")
            };
            let _ = write!(call, " [{flags}]");
            if field.oneof != 0 {
                let (low, wide) = others(&message.fields, i);
                let _ = write!(call, ", oneof {low:#b} {wide:?}");
            }
            call.push_str(";\n");
        }
        call.push_str("  }\n");
        Some(call)
    }
}

fn enum_call(descriptor: &str) -> Option<String> {
    let values = decode_enum(descriptor.as_bytes())?;
    let (low, rest): (Vec<i32>, Vec<i32>) = values.iter().partition(|v| (0..64).contains(*v));
    let low = low.iter().fold(0u64, |bits, v| bits | 1 << v);
    Some(format!("  {RUNTIME}enum_values! {{ {low:#b} {rest:?} }}\n"))
}

struct Field {
    number: u32,
    /// A `Kind` of the kernel.
    kind: &'static str,
    /// Constants of the kernel's `Field`.
    flags: Vec<&'static str>,
    /// Which oneof, from 1.
    oneof: u32,
}
struct Message {
    fields: Vec<Field>,
    map: bool,
}

impl Message {
    /// What the fields of this type have to know about it.
    fn properties(&self) -> Vec<&'static str> {
        let required = self.fields.iter().any(|f| f.flags.contains(&"REQUIRED"));
        let all = [
            (self.fields.len() > 63, "WIDE"),
            (required, "INCOMPLETE_WHEN_EMPTY"),
            (self.map, "MAP_ENTRY"),
        ];
        let all = all.into_iter().filter(|property| property.0);
        all.map(|property| property.1).collect()
    }
}

/// The other members of a oneof: bits of the first 63 fields, then the number
/// of a presence word and its bits.
fn others(fields: &[Field], me: usize) -> (u64, Vec<(usize, u64)>) {
    let (mut low, mut wide) = (0, Vec::<(usize, u64)>::new());
    for (i, _) in fields
        .iter()
        .enumerate()
        .filter(|&(i, f)| i != me && f.oneof == fields[me].oneof)
    {
        if i < 63 {
            low |= 1 << i;
            continue;
        }
        let (word, bit) = ((i - 63) / 64, 1 << ((i - 63) % 64));
        match wide.last_mut() {
            Some(last) if last.0 == word => last.1 |= bit,
            _ => wide.push((word, bit)),
        }
    }
    (low, wide)
}

/// Digits of upb's base 92: all printable characters but `"`, `'` and `\`.
fn from92(c: u8) -> Option<u32> {
    if !(b' '..=b'~').contains(&c) || matches!(c, b'"' | b'\'' | b'\\') {
        return None;
    }
    let below = [b'"', b'\'', b'\\'].iter().filter(|&&x| x < c).count();
    Some(u32::from(c - b' ') - below as u32)
}
/// A number whose digits run from `low` to `high`, the lowest one first.
fn number(text: &[u8], at: &mut usize, low: u8, high: u8) -> Option<u32> {
    let base = from92(low)?;
    let bits = 32 - (from92(high)? - base).leading_zeros();
    let (mut value, mut shift) = (0u32, 0);
    while let Some(&c) = text.get(*at).filter(|c| (low..=high).contains(c)) {
        value |= (from92(c)? - base).checked_shl(shift)?;
        shift += bits;
        *at += 1;
    }
    Some(value)
}

/// Kind and flags of upb's encoded types. The last one is a closed enum.
const TYPES: [(&str, &[&str]); 19] = [
    ("F64", &[]),
    ("F32", &[]),
    ("F32", &[]),
    ("F64", &[]),
    ("F32", &[]),
    ("F64", &[]),
    ("V32", &["SIGNED"]),
    ("V32", &[]),
    ("Z32", &[]),
    ("V64", &[]),
    ("V64", &[]),
    ("Z64", &[]),
    ("V32", &["SIGNED"]),
    ("Bool", &[]),
    ("Bytes", &[]),
    ("Str", &[]),
    ("Group", &[]),
    ("Msg", &[]),
    ("Enum", &[]),
];

/// Reads a message descriptor, see `upb/mini_descriptor/decode.c`.
fn decode(text: &[u8]) -> Option<Message> {
    let map = text.first() == Some(&b'%');
    let mut fields: Vec<Field> = Vec::new();
    let (mut packed_by_default, mut checked_by_default) = (false, false);
    let mut checked = Vec::new();
    let (mut at, mut last) = (1, 0u32);
    while let Some(&c) = text.get(at) {
        match c {
            b' '..=b'I' => {
                at += 1;
                last += 1;
                let mut ty = from92(c)? as usize;
                let mut flags = Vec::new();
                let repeated = ty >= 20;
                if repeated {
                    ty -= 20;
                    flags.push("REPEATED");
                }
                let (kind, more) = *TYPES.get(ty)?;
                flags.extend(more);
                let scalar = !matches!(kind, "Bytes" | "Str" | "Group" | "Msg");
                if repeated && packed_by_default && scalar {
                    flags.push("PACKED");
                }
                checked.push(false);
                fields.push(Field {
                    number: last,
                    kind,
                    flags,
                    oneof: 0,
                });
            }
            b'L'..=b'[' => {
                let bits = number(text, &mut at, b'L', b'[')?;
                let Some(field) = fields.last_mut() else {
                    checked_by_default |= bits & 1 != 0;
                    packed_by_default |= bits & 2 != 0;
                    continue;
                };
                let flags = &mut field.flags;
                if bits & 1 != 0 {
                    match flags.iter().position(|&f| f == "PACKED") {
                        Some(i) => drop(flags.remove(i)),
                        None => flags.push("PACKED"),
                    }
                }
                if bits & 2 != 0 {
                    flags.push("REQUIRED");
                }
                if bits & 4 != 0 {
                    flags.push("IMPLICIT");
                }
                *checked.last_mut()? |= bits & 8 != 0;
            }
            b'_'..=b'~' => {
                let skip = number(text, &mut at, b'_', b'~')?;
                last = last.checked_add(skip)?.checked_sub(1)?;
            }
            b'^' => {
                at += 1;
                oneofs(text, at, &mut fields)?;
                break;
            }
            _ => return None,
        }
    }
    for (field, checked) in fields.iter_mut().zip(checked) {
        // Text that is not checked is stored like bytes.
        if field.kind == "Str" && !checked && !checked_by_default {
            field.kind = "Bytes";
        }
    }
    Some(Message { fields, map })
}
fn oneofs(text: &[u8], mut at: usize, fields: &mut [Field]) -> Option<()> {
    let mut oneof = 1;
    while let Some(&c) = text.get(at) {
        match c {
            b'~' => oneof += 1,
            b'|' => {}
            _ => {
                let member = number(text, &mut at, b' ', b'b')?;
                fields.iter_mut().find(|f| f.number == member)?.oneof = oneof;
                continue;
            }
        }
        at += 1;
    }
    Some(())
}

/// Values of a closed enum, sorted.
fn decode_enum(text: &[u8]) -> Option<Vec<i32>> {
    let mut values = Vec::new();
    let (mut at, mut base) = (1, 0u32);
    while let Some(&c) = text.get(at) {
        if c <= b'A' {
            at += 1;
            let mask = from92(c)?;
            values.extend(
                (0..5)
                    .filter(|bit| mask >> bit & 1 != 0)
                    .map(|bit| base.wrapping_add(bit) as i32),
            );
            base = base.wrapping_add(5);
        } else {
            let start = at;
            base = base.wrapping_add(number(text, &mut at, b'_', b'~')?);
            if at == start {
                return None;
            }
        }
    }
    values.sort_unstable();
    values.dedup();
    Some(values)
}

/// The two bytes of a field's tag on the wire, if it has that many.
fn two_byte_tag(field: &Field) -> Option<u16> {
    let wire_type = match field.kind {
        _ if field.flags.contains(&"PACKED") => 2,
        "F64" => 1,
        "Str" | "Bytes" | "Msg" => 2,
        "Group" => 3,
        "F32" => 5,
        _ => 0,
    };
    let tag = field.number << 3 | wire_type;
    (128..1 << 14)
        .contains(&tag)
        .then_some((tag & 127 | 128 | tag >> 7 << 8) as u16)
}

/// The multiplier and the shift for the kernel's table of two-byte tags, with few
/// or no collisions. A copy of `kernel::table::choose_hash`: this file is
/// also compiled alone. The kernel accepts any choice.
fn choose_hash(fields: &[Field]) -> (u32, u32) {
    let tags: Vec<u16> = fields.iter().filter_map(two_byte_tag).collect();
    let mut log = tags.len().next_power_of_two().ilog2().max(1);
    let mut state = 0x9e37_79b9_u32;
    let mut best = (usize::MAX, 1, 32 - log);
    loop {
        let mut taken = vec![false; 1 << log];
        for _ in 0..1000 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let (mul, shift) = (state | 1, 32 - log);
            taken.fill(false);
            let slot = |tag: u16| (u32::from(tag).wrapping_mul(mul) >> shift) as usize;
            let lost = tags
                .iter()
                .filter(|&&tag| std::mem::replace(&mut taken[slot(tag)], true));
            let lost = lost.take(best.0).count();
            if lost < best.0 {
                best = (lost, mul, shift);
            }
            if lost == 0 {
                return (mul, shift);
            }
        }
        if 1 << log >= tags.len() * 4 {
            return (best.1, best.2);
        }
        log += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(text: &str) -> Vec<(u32, &'static str, String, u32)> {
        let message = decode(text.as_bytes()).unwrap();
        let all = message.fields.into_iter();
        all.map(|f| (f.number, f.kind, f.flags.join(" "), f.oneof))
            .collect()
    }

    #[test]
    fn descriptors_give_kinds_flags_and_oneofs() {
        // Closed enums, a packed and an expanded list, a map and a oneof.
        let all = fields("$N4HHMG41T03BG^&|(|)|*");
        let kinds: Vec<_> = all.iter().map(|f| f.1).collect();
        assert_eq!(
            kinds,
            [
                "Enum", "Enum", "Enum", "Msg", "Enum", "Str", "Bytes", "Msg", "V32", "Msg"
            ]
        );
        assert_eq!(all[1].2, "REPEATED PACKED");
        assert_eq!(all[2].2, "REPEATED");
        assert_eq!(all[8].2, "REPEATED SIGNED PACKED");
        let members: Vec<_> = all.iter().filter(|f| f.3 == 1).map(|f| f.0).collect();
        assert_eq!(members, [5, 6, 7, 8]);
        assert_eq!(fields("$n`(")[0].0, 47);
    }

    #[test]
    fn enum_descriptors_give_all_values() {
        assert_eq!(decode_enum(b"!)y~~~~~b!").unwrap(), [-1, 0, 1, 2]);
        assert_eq!(decode_enum(b"!").unwrap(), Vec::<i32>::new());
    }

    #[test]
    fn paths_are_seen_from_the_message_that_uses_them() {
        let layouts = Layouts::default();
        let path = |item: &str, from: &[&str], to: &[&str]| {
            let own = |names: &[&str]| names.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            layouts.path(item, &own(from), &own(to)).unwrap()
        };
        let item = "<super::foo_proto::Foo as Trait>::mini_table()";
        assert_eq!(path(item, &[], &[]), "super::foo_proto::Foo");
        assert_eq!(path(item, &[], &["outer"]), "super::super::foo_proto::Foo");
        assert_eq!(
            path("<super::Foo as T>::x()", &["a", "b"], &["a"]),
            "super::a::Foo"
        );
        assert_eq!(path("<crate::Foo as T>::x()", &["a"], &[]), "crate::Foo");
    }
}
