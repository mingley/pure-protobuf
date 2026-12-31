//! `ExtensionId` constants for the extensions that a file declares.

use super::*;
use crate::dynamic::{Cardinality, DescriptorPool, FieldDescriptor, FieldType, MessageDescriptor};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const EDITION_2024: i32 = 1001;

/// The descriptor that a message is generated from. An extension whose type has
/// no Rust path stays among the unknown fields. Edition 2024 messages have no
/// public accessors for their extensions, only [`ExtensionId`] constants.
///
/// [`ExtensionId`]: crate::ExtensionId
pub(crate) fn emitted_message<'a>(
    pool: &DescriptorPool,
    desc: &'a MessageDescriptor,
    available: &dyn Fn(&str) -> Option<bool>,
) -> Cow<'a, MessageDescriptor> {
    let edition2024 = is_edition_2024(pool, desc);
    let missing = |f: &FieldDescriptor| {
        f.extension_name.is_some()
            && f.type_name
                .as_deref()
                .is_some_and(|name| available(name.trim_start_matches('.')).is_none())
    };
    let extends = |f: &FieldDescriptor| f.extension_name.is_some();
    if !desc
        .fields
        .values()
        .any(|f| missing(f) || (edition2024 && extends(f)))
    {
        return Cow::Borrowed(desc);
    }
    let mut message = desc.clone();
    message.fields.retain(|_, f| !missing(f));
    let fields = &message.fields;
    message.fields_by_name.retain(|_, n| fields.contains_key(n));
    message
        .fields_by_json_name
        .retain(|_, n| fields.contains_key(n));
    if edition2024 {
        for f in message.fields.values_mut().filter(|f| extends(f)) {
            f.name = format!("{HIDDEN_EXTENSION}{}", f.number);
        }
    }
    Cow::Owned(message)
}

/// Start of the field names of extensions without public accessors.
pub(crate) const HIDDEN_EXTENSION: &str = "__extension_";

pub(crate) fn is_edition_2024(pool: &DescriptorPool, desc: &MessageDescriptor) -> bool {
    pool.file_edition(&desc.file_name) == Some(EDITION_2024)
}

/// Every extension in the pool, by declaring file.
pub(crate) type FileExtensions = BTreeMap<String, Vec<(Arc<MessageDescriptor>, FieldDescriptor)>>;

pub(crate) fn extensions_by_file(pool: &DescriptorPool) -> FileExtensions {
    let mut files = FileExtensions::new();
    for name in pool.extension_names() {
        let Some((host, field)) = pool.get_extension(name) else {
            continue;
        };
        if let Some(file) = pool.file_for_extension(&host.full_name, field.number) {
            files
                .entry(file.to_string())
                .or_default()
                .push((host, field));
        }
    }
    files
}

/// An extension declared inside a message. Its constant is re-exported from
/// the message's module.
pub(crate) struct NestedExtension {
    pub(crate) scope: String,
    pub(crate) constant: String,
    pub(crate) export: String,
}

/// Let a message with extension ranges be used with identifiers.
pub(crate) fn emit_extension_host(src: &mut String, desc: &MessageDescriptor) {
    if desc.extension_ranges.is_empty() {
        return;
    }
    let runtime = runtime_crate_path();
    let host = rust_ident(&desc.full_name);
    let _ = writeln!(
        src,
        "impl {runtime}::ExtensionHost for {host} {{
    fn __extension_fields(&self) -> &{runtime}::UnknownFields {{ &self.unknown }}
    fn __extension_fields_mut(&mut self) -> &mut {runtime}::UnknownFields {{ self.cached_size.dirty(); &mut self.unknown }}
}}
impl {runtime}::rt::Extendable for {host} {{
    fn __extension_view(view: {runtime}::View<'_, Self>) -> &Self {{ view.0 }}
    fn __extension_mut(message: {runtime}::Mut<'_, Self>) -> &mut Self {{ message.0 }}
}}"
    );
}

/// Emit the constants. `taken` holds the value names already in the module.
pub(crate) fn emit_extensions<'a>(
    src: &mut String,
    extensions: impl Iterator<Item = &'a (Arc<MessageDescriptor>, FieldDescriptor)>,
    pool: &DescriptorPool,
    mut taken: BTreeSet<String>,
    available: &dyn Fn(&str) -> Option<bool>,
) -> Result<Vec<NestedExtension>, CodegenError> {
    let mut nested = Vec::new();
    let mut exports = BTreeSet::new();
    for (host, field) in extensions {
        let Some(full_name) = field.extension_name.as_deref() else {
            continue;
        };
        // Types that this build doesn't generate have no Rust path. An
        // extension can't be a map.
        let Some(host_is_local) = available(&host.full_name) else {
            continue;
        };
        if field.is_map || host.is_map_entry || (host.message_set_wire_format && !host_is_local) {
            continue;
        }
        if field
            .type_name
            .as_deref()
            .is_some_and(|name| available(name.trim_start_matches('.')).is_none())
        {
            continue;
        }
        let (scope, name) = full_name.rsplit_once('.').unwrap_or(("", full_name));
        let mut export = to_snake(name).trim_start_matches("r#").to_ascii_uppercase();
        let constant = if pool.get_message(scope).is_some() {
            while !exports.insert((scope.to_string(), export.clone())) {
                export.push('_');
            }
            let constant = format!("__EXTENSION_{}_{export}", rust_ident(scope));
            nested.push(NestedExtension {
                scope: scope.to_string(),
                constant: constant.clone(),
                export,
            });
            constant
        } else {
            while !taken.insert(export.clone()) {
                export.push('_');
            }
            export
        };
        if host_is_local {
            // The message has a field for it, unless it's from another crate.
            let host = emitted_message(pool, host, available);
            let field = host.fields.get(&field.number).unwrap_or(field);
            emit_extension(src, &host, field, full_name, &constant, true)?;
        } else {
            emit_extension(src, host, field, full_name, &constant, false)?;
        }
    }
    Ok(nested)
}

// Emit only checked, canonical Rust literals, even for hand-built descriptors.
fn integer_default<T: TryFrom<i128> + ToString>(
    text: Option<&str>,
    signed: bool,
) -> Option<String> {
    let text = text.unwrap_or("0");
    let (negative, magnitude) = if let Some(value) = text.strip_prefix('-') {
        if !signed {
            return None;
        }
        (true, value)
    } else {
        (false, text.strip_prefix('+').unwrap_or(text))
    };
    let (radix, digits) = if let Some(value) = magnitude
        .strip_prefix("0x")
        .or_else(|| magnitude.strip_prefix("0X"))
    {
        (16, value)
    } else if magnitude.len() > 1 && magnitude.starts_with('0') {
        (8, magnitude)
    } else {
        (10, magnitude)
    };
    if digits.starts_with('+') || digits.starts_with('-') {
        return None;
    }
    let magnitude = i128::from(u64::from_str_radix(digits, radix).ok()?);
    let value = if negative { -magnitude } else { magnitude };
    Some(T::try_from(value).ok()?.to_string())
}

// Like protoc, parse through double precision before narrowing to float.
// Emit bits so that -0 stays negative and no descriptor text becomes Rust.
fn float_default(text: Option<&str>, kind: FieldType) -> Option<String> {
    let text = text.unwrap_or("0");
    // A descriptor's nan has no payload. Keep it independent of host NaN bits.
    if text == "nan" {
        return match kind {
            FieldType::Float => Some("f32::NAN".into()),
            FieldType::Double => Some("f64::NAN".into()),
            _ => None,
        };
    }
    let value = text.parse::<f64>().ok()?;
    // Overflow also parses as infinity. Require explicit non-finite defaults.
    let special = matches!(text, "inf" | "-inf");
    match kind {
        FieldType::Float => {
            let value = value as f32;
            (value.is_finite() || special)
                .then(|| format!("f32::from_bits({:#010x})", value.to_bits()))
        }
        FieldType::Double => (value.is_finite() || special)
            .then(|| format!("f64::from_bits({:#018x})", value.to_bits())),
        _ => None,
    }
}

/// Rust expression for the default of a stored scalar, enum, string or bytes
/// extension. None when the descriptor's text isn't a value of its type.
fn default_expr(field: &FieldDescriptor, element: &str) -> Option<String> {
    let runtime = runtime_crate_path();
    let text = field.default.as_deref();
    Some(match field.field_type {
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => {
            integer_default::<i32>(text, true)?
        }
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => {
            integer_default::<i64>(text, true)?
        }
        FieldType::Uint32 | FieldType::Fixed32 => integer_default::<u32>(text, false)?,
        FieldType::Uint64 | FieldType::Fixed64 => integer_default::<u64>(text, false)?,
        FieldType::Float | FieldType::Double => float_default(text, field.field_type)?,
        FieldType::Bool => text.unwrap_or("false").parse::<bool>().ok()?.to_string(),
        FieldType::Enum => format!("{element}({})", scalar_default_expr(field)),
        FieldType::String => format!(
            "{runtime}::ProtoStr::from_utf8_unchecked({})",
            string_default_lit(field)
        ),
        FieldType::Bytes => format!("{}.as_slice()", bytes_default_lit(field)),
        FieldType::Message | FieldType::Group => return None,
    })
}

fn emit_extension(
    src: &mut String,
    host: &MessageDescriptor,
    field: &FieldDescriptor,
    full_name: &str,
    constant: &str,
    as_field: bool,
) -> Result<(), CodegenError> {
    let runtime = runtime_crate_path();
    let host_type = rust_type_path(&host.full_name);
    let repeated = field.cardinality == Cardinality::Repeated;
    let message = matches!(field.field_type, FieldType::Message | FieldType::Group);
    let element = element_type(field);
    let value = if repeated {
        format!("{runtime}::Repeated<{element}>")
    } else {
        element.to_string()
    };
    let kind = match field.field_type {
        FieldType::Sint32 | FieldType::Sint64 => "ZigZag",
        FieldType::Fixed32 | FieldType::Sfixed32 | FieldType::Float => "Fixed32",
        FieldType::Fixed64 | FieldType::Sfixed64 | FieldType::Double => "Fixed64",
        FieldType::String if field.utf8_validate => "Utf8",
        FieldType::String | FieldType::Bytes => "Bytes",
        FieldType::Message if !field.delimited => "Message",
        FieldType::Message | FieldType::Group => "Group",
        _ => "Varint",
    };
    let packed = if repeated && field.packed {
        ".packed()"
    } else {
        ""
    };
    let spec = format!(
        "{runtime}::rt::ExtensionSpec::new({}, {full_name:?}, {runtime}::rt::ExtensionKind::{kind}){packed}",
        field.number
    );
    let default = if repeated || message {
        String::new()
    } else {
        default_expr(field, &element).ok_or_else(|| CodegenError::MalformedDescriptor {
            detail: format!("the default of extension {full_name} is invalid"),
            path: None,
        })?
    };
    let init = if as_field {
        bind_field_idents(host);
        let (id, raw) = (field_id(field), field_raw(field));
        let (has, clear) = if repeated {
            (
                format!("!m.{id}().is_empty()"),
                format!("m.{id}_mut().clear()"),
            )
        } else {
            (format!("m.has_{raw}()"), format!("m.clear_{raw}()"))
        };
        let (constructor, mutator) = if repeated || message {
            (
                "__field_with_mutator",
                format!(", &{runtime}::rt::FieldMutator(|m| m.{id}_mut())"),
            )
        } else {
            ("__field", String::new())
        };
        format!(
            "{constructor}({spec}, |_, m| {has}, |_, m| m.{id}(), |_, m, v| m.set_{raw}(v), |_, m| {clear}{mutator})"
        )
    } else if repeated {
        format!("__repeated({spec})")
    } else if message {
        format!("__message({spec})")
    } else {
        format!("__value({spec}, {default})")
    };
    emit_doc_comments(src, &field.comments, "", full_name, None);
    if !field.comments.is_empty() {
        let _ = writeln!(src, "///");
    }
    let _ = writeln!(
        src,
        "/// The `{full_name}` extension of `{}`, field number {}.",
        host.full_name, field.number
    );
    if field.deprecated {
        let _ = writeln!(src, "#[deprecated]");
    }
    if constant.starts_with("__EXTENSION_") {
        let _ = writeln!(
            src,
            "#[doc(hidden)]\n#[allow(non_upper_case_globals, reason = \"the name includes a message name\")]"
        );
    }
    let _ = writeln!(
        src,
        "pub const {constant}: {runtime}::ExtensionId<{host_type}, {value}> = {runtime}::ExtensionId::{init};"
    );
    Ok(())
}
