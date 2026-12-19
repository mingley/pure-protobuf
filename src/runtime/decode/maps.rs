//! Resolve a map entry schema once per contiguous run. Commit complete
//! entries even when a later value fails, matching ordinary merge semantics.
use super::{
    DecodeContext, EMPTY_BYTES, FieldKind, FieldType, MessagePtr, MiniField, ParseError,
    UnknownField, WIRE_I32, WIRE_I64, WIRE_LEN, WIRE_VARINT, consume_same_tag, decode_into,
    decode_one, decode_scalar, decode_tag, decode_varint, decode_zigzag32, decode_zigzag64,
    descend, field_wire_type, read_fixed32, read_fixed64, read_len_bytes, read_string_bytes,
    required::check_map_child, skip_field_with_number_and_depth,
};
use crate::runtime::{MiniTable, map::MapStorage};

pub(super) fn decode_run(
    ptr: MessagePtr<()>,
    idx: usize,
    f: &MiniField,
    buf: &[u8],
    pos: &mut usize,
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<(), ParseError> {
    // Consecutive entries share the parent slot and a single borrow.
    // Keep successful entries even if the last field is malformed.
    // SAFETY: parsing has exclusive access to this live message.
    let existing = unsafe { ptr.get_map_at_index(idx as u32) };
    let mut fresh = Vec::new();
    // SAFETY: the map belongs to this message. Each entry's children
    // are newly allocated and cannot recursively access the parent.
    let mut edits = existing.map(|map| unsafe { (*map).entries.borrow_mut() });
    let items = edits.as_deref_mut().unwrap_or(&mut fresh);
    let start = items.len();
    // SAFETY: the linked entry table is immutable throughout the frame.
    let fields = MapFields::new(unsafe { f.sub.0.as_ref() });
    let result = (|| loop {
        let payload = read_string_bytes(buf, pos, false)?;
        let entry_depth = descend(depth)?;
        if let Some(entry) = fields.decode(payload, context, entry_depth)? {
            items.push(entry);
        } else {
            // Unknown entries, including an unrecognized closed enum,
            // remain in the parent and never overwrite valid values.
            ptr.data_mut()
                .unknown
                .fields
                .push(UnknownField::LengthDelimited {
                    number: f.number,
                    value: payload.to_vec(),
                });
        }
        if !consume_same_tag(f.number, buf, pos) {
            return Ok(());
        }
    })();
    if items.len() != start {
        if let Some(map) = existing {
            if context.maps.last().copied() != Some(map) {
                context.maps.push(map);
            }
        } else {
            let map = context.arena.alloc_map_storage(MapStorage::parsed(fresh));
            ptr.set_decoded_slot(idx, f, FieldKind::Map(map));
        }
    }
    result
}

// Resolve the entry schema once per consecutive map field run.
pub(super) struct MapFields<'a> {
    key: Option<&'a MiniField>,
    value: Option<&'a MiniField>,
    verify_key: bool,
    verify_value: bool,
}

impl<'a> MapFields<'a> {
    pub(super) fn new(table: Option<&'a MiniTable>) -> Self {
        let key = table.and_then(|t| t.fields.iter().find(|f| f.number == 1));
        let value = table.and_then(|t| t.fields.iter().find(|f| f.number == 2));
        let verify =
            |field: Option<&MiniField>| table.zip(field).is_some_and(|(t, f)| t.verifies_utf8(f));
        Self {
            key,
            value,
            verify_key: verify(key),
            verify_value: verify(value),
        }
    }

    // A linked key's wire type was checked by the caller. Hand-built
    // tables without a key descriptor retain their length-delimited fallback.
    #[inline]
    fn read_key(
        &self,
        wire: u32,
        buf: &[u8],
        pos: &mut usize,
        depth: u32,
    ) -> Result<Option<Vec<u8>>, ParseError> {
        let key = match self.key.map(|k| k.ty) {
            Some(FieldType::String | FieldType::Bytes) | None if wire == WIRE_LEN => {
                read_string_bytes(buf, pos, self.verify_key)?.to_vec()
            }
            Some(FieldType::Bool) => vec![u8::from(decode_varint(buf, pos)? != 0)],
            Some(FieldType::Fixed32 | FieldType::SFixed32) => {
                read_fixed32(buf, pos)?.to_le_bytes().to_vec()
            }
            Some(FieldType::Fixed64 | FieldType::SFixed64) => {
                read_fixed64(buf, pos)?.to_le_bytes().to_vec()
            }
            Some(FieldType::SInt32) => decode_zigzag32(decode_varint(buf, pos)?)
                .to_le_bytes()
                .to_vec(),
            Some(FieldType::SInt64) => decode_zigzag64(decode_varint(buf, pos)?)
                .to_le_bytes()
                .to_vec(),
            Some(FieldType::Int64 | FieldType::UInt64) => {
                decode_varint(buf, pos)?.to_le_bytes().to_vec()
            }
            Some(_) if wire == WIRE_VARINT => {
                (decode_varint(buf, pos)? as i32).to_le_bytes().to_vec()
            }
            _ => {
                skip_field_with_number_and_depth(buf, pos, 1, wire, depth)?;
                return Ok(None);
            }
        };
        Ok(Some(key))
    }

    pub(super) fn decode(
        &self,
        buf: &[u8],
        context: &mut DecodeContext<'_>,
        depth: u32,
    ) -> Result<Option<(Vec<u8>, FieldKind)>, ParseError> {
        if depth > crate::RECURSION_LIMIT {
            return Err(ParseError::new("recursion limit exceeded"));
        }
        let mut key = Vec::new();
        let key_field = self.key;
        let value_field = self.value;
        let mut val = FieldKind::Empty;
        let mut entry_unknown = false;
        let mut pos = 0usize;
        // The leading key and scalar value of a map entry have one-byte
        // tags. Additional or reordered fields resume the regular decoder.
        if let (Some(k), Some(v)) = (key_field, value_field) {
            let wire = field_wire_type(k.ty);
            if buf.first() == Some(&(8 | wire as u8)) {
                pos = 1;
                key = self
                    .read_key(wire, buf, &mut pos, depth)?
                    .unwrap_or_default();
                let wire = field_wire_type(v.ty);
                if matches!(wire, WIRE_VARINT | WIRE_I32 | WIRE_I64)
                    && buf.get(pos) == Some(&(16 | wire as u8))
                {
                    pos += 1;
                    val = decode_scalar(v.ty, buf, &mut pos)?;
                    if let FieldKind::I32(number) = val {
                        entry_unknown = !v.accepts_enum(number);
                    }
                    if pos == buf.len() {
                        return Ok((!entry_unknown).then_some((key, val)));
                    }
                }
            }
        }
        while pos < buf.len() {
            let (num, wire) = decode_tag(buf, &mut pos)?;
            let field = match num {
                1 => key_field,
                2 => value_field,
                _ => None,
            };
            if let Some(field) = field {
                if wire != field_wire_type(field.ty) {
                    entry_unknown |= value_field.is_some();
                    skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                    continue;
                }
            }
            match num {
                1 => {
                    if let Some(next) = self.read_key(wire, buf, &mut pos, depth)? {
                        key = next;
                    }
                }
                2 => {
                    if let Some(f) = field {
                        if f.ty == FieldType::Message {
                            let payload = read_len_bytes(buf, &mut pos)?;
                            let child_depth = descend(depth)?;
                            let child = match val {
                                FieldKind::Msg(child) if !child.is_null() => child,
                                _ => context.arena.alloc_msg(f.sub),
                            };
                            decode_into(child, payload, context, child_depth)?;
                            // SAFETY: child is live in this parse's arena.
                            context.note_map_value(f.sub, unsafe { &(*child).slots });
                            val = FieldKind::Msg(child);
                            continue;
                        }
                        val =
                            decode_one(f, buf, &mut pos, wire, context, depth, self.verify_value)?;
                        if let FieldKind::I32(number) = val {
                            entry_unknown |= !f.accepts_enum(number);
                        }
                    } else if wire == WIRE_VARINT {
                        val = FieldKind::I32(decode_varint(buf, &mut pos)? as i32);
                    } else {
                        skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                    }
                }
                _ => {
                    entry_unknown |= value_field.is_some();
                    skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                }
            }
        }
        if let Some(field) =
            value_field.filter(|f| matches!(f.ty, FieldType::Message | FieldType::Group))
        {
            if matches!(val, FieldKind::Empty) {
                // An omitted value has no presence bits and consumes no wire level.
                context.note_map_value(field.sub, &[]);
            }
            if entry_unknown && context.enforce_required && !context.missing_map_required {
                // The retained-tree walk cannot see nested children of a discarded entry.
                context.missing_map_required = check_map_child(val, field, depth).is_err();
            }
        }
        if entry_unknown {
            return Ok(None);
        }
        // Materialize absent values only for retained entries; supplied strings
        // and explicit submessages already own their arena storage.
        if let (FieldKind::Empty, Some(field)) = (val, value_field) {
            val = match field.ty {
                FieldType::Int32 | FieldType::SInt32 | FieldType::Enum => FieldKind::I32(0),
                FieldType::Int64 | FieldType::SInt64 => FieldKind::I64(0),
                FieldType::UInt32 | FieldType::Fixed32 | FieldType::SFixed32 => FieldKind::U32(0),
                FieldType::UInt64 | FieldType::Fixed64 | FieldType::SFixed64 => FieldKind::U64(0),
                FieldType::Float => FieldKind::F32(0.0),
                FieldType::Double => FieldKind::F64(0.0),
                FieldType::Bool => FieldKind::Bool(false),
                FieldType::String | FieldType::Bytes => FieldKind::Bytes(&EMPTY_BYTES),
                FieldType::Message | FieldType::Group => {
                    FieldKind::Msg(context.arena.alloc_msg(field.sub))
                }
            };
        }
        if key.is_empty() {
            let key_type = key_field.map(|f| f.ty);
            // An omitted key equals an explicitly encoded default key. Use the same
            // canonical bytes as the map accessors and the key decoder below.
            key = match key_type {
                Some(FieldType::Bool) => vec![0],
                Some(
                    FieldType::Int64
                    | FieldType::UInt64
                    | FieldType::SInt64
                    | FieldType::Fixed64
                    | FieldType::SFixed64,
                ) => 0u64.to_le_bytes().to_vec(),
                Some(
                    FieldType::Int32
                    | FieldType::UInt32
                    | FieldType::SInt32
                    | FieldType::Fixed32
                    | FieldType::SFixed32,
                ) => 0u32.to_le_bytes().to_vec(),
                _ => Vec::new(),
            };
        }
        Ok(Some((key, val)))
    }
}
