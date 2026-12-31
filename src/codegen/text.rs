//! MX-01 split of `super`: text (mechanical move, no behavior change).

use super::*;
use crate::dynamic::{Cardinality, FieldDescriptor, FieldType, MessageDescriptor, Presence};

pub(crate) fn text_write_named(f: &FieldDescriptor, name: &str, expr: &str) -> String {
    let runtime = runtime_crate_path();
    match f.field_type {
        FieldType::Bool => {
            format!("{runtime}::text::write_named_bool(out, indent, {name}, {expr})")
        }
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => {
            format!("{runtime}::text::write_named_int32(out, indent, {name}, {expr})")
        }
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => {
            format!("{runtime}::text::write_named_int64(out, indent, {name}, {expr})")
        }
        FieldType::Uint32 | FieldType::Fixed32 => {
            format!("{runtime}::text::write_named_uint32(out, indent, {name}, {expr})")
        }
        FieldType::Uint64 | FieldType::Fixed64 => {
            format!("{runtime}::text::write_named_uint64(out, indent, {name}, {expr})")
        }
        FieldType::Float => {
            format!("{runtime}::text::write_named_float(out, indent, {name}, {expr})")
        }
        FieldType::Double => {
            format!("{runtime}::text::write_named_double(out, indent, {name}, {expr})")
        }
        FieldType::String => {
            format!("{runtime}::text::write_named_string(out, indent, {name}, {expr}.as_bytes())")
        }
        FieldType::Bytes => {
            format!("{runtime}::text::write_named_string(out, indent, {name}, {expr})")
        }
        FieldType::Enum => {
            format!(
                "{{ let n = i32::from({expr}); {runtime}::text::write_named_enum(out, indent, {name}, {}, n); }}",
                enum_name_from_i32(f, "n")
            )
        }
        _ => format!("{runtime}::text::write_named_int32(out, indent, {name}, {expr})"),
    }
}

pub(crate) fn text_write_value(f: &FieldDescriptor, expr: &str) -> String {
    let runtime = runtime_crate_path();
    match f.field_type {
        FieldType::Bool => format!("out.push_str(if {expr} {{ \"true\" }} else {{ \"false\" }})"),
        FieldType::Float => format!("{runtime}::text::write_float_lit(out, {expr})"),
        FieldType::Double => format!("{runtime}::text::write_double_lit(out, {expr})"),
        FieldType::String => format!("{runtime}::text::write_bytes_lit({expr}.as_bytes(), out)"),
        FieldType::Bytes => format!("{runtime}::text::write_bytes_lit({expr}, out)"),
        FieldType::Enum => {
            format!(
                "{{ let n = i32::from({expr}); {runtime}::text::write_enum_lit(out, {}, n); }}",
                enum_name_from_i32(f, "n")
            )
        }
        FieldType::Int32
        | FieldType::Sint32
        | FieldType::Sfixed32
        | FieldType::Int64
        | FieldType::Sint64
        | FieldType::Sfixed64
        | FieldType::Uint32
        | FieldType::Fixed32
        | FieldType::Uint64
        | FieldType::Fixed64 => format!("{runtime}::text::write_int_lit(out, {expr})"),
        _ => format!("{runtime}::text::write_int_lit(out, {expr})"),
    }
}

pub(crate) fn text_decode_leaf(f: &FieldDescriptor, val: &str) -> String {
    match f.field_type {
        FieldType::Bool => format!("{val}.as_bool()?"),
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => format!("{val}.as_i32()?"),
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => format!("{val}.as_i64()?"),
        FieldType::Uint32 | FieldType::Fixed32 => format!("{val}.as_u32()?"),
        FieldType::Uint64 | FieldType::Fixed64 => format!("{val}.as_u64()?"),
        FieldType::Float => format!("{val}.as_f32()?"),
        FieldType::Double => format!("{val}.as_f64()?"),
        FieldType::String => format!("{val}.as_str()?"),
        FieldType::Bytes => format!("{val}.as_bytes()?"),
        FieldType::Enum => {
            enum_from_number(f, &format!("{val}.as_enum({})?", enum_lookup_closure(f)))
        }
        FieldType::Message | FieldType::Group => {
            format!("{}::from_text_value({val}.as_message()?)?", scalar_type(f))
        }
    }
}

pub(crate) fn text_map_key_write(ty: FieldType, k: &str) -> String {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::String => format!("{runtime}::text::write_bytes_lit({k}.as_bytes(), out)"),
        FieldType::Bool => format!("out.push_str(if {k} {{ \"true\" }} else {{ \"false\" }})"),
        _ => format!("{runtime}::text::write_int_lit(out, {k})"),
    }
}

pub(crate) fn text_map_key_default(ty: FieldType) -> &'static str {
    match ty {
        FieldType::String => "\"\"",
        FieldType::Bool => "false",
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => "0i64",
        FieldType::Uint32 | FieldType::Fixed32 => "0u32",
        FieldType::Uint64 | FieldType::Fixed64 => "0u64",
        _ => "0i32",
    }
}

pub(crate) fn text_map_val_default(f: &FieldDescriptor) -> String {
    match f.field_type {
        FieldType::String => "\"\"".into(),
        FieldType::Bytes => "::std::vec::Vec::<u8>::new()".into(),
        FieldType::Bool => "false".into(),
        FieldType::Float => "0.0f32".into(),
        FieldType::Double => "0.0f64".into(),
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => "0i64".into(),
        FieldType::Uint32 | FieldType::Fixed32 => "0u32".into(),
        FieldType::Uint64 | FieldType::Fixed64 => "0u64".into(),
        FieldType::Message | FieldType::Group => format!("{}::new()", scalar_type(f)),
        FieldType::Enum => format!("{}::default()", element_type(f)),
        _ => "0i32".into(),
    }
}

/// Streaming read expression for one scalar value (`reader` is in scope).
pub(crate) fn text_read_scalar(f: &FieldDescriptor) -> String {
    match f.field_type {
        FieldType::Bool => "reader.read_bool()?".into(),
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => "reader.read_i32()?".into(),
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => "reader.read_i64()?".into(),
        FieldType::Uint32 | FieldType::Fixed32 => "reader.read_u32()?".into(),
        FieldType::Uint64 | FieldType::Fixed64 => "reader.read_u64()?".into(),
        FieldType::Float => "reader.read_f32()?".into(),
        FieldType::Double => "reader.read_f64()?".into(),
        FieldType::String => "reader.read_string()?".into(),
        FieldType::Bytes => "reader.read_bytes()?".into(),
        FieldType::Enum => {
            enum_from_number(f, &format!("reader.read_enum({})?", enum_lookup_closure(f)))
        }
        FieldType::Message | FieldType::Group => {
            format!(
                "{{ let close = reader.enter_message()?; let sub = {}::from_text_reader(reader)?; reader.exit_message(close)?; sub }}",
                scalar_type(f)
            )
        }
    }
}

/// Owned default for a streaming map key (strings own; scalars copy).
fn text_stream_map_key_default(ty: FieldType) -> &'static str {
    match ty {
        FieldType::String => "::std::string::String::new()",
        _ => text_map_key_default(ty),
    }
}

/// Owned default for a streaming map value (strings own; the rest match [`text_map_val_default`]).
fn text_stream_map_val_default(f: &FieldDescriptor) -> String {
    match f.field_type {
        FieldType::String => "::std::string::String::new()".into(),
        _ => text_map_val_default(f),
    }
}

pub(crate) fn emit_typed_text(src: &mut String, desc: &MessageDescriptor) {
    let runtime = runtime_crate_path();
    let _ = writeln!(
        src,
        "    pub fn to_text(&self) -> ::core::result::Result<::std::string::String, {runtime}::SerializeError> {{"
    );
    let _ = writeln!(src, "        let mut out = ::std::string::String::new();");
    let _ = writeln!(src, "        self.write_text(&mut out, 0)?;");
    let _ = writeln!(src, "        ::core::result::Result::Ok(out)");
    let _ = writeln!(src, "    }}");
    let _ = writeln!(
        src,
        "    pub fn to_text_with_unknown(&self) -> ::core::result::Result<::std::string::String, {runtime}::SerializeError> {{"
    );
    let _ = writeln!(src, "        let mut out = ::std::string::String::new();");
    let _ = writeln!(src, "        self.write_text(&mut out, 0)?;");
    let _ = writeln!(
        src,
        "        {runtime}::text::write_unknown_fields(&self.unknown, &mut out, 0);"
    );
    let _ = writeln!(src, "        ::core::result::Result::Ok(out)");
    let _ = writeln!(src, "    }}");
    let _ = writeln!(
        src,
        "    pub fn from_text(text: &str) -> ::core::result::Result<Self, {runtime}::ParseError> {{"
    );
    let _ = writeln!(
        src,
        "        let mut reader = {runtime}::text::TextReader::new(text);"
    );
    let _ = writeln!(
        src,
        "        let msg = Self::from_text_reader(&mut reader)?;"
    );
    let _ = writeln!(src, "        reader.finish()?;");
    let _ = writeln!(src, "        ::core::result::Result::Ok(msg)");
    let _ = writeln!(src, "    }}");
    emit_write_text(src, desc);
    emit_from_text_reader(src, desc);
    emit_from_text_value(src, desc);
}

pub(crate) fn emit_write_text(src: &mut String, desc: &MessageDescriptor) {
    let runtime = runtime_crate_path();
    let _ = writeln!(
        src,
        "    pub fn write_text(&self, out: &mut ::std::string::String, indent: usize) -> ::core::result::Result<(), {runtime}::SerializeError> {{"
    );
    for f in desc.fields.values() {
        let id = field_id(f);
        let m = field_raw(f);
        let name = rust_str(&format_name(f, &f.name));
        let getter = format!("self.{id}()");
        if f.is_map {
            let kt = map_key_ty(f);
            let vf = map_value_field(f);
            let value_is_msg = vf.is_some_and(|v| v.field_type == FieldType::Message);
            let sort = if kt == FieldType::String {
                "items.sort_by(|(a, _), (b, _)| a.as_bytes().cmp(b.as_bytes()))"
            } else {
                "items.sort_by(|(a, _), (b, _)| a.cmp(b))"
            };
            let _ = writeln!(src, "        if !self.{id}().is_empty() {{");
            let _ = writeln!(
                src,
                "            let mut items: ::std::vec::Vec<_> = self.{id}().iter().collect();"
            );
            let _ = writeln!(src, "            {sort};");
            let _ = writeln!(src, "            for (k, v) in items {{");
            let key_write = text_map_key_write(kt, "k");
            if value_is_msg {
                let _ = writeln!(
                    src,
                    "                {runtime}::text::write_map_entry(out, indent, {name}, |out| {{ {key_write}; }}, |out| {{"
                );
                let _ = writeln!(src, "                    out.push_str(\"{{\\n\");");
                let _ = writeln!(src, "                    v.write_text(out, indent + 4)?;");
                let _ = writeln!(
                    src,
                    "                    {runtime}::text::pad(out, indent + 2);"
                );
                let _ = writeln!(src, "                    out.push_str(\"}}\\n\");");
                let _ = writeln!(src, "                    ::core::result::Result::Ok(())");
                let _ = writeln!(src, "                }}, true)?;");
            } else {
                let val_write = text_write_value(vf.unwrap_or(f), "v");
                let _ = writeln!(
                    src,
                    "                {runtime}::text::write_map_entry(out, indent, {name}, |out| {{ {key_write}; }}, |out| {{ {val_write}; ::core::result::Result::Ok(()) }}, false)?;"
                );
            }
            let _ = writeln!(src, "            }}");
            let _ = writeln!(src, "        }}");
        } else if f.cardinality == Cardinality::Repeated {
            if f.field_type == FieldType::Message {
                let _ = writeln!(src, "        for item in self.{id}() {{");
                let _ = writeln!(src, "            {runtime}::text::pad(out, indent);");
                let _ = writeln!(src, "            out.push_str({name});");
                let _ = writeln!(src, "            out.push_str(\" {{\\n\");");
                let _ = writeln!(src, "            item.write_text(out, indent + 2)?;");
                let _ = writeln!(src, "            {runtime}::text::pad(out, indent);");
                let _ = writeln!(src, "            out.push_str(\"}}\\n\");");
                let _ = writeln!(src, "        }}");
            } else {
                let _ = writeln!(src, "        for item in self.{id}() {{");
                let _ = writeln!(src, "            {};", text_write_named(f, &name, "item"));
                let _ = writeln!(src, "        }}");
            }
        } else if f.field_type == FieldType::Message {
            let _ = writeln!(src, "        if self.has_{m}() {{");
            let _ = writeln!(src, "            {runtime}::text::pad(out, indent);");
            let _ = writeln!(src, "            out.push_str({name});");
            let _ = writeln!(src, "            out.push_str(\" {{\\n\");");
            let _ = writeln!(src, "            self.{id}().write_text(out, indent + 2)?;");
            let _ = writeln!(src, "            {runtime}::text::pad(out, indent);");
            let _ = writeln!(src, "            out.push_str(\"}}\\n\");");
            let _ = writeln!(src, "        }}");
        } else {
            let _ = writeln!(src, "        if {} {{", typed_present_expr(f, &getter));
            let _ = writeln!(src, "            {};", text_write_named(f, &name, &getter));
            let _ = writeln!(src, "        }}");
        }
    }
    let _ = writeln!(src, "        ::core::result::Result::Ok(())");
    let _ = writeln!(src, "    }}");
}

/// Reject a second value for a singular field or oneof. A zero without
/// presence doesn't count, as in the dynamic parser.
fn emit_text_guard(src: &mut String, desc: &MessageDescriptor, f: &FieldDescriptor) {
    if f.is_map || f.cardinality == Cardinality::Repeated {
        return;
    }
    let runtime = runtime_crate_path();
    let (id, raw) = (field_id(f), field_raw(f));
    let present = if f.presence == Presence::Explicit {
        format!("msg.has_{raw}()")
    } else {
        match f.field_type {
            FieldType::String | FieldType::Bytes => format!("!msg.{id}().is_empty()"),
            FieldType::Float | FieldType::Double => format!("msg.{id}().to_bits() != 0"),
            FieldType::Bool => format!("msg.{id}()"),
            FieldType::Enum => format!("i32::from(msg.{id}()) != 0"),
            _ => format!("msg.{id}() != 0"),
        }
    };
    let _ = writeln!(
        src,
        "                    if {present} {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"duplicate text field\")); }}"
    );
    emit_oneof_guard(src, desc, f);
}

pub(crate) fn emit_from_text_reader(src: &mut String, desc: &MessageDescriptor) {
    let runtime = runtime_crate_path();
    let _ = writeln!(
        src,
        "    pub fn from_text_reader(reader: &mut {runtime}::text::TextReader<'_>) -> ::core::result::Result<Self, {runtime}::ParseError> {{"
    );
    let _ = writeln!(src, "        let mut msg = Self::new();");
    let _ = writeln!(
        src,
        "        while let ::core::option::Option::Some(field) = reader.next_field()? {{"
    );
    let _ = writeln!(src, "            match field.name() {{");
    for f in desc.fields.values() {
        let id = field_id(f);
        let m = field_raw(f);
        let name = rust_str(&format_name(f, &f.name));
        let _ = writeln!(src, "                {name} => {{");
        emit_text_guard(src, desc, f);
        if f.is_map {
            let kt = map_key_ty(f);
            let vf = map_value_field(f);
            let key_read = match kt {
                FieldType::String => "reader.read_string()?".to_string(),
                FieldType::Bool => "reader.read_bool()?".to_string(),
                FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => {
                    "reader.read_i64()?".to_string()
                }
                FieldType::Uint32 | FieldType::Fixed32 => "reader.read_u32()?".to_string(),
                FieldType::Uint64 | FieldType::Fixed64 => "reader.read_u64()?".to_string(),
                _ => "reader.read_i32()?".to_string(),
            };
            let val_read = match vf {
                Some(v) => text_read_scalar(v),
                None => "reader.read_i32()?".into(),
            };
            let _ = writeln!(
                src,
                "                    let close = reader.enter_message()?;"
            );
            let _ = writeln!(
                src,
                "                    let mut k = {};",
                text_stream_map_key_default(kt)
            );
            let _ = writeln!(
                src,
                "                    let mut v = {};",
                vf.map(text_stream_map_val_default)
                    .unwrap_or_else(|| "0i32".into())
            );
            let _ = writeln!(
                src,
                "                    while let ::core::option::Option::Some(entry) = reader.next_field()? {{"
            );
            let _ = writeln!(src, "                        match entry.name() {{");
            let _ = writeln!(
                src,
                "                            \"key\" => k = {key_read},"
            );
            let _ = writeln!(
                src,
                "                            \"value\" => v = {val_read},"
            );
            let _ = writeln!(
                src,
                "                            _ => return ::core::result::Result::Err({runtime}::ParseError::owned(format!(\"unknown field {{}}\", entry.name()))),"
            );
            let _ = writeln!(src, "                        }}");
            let _ = writeln!(src, "                    }}");
            let _ = writeln!(src, "                    reader.exit_message(close)?;");
            // `MapQuery` is implemented for `&str`, not `String`.
            let key_arg = if kt == FieldType::String {
                "k.as_str()"
            } else {
                "k"
            };
            let _ = writeln!(
                src,
                "                    msg.{id}_mut().insert({key_arg}, v);"
            );
        } else if f.cardinality == Cardinality::Repeated {
            let item = text_read_scalar(f);
            if f.field_type == FieldType::Message || f.field_type == FieldType::Group {
                let ty = scalar_type(f);
                let _ = writeln!(src, "                    if reader.at_list() {{");
                let _ = writeln!(src, "                        reader.enter_list()?;");
                let _ = writeln!(
                    src,
                    "                        while !reader.at_list_end() {{"
                );
                let _ = writeln!(
                    src,
                    "                            let close = reader.enter_message()?;"
                );
                let _ = writeln!(
                    src,
                    "                            msg.{id}_mut().push({ty}::from_text_reader(reader)?);"
                );
                let _ = writeln!(
                    src,
                    "                            reader.exit_message(close)?;"
                );
                let _ = writeln!(src, "                            reader.list_item_done()?;");
                let _ = writeln!(src, "                        }}");
                let _ = writeln!(src, "                        reader.exit_list()?;");
                let _ = writeln!(src, "                    }} else {{");
                let _ = writeln!(
                    src,
                    "                        let close = reader.enter_message()?;"
                );
                let _ = writeln!(
                    src,
                    "                        msg.{id}_mut().push({ty}::from_text_reader(reader)?);"
                );
                let _ = writeln!(src, "                        reader.exit_message(close)?;");
                let _ = writeln!(src, "                    }}");
            } else {
                let _ = writeln!(src, "                    if reader.at_list() {{");
                let _ = writeln!(src, "                        reader.enter_list()?;");
                let _ = writeln!(
                    src,
                    "                        while !reader.at_list_end() {{"
                );
                let _ = writeln!(
                    src,
                    "                            msg.{id}_mut().push({item});"
                );
                let _ = writeln!(src, "                            reader.list_item_done()?;");
                let _ = writeln!(src, "                        }}");
                let _ = writeln!(src, "                        reader.exit_list()?;");
                let _ = writeln!(src, "                    }} else {{");
                let _ = writeln!(src, "                        msg.{id}_mut().push({item});");
                let _ = writeln!(src, "                    }}");
            }
        } else if f.field_type == FieldType::Message {
            let ty = scalar_type(f);
            let _ = writeln!(
                src,
                "                    let close = reader.enter_message()?;"
            );
            let _ = writeln!(
                src,
                "                    let sub = {ty}::from_text_reader(reader)?;"
            );
            let _ = writeln!(src, "                    reader.exit_message(close)?;");
            let _ = writeln!(src, "                    msg.{id}_mut().merge_from(sub);");
        } else {
            let _ = writeln!(
                src,
                "                    msg.set_{m}({});",
                text_read_scalar(f)
            );
        }
        let _ = writeln!(src, "                }}");
    }
    let _ = writeln!(
        src,
        "                _ => return ::core::result::Result::Err({runtime}::ParseError::owned(format!(\"unknown field {{}}\", field.name()))),"
    );
    let _ = writeln!(src, "            }}");
    let _ = writeln!(src, "        }}");
    let _ = writeln!(src, "        ::core::result::Result::Ok(msg)");
    let _ = writeln!(src, "    }}");
}

pub(crate) fn emit_from_text_value(src: &mut String, desc: &MessageDescriptor) {
    let runtime = runtime_crate_path();
    let _ = writeln!(
        src,
        "    pub fn from_text_value(fields: &[(::std::string::String, {runtime}::text::TextValue)]) -> ::core::result::Result<Self, {runtime}::ParseError> {{"
    );
    let _ = writeln!(src, "        let mut msg = Self::new();");
    let _ = writeln!(src, "        for (key, val) in fields {{");
    let _ = writeln!(src, "            match key.as_str() {{");
    for f in desc.fields.values() {
        let id = field_id(f);
        let m = field_raw(f);
        let name = rust_str(&format_name(f, &f.name));
        let _ = writeln!(src, "                {name} => {{");
        emit_text_guard(src, desc, f);
        if f.is_map {
            let kt = map_key_ty(f);
            let vf = map_value_field(f);
            let key_decode = match kt {
                FieldType::String => "ev.as_str()?".to_string(),
                FieldType::Bool => "ev.as_bool()?".to_string(),
                FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => {
                    "ev.as_i64()?".to_string()
                }
                FieldType::Uint32 | FieldType::Fixed32 => "ev.as_u32()?".to_string(),
                FieldType::Uint64 | FieldType::Fixed64 => "ev.as_u64()?".to_string(),
                _ => "ev.as_i32()?".to_string(),
            };
            let val_decode = match vf {
                Some(v) if v.field_type == FieldType::Bytes => "ev.as_bytes()?.to_vec()".into(),
                Some(v) => text_decode_leaf(v, "ev"),
                None => "ev.as_i32()?".into(),
            };
            let _ = writeln!(src, "                    let entry = val.as_message()?;");
            let _ = writeln!(
                src,
                "                    let mut k = {};",
                text_map_key_default(kt)
            );
            let _ = writeln!(
                src,
                "                    let mut v = {};",
                vf.map(text_map_val_default)
                    .unwrap_or_else(|| "0i32".into())
            );
            let _ = writeln!(src, "                    for (ek, ev) in entry {{");
            let _ = writeln!(src, "                        match ek.as_str() {{");
            let _ = writeln!(
                src,
                "                            \"key\" => k = {key_decode},"
            );
            let _ = writeln!(
                src,
                "                            \"value\" => v = {val_decode},"
            );
            let _ = writeln!(
                src,
                "                            _ => return ::core::result::Result::Err({runtime}::ParseError::owned(format!(\"unknown field {{ek}}\"))),"
            );
            let _ = writeln!(src, "                        }}");
            let _ = writeln!(src, "                    }}");
            let _ = writeln!(src, "                    msg.{id}_mut().insert(k, v);");
        } else if f.cardinality == Cardinality::Repeated {
            let item = text_decode_leaf(f, "item");
            let one = text_decode_leaf(f, "val");
            let _ = writeln!(
                src,
                "                    if let ::core::option::Option::Some(items) = val.as_list() {{"
            );
            let _ = writeln!(src, "                        for item in items {{");
            let _ = writeln!(
                src,
                "                            msg.{id}_mut().push({item});"
            );
            let _ = writeln!(src, "                        }}");
            let _ = writeln!(src, "                    }} else {{");
            let _ = writeln!(src, "                        msg.{id}_mut().push({one});");
            let _ = writeln!(src, "                    }}");
        } else if f.field_type == FieldType::Message {
            let ty = scalar_type(f);
            let _ = writeln!(
                src,
                "                    msg.{id}_mut().merge_from({ty}::from_text_value(val.as_message()?)?);"
            );
        } else {
            let _ = writeln!(
                src,
                "                    msg.set_{m}({});",
                text_decode_leaf(f, "val")
            );
        }
        let _ = writeln!(src, "                }}");
    }
    let _ = writeln!(
        src,
        "                _ => return ::core::result::Result::Err({runtime}::ParseError::owned(format!(\"unknown field {{key}}\"))),"
    );
    let _ = writeln!(src, "            }}");
    let _ = writeln!(src, "        }}");
    let _ = writeln!(src, "        ::core::result::Result::Ok(msg)");
    let _ = writeln!(src, "    }}");
}

pub(crate) fn emit_dynamic_text(src: &mut String, full_name: &str) {
    let runtime = runtime_crate_path();
    let _ = writeln!(
        src,
        "    pub fn to_text(&self) -> ::core::result::Result<::std::string::String, {runtime}::SerializeError> {{"
    );
    let _ = writeln!(
        src,
        "        let b = {runtime}::Serialize::serialize(self).map_err(|_| {runtime}::SerializeError::new(\"text\"))?;"
    );
    let _ = writeln!(src, "        let pool = generated_pool();");
    let _ = writeln!(
        src,
        "        let desc = pool.get_message(\"{full_name}\").ok_or_else(|| {runtime}::SerializeError::new(\"missing desc\"))?;"
    );
    let _ = writeln!(
        src,
        "        {runtime}::DynamicMessage::parse_with_pool(desc, ::core::option::Option::Some(pool), &b).map_err(|_| {runtime}::SerializeError::new(\"text\"))?.to_text()"
    );
    let _ = writeln!(src, "    }}");
    let _ = writeln!(
        src,
        "    pub fn to_text_with_unknown(&self) -> ::core::result::Result<::std::string::String, {runtime}::SerializeError> {{"
    );
    let _ = writeln!(
        src,
        "        let b = {runtime}::Serialize::serialize(self).map_err(|_| {runtime}::SerializeError::new(\"text\"))?;"
    );
    let _ = writeln!(src, "        let pool = generated_pool();");
    let _ = writeln!(
        src,
        "        let desc = pool.get_message(\"{full_name}\").ok_or_else(|| {runtime}::SerializeError::new(\"missing desc\"))?;"
    );
    let _ = writeln!(
        src,
        "        {runtime}::DynamicMessage::parse_with_pool(desc, ::core::option::Option::Some(pool), &b).map_err(|_| {runtime}::SerializeError::new(\"text\"))?.to_text_with_unknown()"
    );
    let _ = writeln!(src, "    }}");
    let _ = writeln!(
        src,
        "    pub fn from_text(text: &str) -> ::core::result::Result<Self, {runtime}::ParseError> {{"
    );
    let _ = writeln!(src, "        let pool = generated_pool();");
    let _ = writeln!(
        src,
        "        let desc = pool.get_message(\"{full_name}\").ok_or_else(|| {runtime}::ParseError::owned(\"missing desc\".into()))?;"
    );
    let _ = writeln!(
        src,
        "        let d = {runtime}::DynamicMessage::from_text_with_pool(desc, ::core::option::Option::Some(pool), text)?;"
    );
    let _ = writeln!(
        src,
        "        let b = {runtime}::Serialize::serialize(&d).map_err(|e| {runtime}::ParseError::owned(e.to_string()))?;"
    );
    let _ = writeln!(src, "        <Self as {runtime}::Parse>::parse(&b)");
    let _ = writeln!(src, "    }}");
}
