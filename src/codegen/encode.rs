//! MX-01 split of `super`: encode (mechanical move, no behavior change).

use super::*;
use crate::dynamic::{Cardinality, FieldDescriptor, FieldType, MessageDescriptor};
use std::borrow::Cow;

pub(crate) fn wire_const(ty: FieldType) -> Cow<'static, str> {
    match ty {
        FieldType::Fixed64 | FieldType::Sfixed64 | FieldType::Double => {
            runtime_path("::pbrs::rt::WIRE_I64")
        }
        FieldType::Fixed32 | FieldType::Sfixed32 | FieldType::Float => {
            runtime_path("::pbrs::rt::WIRE_I32")
        }
        FieldType::String | FieldType::Bytes | FieldType::Message | FieldType::Group => {
            runtime_path("::pbrs::rt::WIRE_LEN")
        }
        _ => runtime_path("::pbrs::rt::WIRE_VARINT"),
    }
}

pub(crate) fn implicit_present(path: &str, ty: FieldType) -> String {
    match ty {
        FieldType::Bool => path.to_string(),
        FieldType::Float | FieldType::Double => format!("{path}.to_bits() != 0"),
        FieldType::String | FieldType::Bytes => format!("!{path}.is_empty()"),
        _ => format!("{path} != 0"),
    }
}

pub(crate) fn map_key_ty(field: &FieldDescriptor) -> FieldType {
    field
        .message
        .as_ref()
        .and_then(|e| e.field(1))
        .map(|f| f.field_type)
        .unwrap_or(FieldType::String)
}

pub(crate) fn map_val_ty(field: &FieldDescriptor) -> FieldType {
    field
        .message
        .as_ref()
        .and_then(|e| e.field(2))
        .map(|f| f.field_type)
        .unwrap_or(FieldType::Int32)
}

pub(crate) fn packed_len_expr(v: &str, ty: FieldType) -> String {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::Fixed64 | FieldType::Sfixed64 | FieldType::Double => "8".into(),
        FieldType::Fixed32 | FieldType::Sfixed32 | FieldType::Float => "4".into(),
        FieldType::Sint32 => {
            format!("{runtime}::rt::varint_len({runtime}::rt::encode_zigzag32({v}))")
        }
        FieldType::Sint64 => {
            format!("{runtime}::rt::varint_len({runtime}::rt::encode_zigzag64({v}))")
        }
        FieldType::Bool => format!("{runtime}::rt::varint_len(u64::from({v}))"),
        _ => format!("{runtime}::rt::varint_len(({v}) as u64)"),
    }
}

pub(crate) fn write_packed_stmt(out: &str, v: &str, ty: FieldType) -> String {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::Double => format!("({out}).extend_from_slice(&({v}).to_bits().to_le_bytes())"),
        FieldType::Float => format!("({out}).extend_from_slice(&({v}).to_bits().to_le_bytes())"),
        FieldType::Fixed64 => format!("({out}).extend_from_slice(&({v}).to_le_bytes())"),
        FieldType::Sfixed64 => format!("({out}).extend_from_slice(&(({v}) as u64).to_le_bytes())"),
        FieldType::Fixed32 => format!("({out}).extend_from_slice(&({v}).to_le_bytes())"),
        FieldType::Sfixed32 => format!("({out}).extend_from_slice(&(({v}) as u32).to_le_bytes())"),
        FieldType::Sint32 => {
            format!("{runtime}::rt::encode_varint({out}, {runtime}::rt::encode_zigzag32({v}))")
        }
        FieldType::Sint64 => {
            format!("{runtime}::rt::encode_varint({out}, {runtime}::rt::encode_zigzag64({v}))")
        }
        FieldType::Bool => format!("{runtime}::rt::encode_varint({out}, u64::from({v}))"),
        _ => format!("{runtime}::rt::encode_varint({out}, {v} as u64)"),
    }
}

pub(crate) fn emit_size(src: &mut String, f: &FieldDescriptor, p: &str) {
    let runtime = runtime_crate_path();
    let id = field_id(f);
    let fld = format!("{p}.{id}");
    let num = f.number;
    if f.is_map {
        let _ = writeln!(src, "        if !{fld}.is_empty() {{");
        let _ = writeln!(src, "        for (k, v) in {fld}.pairs() {{");
        let key_sz = map_key_size(map_key_ty(f), "k");
        let val_sz = map_val_size(map_val_ty(f), "v");
        let _ = writeln!(src, "            let inner = {key_sz} + {val_sz};");
        let _ = writeln!(
            src,
            "            n += {runtime}::rt::key_len_value_len({num}, inner);"
        );
        let _ = writeln!(src, "        }}");
        let _ = writeln!(src, "        }}");
        return;
    }
    if f.cardinality == Cardinality::Repeated {
        if f.field_type == FieldType::String || f.field_type == FieldType::Bytes {
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ n += {runtime}::rt::key_len_value_len({num}, t.as_bytes().len() as u64); }}"
            );
        } else if f.field_type == FieldType::Group || f.delimited {
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ n += {runtime}::rt::tag_len({num}, {runtime}::rt::WIRE_SGROUP) + t.compute_size() + {runtime}::rt::tag_len({num}, {runtime}::rt::WIRE_EGROUP); }}"
            );
        } else if f.field_type == FieldType::Message {
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ n += {runtime}::rt::key_len_value_len({num}, t.compute_size()); }}"
            );
        } else if is_memcpy_packed(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(p) = {fld}.fixed_run_bytes() {{ n += {runtime}::rt::key_len_value_len({num}, p.len() as u64); }}"
            );
        } else if f.packed && f.field_type.is_packable() {
            let plen = packed_len_expr("*t", f.field_type);
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(p) = {fld}.packed_bytes() {{ n += {runtime}::rt::key_len_value_len({num}, p.len() as u64); }} else if !{fld}.is_empty() {{ let mut payload = 0u64; for t in {fld}.iter() {{ payload += {plen}; }} n += {runtime}::rt::key_len_value_len({num}, payload); }}"
            );
        } else {
            let plen = packed_len_expr("*t", f.field_type);
            let w = wire_const(f.field_type);
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ n += {runtime}::rt::tag_len({num}, {w}) + {plen}; }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::Group || f.delimited {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(m) = &{fld} {{ n += {runtime}::rt::tag_len({num}, {runtime}::rt::WIRE_SGROUP) + m.compute_size() + {runtime}::rt::tag_len({num}, {runtime}::rt::WIRE_EGROUP); }}"
        );
        return;
    }
    if f.field_type == FieldType::Message {
        if is_lazy_msg(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(p) = {fld}.wire_bytes() {{ n += {runtime}::rt::key_len_value_len({num}, p.len() as u64); }} else if let ::core::option::Option::Some(m) = {fld}.as_deref() {{ n += {runtime}::rt::key_len_value_len({num}, m.compute_size()); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(m) = &{fld} {{ n += {runtime}::rt::key_len_value_len({num}, m.compute_size()); }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::String || f.field_type == FieldType::Bytes {
        if is_option(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(s) = &{fld} {{ n += {runtime}::rt::key_len_value_len({num}, s.as_bytes().len() as u64); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        {{ let bytes = {fld}.as_bytes(); if !bytes.is_empty() {{ n += {runtime}::rt::key_len_value_len({num}, bytes.len() as u64); }} }}"
            );
        }
        return;
    }
    let sz = packed_len_expr("v", f.field_type);
    let w = wire_const(f.field_type);
    if is_option(f) && f.field_type == FieldType::Bool {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(v) = {fld}.get() {{ n += {runtime}::rt::tag_len({num}, {w}) + {sz}; }}"
        );
    } else if is_option(f) {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(v) = {fld} {{ n += {runtime}::rt::tag_len({num}, {w}) + {sz}; }}"
        );
    } else {
        let pred = implicit_present(&fld, f.field_type);
        let sz2 = packed_len_expr(&fld, f.field_type);
        let _ = writeln!(
            src,
            "        if {pred} {{ n += {runtime}::rt::tag_len({num}, {w}) + {sz2}; }}"
        );
    }
}

pub(crate) fn map_key_size(ty: FieldType, var: &str) -> String {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::String => {
            format!("{runtime}::rt::key_len_value_len(1, {var}.as_bytes().len() as u64)")
        }
        FieldType::Bool => format!(
            "{runtime}::rt::tag_len(1, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len(u64::from(*{var}))"
        ),
        FieldType::Fixed32 | FieldType::Sfixed32 => {
            runtime_path("::pbrs::rt::tag_len(1, ::pbrs::rt::WIRE_I32) + 4").into()
        }
        FieldType::Fixed64 | FieldType::Sfixed64 => {
            runtime_path("::pbrs::rt::tag_len(1, ::pbrs::rt::WIRE_I64) + 8").into()
        }
        FieldType::Sint32 => format!(
            "{runtime}::rt::tag_len(1, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len({runtime}::rt::encode_zigzag32(*{var}))"
        ),
        FieldType::Sint64 => format!(
            "{runtime}::rt::tag_len(1, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len({runtime}::rt::encode_zigzag64(*{var}))"
        ),
        FieldType::Uint32 => format!(
            "{runtime}::rt::tag_len(1, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len(u64::from(*{var}))"
        ),
        FieldType::Uint64 => {
            format!(
                "{runtime}::rt::tag_len(1, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len(*{var})"
            )
        }
        _ => format!(
            "{runtime}::rt::tag_len(1, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len((*{var}) as u64)"
        ),
    }
}

pub(crate) fn map_val_size(ty: FieldType, var: &str) -> String {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::String | FieldType::Bytes => {
            format!("{runtime}::rt::key_len_value_len(2, {var}.as_bytes().len() as u64)")
        }
        FieldType::Message | FieldType::Group => {
            format!("{runtime}::rt::key_len_value_len(2, {var}.compute_size())")
        }
        FieldType::Bool => {
            format!(
                "{runtime}::rt::tag_len(2, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len(u64::from(*{var}))"
            )
        }
        FieldType::Float => runtime_path("::pbrs::rt::tag_len(2, ::pbrs::rt::WIRE_I32) + 4").into(),
        FieldType::Double => {
            runtime_path("::pbrs::rt::tag_len(2, ::pbrs::rt::WIRE_I64) + 8").into()
        }
        FieldType::Fixed32 | FieldType::Sfixed32 => {
            runtime_path("::pbrs::rt::tag_len(2, ::pbrs::rt::WIRE_I32) + 4").into()
        }
        FieldType::Fixed64 | FieldType::Sfixed64 => {
            runtime_path("::pbrs::rt::tag_len(2, ::pbrs::rt::WIRE_I64) + 8").into()
        }
        FieldType::Sint32 => format!(
            "{runtime}::rt::tag_len(2, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len({runtime}::rt::encode_zigzag32(*{var}))"
        ),
        FieldType::Sint64 => format!(
            "{runtime}::rt::tag_len(2, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len({runtime}::rt::encode_zigzag64(*{var}))"
        ),
        FieldType::Uint32 => format!(
            "{runtime}::rt::tag_len(2, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len(u64::from(*{var}))"
        ),
        FieldType::Uint64 => {
            format!(
                "{runtime}::rt::tag_len(2, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len(*{var})"
            )
        }
        _ => format!(
            "{runtime}::rt::tag_len(2, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len((*{var}) as u64)"
        ),
    }
}

pub(crate) fn emit_write(src: &mut String, f: &FieldDescriptor, p: &str) {
    let runtime = runtime_crate_path();
    let id = field_id(f);
    let fld = format!("{p}.{id}");
    let num = f.number;
    if f.is_map {
        let kty = map_key_ty(f);
        let vty = map_val_ty(f);
        let _ = writeln!(src, "        if !{fld}.is_empty() {{");
        let _ = writeln!(src, "        for (k, v) in {fld}.pairs() {{");
        let _ = writeln!(
            src,
            "            let inner = {} + {};",
            map_key_size(kty, "k"),
            map_val_size(vty, "v")
        );
        let _ = writeln!(
            src,
            "            {runtime}::rt::encode_tag(out, {num}, {runtime}::rt::WIRE_LEN); {runtime}::rt::encode_varint(out, inner);"
        );
        emit_map_key_write(src, kty);
        if vty == FieldType::Bytes && is_selected_bytes(f) {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_proto_bytes_field_shared(out, 2, v);"
            );
        } else {
            emit_map_val_write(src, vty);
        }
        let _ = writeln!(src, "        }}");
        let _ = writeln!(src, "        }}");
        return;
    }
    if f.cardinality == Cardinality::Repeated {
        if f.field_type == FieldType::Bytes {
            let encode = if is_selected_bytes(f) {
                "encode_proto_bytes_field_shared"
            } else {
                "encode_len_field_shared"
            };
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ {runtime}::rt::{encode}(out, {num}, t); }}"
            );
        } else if f.field_type == FieldType::String {
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ {runtime}::rt::encode_len_field(out, {num}, t.as_bytes()); }}"
            );
        } else if f.field_type == FieldType::Group || f.delimited {
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ {runtime}::rt::encode_tag(out, {num}, {runtime}::rt::WIRE_SGROUP); t.write_to(out); {runtime}::rt::encode_tag(out, {num}, {runtime}::rt::WIRE_EGROUP); }}"
            );
        } else if f.field_type == FieldType::Message {
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ {runtime}::rt::encode_len_header(out, {num}, t.compute_size()); t.write_to(out); }}"
            );
        } else if is_memcpy_packed(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(p) = {fld}.fixed_run_bytes() {{ {runtime}::rt::encode_len_field(out, {num}, p); }}"
            );
        } else if f.packed && f.field_type.is_packable() {
            let plen = packed_len_expr("*t", f.field_type);
            let stmt = write_packed_stmt("out", "*t", f.field_type);
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(p) = {fld}.packed_bytes() {{ {runtime}::rt::encode_len_header(out, {num}, p.len() as u64); out.extend_from_slice(p); }} else if !{fld}.is_empty() {{ let mut payload = 0u64; for t in {fld}.iter() {{ payload += {plen}; }} {runtime}::rt::encode_len_header(out, {num}, payload); for t in {fld}.iter() {{ {stmt}; }} }}"
            );
        } else {
            let w = wire_const(f.field_type);
            let stmt = write_packed_stmt("out", "*t", f.field_type);
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ {runtime}::rt::encode_tag(out, {num}, {w}); {stmt}; }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::Group || f.delimited {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(m) = &{fld} {{ {runtime}::rt::encode_tag(out, {num}, {runtime}::rt::WIRE_SGROUP); m.write_to(out); {runtime}::rt::encode_tag(out, {num}, {runtime}::rt::WIRE_EGROUP); }}"
        );
        return;
    }
    if f.field_type == FieldType::Message {
        if is_lazy_msg(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(p) = {fld}.wire_bytes() {{ {runtime}::rt::encode_len_header(out, {num}, p.len() as u64); if !out.supports_shared() || p.len() < {runtime}::rt::SHARED_SEND_THRESHOLD || !{fld}.put_shared_cached_payload(out) {{ out.extend_from_slice(p); }} }} else if let ::core::option::Option::Some(m) = {fld}.as_deref() {{ {runtime}::rt::encode_len_header(out, {num}, m.compute_size()); m.write_to(out); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(m) = &{fld} {{ {runtime}::rt::encode_len_header(out, {num}, m.compute_size()); m.write_to(out); }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::Bytes {
        // PK-11: large bytes fields share their buffer with segmented sinks.
        let encode = if is_selected_bytes(f) {
            "encode_proto_bytes_field_shared"
        } else {
            "encode_len_field_shared"
        };
        if is_option(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(s) = &{fld} {{ {runtime}::rt::{encode}(out, {num}, s); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        if !{fld}.is_empty() {{ {runtime}::rt::{encode}(out, {num}, &{fld}); }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::String {
        if is_option(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(s) = &{fld} {{ {runtime}::rt::encode_len_field(out, {num}, s.as_bytes()); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        {{ let bytes = {fld}.as_bytes(); if !bytes.is_empty() {{ {runtime}::rt::encode_len_field(out, {num}, bytes); }} }}"
            );
        }
        return;
    }
    let w = wire_const(f.field_type);
    if is_option(f) && f.field_type == FieldType::Bool {
        let stmt = write_packed_stmt("out", "v", f.field_type);
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(v) = {fld}.get() {{ {runtime}::rt::encode_tag(out, {num}, {w}); {stmt}; }}"
        );
    } else if is_option(f) {
        let stmt = write_packed_stmt("out", "v", f.field_type);
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(v) = {fld} {{ {runtime}::rt::encode_tag(out, {num}, {w}); {stmt}; }}"
        );
    } else {
        let pred = implicit_present(&fld, f.field_type);
        let stmt = write_packed_stmt("out", &fld, f.field_type);
        let _ = writeln!(
            src,
            "        if {pred} {{ {runtime}::rt::encode_tag(out, {num}, {w}); {stmt}; }}"
        );
    }
}

pub(crate) fn emit_map_key_write(src: &mut String, ty: FieldType) {
    emit_map_scalar_write(src, 1, "k", ty);
}

pub(crate) fn emit_map_val_write(src: &mut String, ty: FieldType) {
    emit_map_scalar_write(src, 2, "v", ty);
}

pub(crate) fn emit_map_scalar_write(src: &mut String, n: u32, var: &str, ty: FieldType) {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::String | FieldType::Bytes => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_len_field(out, {n}, {var}.as_bytes());"
            );
        }
        FieldType::Message | FieldType::Group => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_len_header(out, {n}, {var}.compute_size()); {var}.write_to(out);"
            );
        }
        FieldType::Float => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_I32); out.extend_from_slice(&{var}.to_bits().to_le_bytes());"
            );
        }
        FieldType::Double => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_I64); out.extend_from_slice(&{var}.to_bits().to_le_bytes());"
            );
        }
        FieldType::Fixed32 => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_I32); out.extend_from_slice(&{var}.to_le_bytes());"
            );
        }
        FieldType::Sfixed32 => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_I32); out.extend_from_slice(&(*{var} as u32).to_le_bytes());"
            );
        }
        FieldType::Fixed64 => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_I64); out.extend_from_slice(&{var}.to_le_bytes());"
            );
        }
        FieldType::Sfixed64 => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_I64); out.extend_from_slice(&(*{var} as u64).to_le_bytes());"
            );
        }
        FieldType::Sint32 => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_VARINT); {runtime}::rt::encode_varint(out, {runtime}::rt::encode_zigzag32(*{var}));"
            );
        }
        FieldType::Sint64 => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_VARINT); {runtime}::rt::encode_varint(out, {runtime}::rt::encode_zigzag64(*{var}));"
            );
        }
        FieldType::Bool => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_VARINT); {runtime}::rt::encode_varint(out, u64::from(*{var}));"
            );
        }
        FieldType::Uint64 => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_VARINT); {runtime}::rt::encode_varint(out, *{var});"
            );
        }
        _ => {
            let _ = writeln!(
                src,
                "            {runtime}::rt::encode_tag(out, {n}, {runtime}::rt::WIRE_VARINT); {runtime}::rt::encode_varint(out, *{var} as u64);"
            );
        }
    }
}

pub(crate) fn field_can_share_bytes(f: &FieldDescriptor) -> bool {
    if f.is_map {
        let vty = map_val_ty(f);
        (vty == FieldType::Bytes && is_selected_bytes(f))
            || vty == FieldType::Message
            || vty == FieldType::Group
    } else {
        matches!(
            f.field_type,
            FieldType::Bytes | FieldType::Message | FieldType::Group
        ) || f.delimited
    }
}

pub(crate) fn message_can_share_bytes(desc: &MessageDescriptor) -> bool {
    !desc.message_set_wire_format && desc.fields.values().any(field_can_share_bytes)
}

pub(crate) fn emit_shared_size(src: &mut String, f: &FieldDescriptor, p: &str) {
    if !field_can_share_bytes(f) {
        return;
    }
    let runtime = runtime_crate_path();
    let id = field_id(f);
    let fld = format!("{p}.{id}");
    if f.is_map {
        let vty = map_val_ty(f);
        if vty == FieldType::Bytes && is_selected_bytes(f) {
            let _ = writeln!(
                src,
                "        if !{fld}.is_empty() {{ for (_, v) in {fld}.pairs() {{ n = n.saturating_add({runtime}::rt::shared_len_proto(v)); }} }}"
            );
        } else if vty == FieldType::Message || vty == FieldType::Group {
            let _ = writeln!(
                src,
                "        if !{fld}.is_empty() {{ for (_, v) in {fld}.pairs() {{ n = n.saturating_add({runtime}::Serialize::shared_bytes_len(v)); }} }}"
            );
        }
        return;
    }
    if f.cardinality == Cardinality::Repeated {
        if f.field_type == FieldType::Bytes {
            let helper = if is_selected_bytes(f) {
                "shared_len_proto"
            } else {
                "shared_len_lazy"
            };
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ n = n.saturating_add({runtime}::rt::{helper}(t)); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        for t in {fld}.iter() {{ n = n.saturating_add({runtime}::Serialize::shared_bytes_len(t)); }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::Group || f.delimited {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(m) = {fld}.as_deref() {{ n = n.saturating_add({runtime}::Serialize::shared_bytes_len(m)); }}"
        );
        return;
    }
    if f.field_type == FieldType::Message {
        if is_lazy_msg(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(w) = {fld}.cached_wire() {{ n = n.saturating_add({runtime}::rt::shared_len_wire(w)); }} else if let ::core::option::Option::Some(m) = {fld}.as_deref() {{ n = n.saturating_add({runtime}::Serialize::shared_bytes_len(m)); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(m) = {fld}.as_deref() {{ n = n.saturating_add({runtime}::Serialize::shared_bytes_len(m)); }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::Bytes {
        let helper = if is_selected_bytes(f) {
            "shared_len_proto"
        } else {
            "shared_len_lazy"
        };
        if is_option(f) {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(s) = &{fld} {{ n = n.saturating_add({runtime}::rt::{helper}(s)); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        if !{fld}.is_empty() {{ n = n.saturating_add({runtime}::rt::{helper}(&{fld})); }}"
            );
        }
    }
}
