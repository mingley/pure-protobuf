//! MX-01 split of `super`: messages (mechanical move, no behavior change).

use super::*;
use crate::dynamic::{Cardinality, DescriptorPool, FieldDescriptor, FieldType, MessageDescriptor};
use std::borrow::Cow;

pub(crate) fn emit_fields_struct<'a>(
    src: &mut String,
    name: &str,
    message: &str,
    field_attributes: bool,
    selected_bytes: bool,
    fields: impl Iterator<Item = &'a FieldDescriptor>,
) {
    let runtime = runtime_crate_path();
    let safe_defaults = safe_message_defaults_enabled() || selected_bytes;
    if safe_defaults {
        let _ = writeln!(src, "#[derive(::core::default::Default)]");
    }
    if skip_message_debug(message) {
        let _ = writeln!(
            src,
            "#[derive(::core::clone::Clone, ::core::cmp::PartialEq)]"
        );
    } else {
        let _ = writeln!(
            src,
            "#[derive(::core::clone::Clone, ::core::fmt::Debug, ::core::cmp::PartialEq)]"
        );
    }
    let _ = writeln!(src, "struct {name} {{");
    for f in fields {
        if field_attributes {
            emit_field_attributes(src, message, &f.name, "    ");
        }
        let _ = writeln!(src, "    {}: {},", field_id(f), field_storage_ty(f));
    }
    let _ = writeln!(src, "}}");
    if !safe_defaults {
        let _ = writeln!(src, "impl ::core::default::Default for {name} {{");
        let _ = writeln!(src, "    #[inline(always)]");
        let _ = writeln!(
            src,
            "    fn default() -> Self {{ unsafe {{ {runtime}::rt::zeroed_message() }} }}"
        );
        let _ = writeln!(src, "}}");
    }
}

pub(crate) fn emit_box_eq(src: &mut String, field: &str, ty: &str) {
    let _ = writeln!(
        src,
        "        match (self.{field}.as_deref(), other.{field}.as_deref()) {{"
    );
    let _ = writeln!(
        src,
        "            (::core::option::Option::None, ::core::option::Option::None) => {{}}"
    );
    let _ = writeln!(
        src,
        "            (::core::option::Option::Some(a), ::core::option::Option::Some(b)) => if a != b {{ return false; }}"
    );
    let _ = writeln!(
        src,
        "            (::core::option::Option::None, ::core::option::Option::Some(b)) => if *b != {ty}::default() {{ return false; }}"
    );
    let _ = writeln!(
        src,
        "            (::core::option::Option::Some(a), ::core::option::Option::None) => if *a != {ty}::default() {{ return false; }}"
    );
    let _ = writeln!(src, "        }}");
}

pub(crate) fn packed_storage_ty(f: &FieldDescriptor) -> Cow<'static, str> {
    if let Some(ty) = enum_api_ty(f) {
        return format!("{}::rt::PackedEnum<{ty}>", runtime_crate_path()).into();
    }
    match f.field_type {
        FieldType::Int32 => runtime_path("::pbrs::rt::PackedI32"),
        FieldType::Int64 => runtime_path("::pbrs::rt::PackedI64"),
        FieldType::Uint32 => runtime_path("::pbrs::rt::PackedU32"),
        FieldType::Uint64 => runtime_path("::pbrs::rt::PackedU64"),
        FieldType::Sint32 => runtime_path("::pbrs::rt::PackedS32"),
        FieldType::Sint64 => runtime_path("::pbrs::rt::PackedS64"),
        FieldType::Fixed32 => runtime_path("::pbrs::rt::PackedFx32"),
        FieldType::Sfixed32 => runtime_path("::pbrs::rt::PackedSfx32"),
        FieldType::Fixed64 => runtime_path("::pbrs::rt::PackedFx64"),
        FieldType::Sfixed64 => runtime_path("::pbrs::rt::PackedSfx64"),
        FieldType::Float => runtime_path("::pbrs::rt::PackedF32"),
        FieldType::Double => runtime_path("::pbrs::rt::PackedF64"),
        FieldType::Bool => runtime_path("::pbrs::rt::PackedBool"),
        _ => runtime_path("::pbrs::rt::PackedI32"),
    }
}

pub(crate) fn field_storage_ty(f: &FieldDescriptor) -> Cow<'static, str> {
    let boxed = runtime_path("::std::boxed::Box");

    let runtime = runtime_crate_path();
    if f.is_map {
        let (k, v) = map_kv(f);
        let map = if is_btree_map(f) { "TreeMap" } else { "Map" };
        return format!("{runtime}::{map}<{k}, {v}>").into();
    }
    let t = scalar_type(f);
    if is_packed_scalar(f) {
        packed_storage_ty(f)
    } else if f.cardinality == Cardinality::Repeated {
        format!("{runtime}::Repeated<{}>", element_type(f)).into()
    } else if is_lazy_msg(f) {
        format!("{runtime}::rt::LazyMsg<{t}>").into()
    } else if f.field_type == FieldType::Message || f.field_type == FieldType::Group {
        format!("::core::option::Option<{boxed}<{t}>>").into()
    } else if is_option(f) {
        match f.field_type {
            FieldType::Bool => runtime_path("::pbrs::rt::OptBool"),
            FieldType::String => {
                runtime_path("::core::option::Option<::std::boxed::Box<::pbrs::rt::LazyStr>>")
            }
            FieldType::Bytes if is_selected_bytes(f) => {
                format!("::core::option::Option<{boxed}<{t}>>").into()
            }
            FieldType::Bytes => {
                runtime_path("::core::option::Option<::std::boxed::Box<::pbrs::rt::LazyBytes>>")
            }
            _ => format!("::core::option::Option<{t}>").into(),
        }
    } else {
        t
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BacktickRun {
    start: usize,
    len: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CodeSpan {
    start: usize,
    end: usize,
}

pub(crate) fn sanitize_doc_line(line: &str) -> String {
    let trimmed = line.trim_start_matches(' ');
    let leading_spaces = line.len() - trimmed.len();
    let prefix = if leading_spaces >= 4 {
        "  "
    } else {
        &line[..leading_spaces]
    };
    let s = trimmed;
    if s.is_empty() {
        return prefix.to_string();
    }

    let b = s.as_bytes();
    let mut runs = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' {
            let mut bs_count = 0;
            let mut k = i;
            while k > 0 && b[k - 1] == b'\\' {
                bs_count += 1;
                k -= 1;
            }
            if bs_count % 2 == 0 {
                let start = i;
                while i < b.len() && b[i] == b'`' {
                    i += 1;
                }
                runs.push(BacktickRun {
                    start,
                    len: i - start,
                });
                continue;
            }
        }
        i += 1;
    }

    let mut code_spans = Vec::new();
    let mut unclosed_backtick_starts = std::collections::BTreeSet::new();
    let mut run_idx = 0;
    while run_idx < runs.len() {
        let open = runs[run_idx];
        let mut matched = false;
        for (j, close) in runs.iter().enumerate().skip(run_idx + 1) {
            if close.len == open.len {
                code_spans.push(CodeSpan {
                    start: open.start,
                    end: close.start + close.len,
                });
                run_idx = j + 1;
                matched = true;
                break;
            }
        }
        if !matched {
            for offset in 0..open.len {
                unclosed_backtick_starts.insert(open.start + offset);
            }
            run_idx += 1;
        }
    }

    let mut out = String::with_capacity(s.len() + 16);
    out.push_str(prefix);

    let mut cur = 0;
    let mut span_idx = 0;

    while cur < s.len() {
        if span_idx < code_spans.len() && cur == code_spans[span_idx].start {
            let end = code_spans[span_idx].end;
            out.push_str(&s[cur..end]);
            cur = end;
            span_idx += 1;
        } else {
            let seg_end = if span_idx < code_spans.len() {
                code_spans[span_idx].start
            } else {
                s.len()
            };

            while cur < seg_end {
                let rest = &s[cur..seg_end];

                if unclosed_backtick_starts.contains(&cur) {
                    out.push('\\');
                    out.push('`');
                    cur += 1;
                    continue;
                }

                if rest.starts_with('\\') && rest.len() > 1 {
                    let next_b = rest.as_bytes()[1];
                    if matches!(next_b, b'[' | b']' | b'<' | b'>' | b'`' | b'\\') {
                        out.push('\\');
                        out.push(next_b as char);
                        cur += 2;
                        continue;
                    }
                }

                if rest.starts_with('<') {
                    if let Some(gt) = rest.find('>') {
                        let inner = &rest[1..gt];
                        if inner.starts_with("http://")
                            || inner.starts_with("https://")
                            || inner.starts_with("mailto:")
                        {
                            out.push_str(&rest[..=gt]);
                            cur += gt + 1;
                            continue;
                        }
                    }
                    out.push_str("\\<");
                    cur += 1;
                    continue;
                }

                if rest.starts_with('>') {
                    out.push_str("\\>");
                    cur += 1;
                    continue;
                }

                if rest.starts_with('[') {
                    let mut is_link = false;
                    if let Some(rb) = rest.find(']') {
                        let after_rb = &rest[rb + 1..];
                        if after_rb.starts_with('(') {
                            if let Some(rp) = after_rb.find(')') {
                                let url = &after_rb[1..rp];
                                if url.starts_with("http://")
                                    || url.starts_with("https://")
                                    || url.starts_with("mailto:")
                                {
                                    let link_len = rb + 1 + rp + 1;
                                    out.push_str(&rest[..link_len]);
                                    cur += link_len;
                                    is_link = true;
                                }
                            }
                        }
                    }
                    if is_link {
                        continue;
                    }
                    out.push_str("\\[");
                    cur += 1;
                    continue;
                }

                if rest.starts_with(']') {
                    out.push_str("\\]");
                    cur += 1;
                    continue;
                }

                if rest.starts_with("http://") || rest.starts_with("https://") {
                    let url_len = rest
                        .find(|c: char| {
                            c.is_whitespace()
                                || matches!(c, '<' | '>' | '[' | ']' | '(' | ')' | '"' | '\'' | '`')
                        })
                        .unwrap_or(rest.len());
                    let raw_url = &rest[..url_len];
                    let trimmed_url = raw_url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
                    let trail = &raw_url[trimmed_url.len()..];

                    if !trimmed_url.is_empty() {
                        out.push('<');
                        out.push_str(trimmed_url);
                        out.push('>');
                        out.push_str(trail);
                        cur += raw_url.len();
                        continue;
                    }
                }

                if let Some(ch) = rest.chars().next() {
                    out.push(ch);
                    cur += ch.len_utf8();
                } else {
                    break;
                }
            }
        }
    }

    out
}

pub(crate) fn emit_doc_line(src: &mut String, line: &str, indent: &str, in_code_fence: &mut bool) {
    let trimmed_start = line.trim_start();
    if trimmed_start.starts_with("```") || trimmed_start.starts_with("~~~") {
        if !*in_code_fence {
            *in_code_fence = true;
            let _ = writeln!(src, "{indent}/// ```text");
        } else {
            *in_code_fence = false;
            let _ = writeln!(src, "{indent}/// ```");
        }
        return;
    }
    if *in_code_fence {
        if line.is_empty() {
            let _ = writeln!(src, "{indent}///");
        } else {
            let _ = writeln!(src, "{indent}/// {line}");
        }
        return;
    }
    let sanitized = sanitize_doc_line(line);
    if sanitized.is_empty() {
        let _ = writeln!(src, "{indent}///");
    } else {
        let _ = writeln!(src, "{indent}/// {sanitized}");
    }
}

pub(crate) fn emit_doc_comments(
    src: &mut String,
    comments: &Comments,
    indent: &str,
    owner: &str,
    member: Option<&str>,
) {
    if comments_disabled(owner, member) {
        return;
    }
    let mut in_code_fence = false;
    if let Some(leading) = comments.leading() {
        for line in leading.lines() {
            let trimmed = line.strip_prefix(' ').unwrap_or(line);
            emit_doc_line(src, trimmed, indent, &mut in_code_fence);
        }
        if in_code_fence {
            let _ = writeln!(src, "{indent}/// ```");
            in_code_fence = false;
        }
    }
    if let Some(trailing) = comments.trailing() {
        for line in trailing.lines() {
            let trimmed = line.strip_prefix(' ').unwrap_or(line);
            emit_doc_line(src, trimmed, indent, &mut in_code_fence);
        }
        if in_code_fence {
            let _ = writeln!(src, "{indent}/// ```");
        }
    }
}

/// Whether the mutator of this field can wait for a write to create it.
fn defers_mut(f: &FieldDescriptor) -> bool {
    f.cardinality == Cardinality::Repeated && !(f.is_map && is_btree_map(f))
}

/// The early return of `foo_mut()` while the message has no cold storage.
/// Adding nothing to such a field must not allocate it.
fn deferred_mut(
    f: &FieldDescriptor,
    cold: ColdPlacement,
    proxy: &str,
    borrow: &str,
    storage: &str,
) -> String {
    if !cold.stored_cold(f) {
        return String::new();
    }
    let id = field_id(f);
    format!(
        "if self.cold.is_none() {{ return {proxy}::deferred(&mut self.cold, |slot| {borrow}Self::open_cold(slot).{id}{storage}); }} "
    )
}

fn hide_extension_accessor(src: &mut String, f: &FieldDescriptor) {
    if f.name.starts_with(HIDDEN_EXTENSION) {
        src.push_str("    #[doc(hidden)]\n");
    }
}

pub(crate) fn emit_field_getter_doc(
    src: &mut String,
    desc: &MessageDescriptor,
    f: &FieldDescriptor,
) {
    hide_extension_accessor(src, f);
    emit_doc_comments(src, &f.comments, "    ", &desc.full_name, Some(&f.name));
    if !f.comments.is_empty() {
        let _ = writeln!(src, "    ///");
    }
    let _ = writeln!(src, "    /// Field `{}` (number {}).", f.name, f.number);
    let _ = writeln!(src, "    ///");
    if f.is_map {
        let (k, v) = map_kv(f);
        let _ = writeln!(
            src,
            "    /// Map field with key `{k}` and value `{v}`. Empty by default."
        );
    } else if f.cardinality == Cardinality::Repeated {
        let t = scalar_type(f);
        let packed_note = if is_packed_scalar(f) {
            " (wire format: packed)"
        } else {
            ""
        };
        let _ = writeln!(
            src,
            "    /// Repeated field of `{t}`{packed_note}. Empty by default."
        );
    } else if f.field_type == FieldType::Message || f.field_type == FieldType::Group {
        let _ = writeln!(
            src,
            "    /// Message field with explicit presence. Returns a reference to the message, or the default instance if unset."
        );
    } else if f.field_type == FieldType::String {
        let def = f.default.as_deref().unwrap_or("");
        if is_option(f) {
            let _ = writeln!(
                src,
                "    /// Explicit optional string. Returns the string value, or the default (\"{}\") if unset.",
                def.escape_default()
            );
        } else {
            let _ = writeln!(
                src,
                "    /// Implicit presence string (default: \"{}\").",
                def.escape_default()
            );
        }
    } else if f.field_type == FieldType::Bytes {
        if is_option(f) {
            let _ = writeln!(
                src,
                "    /// Explicit optional bytes. Returns the byte slice, or the default if unset."
            );
        } else {
            let _ = writeln!(src, "    /// Implicit presence bytes (empty by default).");
        }
    } else {
        let def = scalar_default_expr(f);
        if is_option(f) {
            if f.cardinality == Cardinality::Required {
                let _ = writeln!(
                    src,
                    "    /// Required field. Returns the value of `{}`.",
                    f.name
                );
            } else {
                let _ = writeln!(
                    src,
                    "    /// Explicit optional field. Returns the value of `{}` or the default (`{def}`) if unset.",
                    f.name
                );
            }
        } else {
            let _ = writeln!(src, "    /// Implicit presence field (default: `{def}`).");
        }
    }
    if is_real_oneof(desc, f) {
        let _ = writeln!(
            src,
            "    /// Part of a oneof: setting this field clears other fields in the oneof."
        );
    }
    if f.deprecated {
        let _ = writeln!(src, "    ///");
        let _ = writeln!(src, "    /// # Deprecated");
        let _ = writeln!(src, "    #[deprecated]");
    }
}

pub(crate) fn emit_has_doc(src: &mut String, f: &FieldDescriptor) {
    hide_extension_accessor(src, f);
    let _ = writeln!(src, "    /// Returns `true` if field `{}` is set.", f.name);
    if f.deprecated {
        let _ = writeln!(src, "    #[deprecated]");
    }
}

pub(crate) fn emit_opt_doc(src: &mut String, f: &FieldDescriptor) {
    hide_extension_accessor(src, f);
    let _ = writeln!(
        src,
        "    /// Returns `Some` if field `{}` is set, or `None` if unset.",
        f.name
    );
    if f.deprecated {
        let _ = writeln!(src, "    #[deprecated]");
    }
}

pub(crate) fn emit_mut_doc(src: &mut String, f: &FieldDescriptor, is_msg: bool) {
    hide_extension_accessor(src, f);
    if is_msg {
        let _ = writeln!(
            src,
            "    /// Returns a mutable reference to `{}`, initializing it with default values if unset.",
            f.name
        );
    } else {
        let _ = writeln!(src, "    /// Returns a mutable view of field `{}`.", f.name);
    }
    if f.deprecated {
        let _ = writeln!(src, "    #[deprecated]");
    }
}

pub(crate) fn emit_view_doc(src: &mut String, f: &FieldDescriptor) {
    hide_extension_accessor(src, f);
    let _ = writeln!(src, "    /// Returns a view of field `{}`.", f.name);
    if f.deprecated {
        let _ = writeln!(src, "    #[deprecated]");
    }
}

pub(crate) fn emit_set_doc(src: &mut String, desc: &MessageDescriptor, f: &FieldDescriptor) {
    hide_extension_accessor(src, f);
    let _ = writeln!(src, "    /// Sets the value of `{}`.", f.name);
    if is_real_oneof(desc, f) {
        let _ = writeln!(
            src,
            "    /// Part of a oneof: clears any other set field in the oneof."
        );
    }
    if f.deprecated {
        let _ = writeln!(src, "    #[deprecated]");
    }
}

pub(crate) fn emit_clear_doc(src: &mut String, f: &FieldDescriptor) {
    hide_extension_accessor(src, f);
    let _ = writeln!(src, "    /// Clears field `{}`, marking it unset.", f.name);
    if f.deprecated {
        let _ = writeln!(src, "    #[deprecated]");
    }
}

// Empty schemas hold only unknown fields. A cache would double their size.
pub(super) fn needs_size_cache(desc: &MessageDescriptor) -> bool {
    !desc.fields.is_empty() || !desc.extension_ranges.is_empty() || desc.message_set_wire_format
}

// Only a single implicit string or bytes field uses the ordinary lazy
// storage and can be constructed without consulting presence or sibling state.
fn single_payload(desc: &MessageDescriptor) -> Option<&FieldDescriptor> {
    let field = desc.fields.values().next()?;
    (desc.fields.len() == 1
        && !desc.is_map_entry
        && !desc.message_set_wire_format
        && desc.extension_ranges.is_empty()
        && field.number <= 15
        && field.cardinality == Cardinality::Optional
        && field.presence == crate::dynamic::Presence::Implicit
        && field.oneof_index.is_none()
        && matches!(field.field_type, FieldType::String | FieldType::Bytes)
        && !is_selected_bytes(field))
    .then_some(field)
}

// These fields have plain Copy storage. Presence is exactly the condition
// used by the binary writer. Closed enums may route a value to unknowns.
pub(super) fn can_merge_implicit_scalars(desc: &MessageDescriptor) -> bool {
    !desc.fields.is_empty()
        && !desc.is_map_entry
        && !desc.message_set_wire_format
        && desc.extension_ranges.is_empty()
        && desc.fields.values().all(|f| {
            f.cardinality == Cardinality::Optional
                && f.presence == crate::dynamic::Presence::Implicit
                && f.oneof_index.is_none()
                && !f.is_map
                && f.field_type.is_packable()
                && (f.field_type != FieldType::Enum
                    || f.enum_ty.as_ref().is_some_and(|e| !e.closed))
        })
}

pub(crate) fn emit_message(
    src: &mut String,
    desc: &MessageDescriptor,
    pool: &DescriptorPool,
    emitted: &std::collections::BTreeSet<&str>,
) {
    let boxed = runtime_path("::std::boxed::Box");
    let string = runtime_path("::std::string::String");

    let runtime = runtime_crate_path();
    bind_field_idents(desc);
    let name = rust_ident(&desc.full_name);
    let view = format!("{name}View");
    let mut_ = format!("{name}Mut");
    let cold_name = format!("{name}Cold");
    let cold = ColdPlacement::for_message(desc);
    let use_cold = cold.uses_cold_storage();
    let field_attributes = has_field_attributes();
    let selected_bytes = HAS_BYTES_FIELDS.with(|has| has.get());
    let safe_defaults = safe_message_defaults_enabled()
        || (selected_bytes
            && desc
                .fields
                .values()
                .any(|field| cold.stored_hot(field) && direct_selected_bytes(field)));
    if use_cold {
        emit_fields_struct(
            src,
            &cold_name,
            &desc.full_name,
            field_attributes,
            selected_bytes
                && desc
                    .fields
                    .values()
                    .any(|field| cold.stored_cold(field) && direct_selected_bytes(field)),
            desc.fields.values().filter(|f| cold.stored_cold(f)),
        );
    }
    emit_doc_comments(src, &desc.comments, "", &desc.full_name, None);
    if !desc.comments.is_empty() {
        let _ = writeln!(src, "///");
    }
    let _ = writeln!(src, "/// The `{}` protobuf message.", desc.full_name);
    if desc.deprecated {
        let _ = writeln!(src, "///");
        let _ = writeln!(src, "/// # Deprecated");
        let _ = writeln!(src, "#[deprecated]");
    }
    emit_type_attributes(src, &desc.full_name, "");
    emit_message_attributes(src, &desc.full_name, "");
    if safe_defaults {
        let _ = writeln!(src, "#[derive(::core::default::Default)]");
    }
    if skip_message_debug(&desc.full_name) {
        let _ = writeln!(src, "#[derive(::core::clone::Clone)]");
    } else {
        let _ = writeln!(src, "#[derive(::core::clone::Clone, ::core::fmt::Debug)]");
    }
    let _ = writeln!(src, "pub struct {name} {{");
    for f in desc.fields.values().filter(|f| cold.stored_hot(f)) {
        emit_doc_comments(src, &f.comments, "    ", &desc.full_name, Some(&f.name));
        if field_attributes {
            emit_field_attributes(src, &desc.full_name, &f.name, "    ");
        }
        let _ = writeln!(src, "    {}: {},", field_id(f), field_storage_ty(f));
    }
    if use_cold {
        let _ = writeln!(
            src,
            "    cold: ::core::option::Option<{boxed}<{cold_name}>>,"
        );
    }
    let _ = writeln!(src, "    unknown: {runtime}::UnknownFields,");
    if needs_size_cache(desc) {
        let cache = if OWNED_MESSAGE_FIELDS.with(|owned| owned.get()) {
            "CachedSize32"
        } else {
            "CachedSize"
        };
        let _ = writeln!(src, "    cached_size: {runtime}::rt::{cache},");
    }
    let _ = writeln!(src, "}}");
    let _ = writeln!(src, "impl ::core::cmp::PartialEq for {name} {{");
    let _ = writeln!(src, "    fn eq(&self, other: &Self) -> bool {{");
    for f in desc.fields.values().filter(|f| cold.stored_hot(f)) {
        let id = field_id(f);
        let _ = writeln!(
            src,
            "        if self.{id} != other.{id} {{ return false; }}"
        );
    }
    if use_cold {
        emit_box_eq(src, "cold", &cold_name);
    }
    let _ = writeln!(src, "        self.unknown == other.unknown");
    let _ = writeln!(src, "    }}");
    let _ = writeln!(src, "}}");
    let _ = writeln!(src, "impl ::core::cmp::Eq for {name} {{}}");
    if !safe_defaults {
        let _ = writeln!(src, "impl ::core::default::Default for {name} {{");
        let _ = writeln!(src, "    #[inline(always)]");
        let _ = writeln!(src, "    fn default() -> Self {{");
        let _ = writeln!(src, "        unsafe {{ {runtime}::rt::zeroed_message() }}");
        let _ = writeln!(src, "    }}");
        let _ = writeln!(src, "}}");
    }

    let _ = writeln!(src, "impl {name} {{");
    let _ = writeln!(
        src,
        "    /// Creates a new, default instance of [`{name}`]."
    );
    let _ = writeln!(
        src,
        "    pub fn new() -> Self {{ <Self as ::core::default::Default>::default() }}"
    );
    if use_cold {
        let _ = writeln!(
            src,
            "    #[inline(always)] fn cold_mut(&mut self) -> &mut {cold_name} {{ self.cold.get_or_insert_with({runtime}::rt::default_box) }}"
        );
        if desc
            .fields
            .values()
            .any(|f| cold.stored_cold(f) && defers_mut(f))
        {
            let _ = writeln!(
                src,
                "    #[inline(always)] fn open_cold(slot: &mut {runtime}::rt::ColdSlot) -> &mut {cold_name} {{ {runtime}::rt::open_cold(slot) }}"
            );
        }
    }
    let empty_ok = !desc
        .fields
        .values()
        .any(|f| f.cardinality == Cardinality::Required);
    let _ = writeln!(
        src,
        "    /// Whether an empty byte slice is a valid encoding of this message."
    );
    let _ = writeln!(src, "    pub const EMPTY_PARSE_OK: bool = {empty_ok};");
    let _ = writeln!(
        src,
        "    /// The fully-qualified protobuf name of this message."
    );
    let _ = writeln!(
        src,
        "    pub const FULL_NAME: &'static str = \"{}\";",
        desc.full_name
    );
    let mut accessors = String::new();
    for f in desc.fields.values() {
        emit_accessors(&mut accessors, desc, f, cold);
    }
    for oneof in named_oneofs(desc, pool) {
        oneof.emit_accessors(&mut accessors, desc, emitted);
    }
    src.push_str(&accessors);
    emit_codec(src, desc, cold, pool);
    merge::emit_merge(src, desc, cold, needs_size_cache(desc));
    if emit_json_enabled() || emit_text_enabled() {
        emit_json_text(src, desc);
    }
    let _ = writeln!(src, "}}");
    emit_view_accessors(src, &view, &accessors);
    let shared_tail = if encode::message_can_share_bytes(desc) {
        "; __pbrs_shared_bytes_len"
    } else {
        ""
    };
    let merge = merge::MERGE_MESSAGE;
    if let Some(field) = single_payload(desc).filter(|_| !use_cold) {
        let slot = field_id(field);
        let tag = field.number * 8 + 2;
        let (parse, verify) = if field.field_type == FieldType::String {
            ("LazyStr::from_bytes", field.utf8_validate)
        } else {
            ("LazyBytes::from_borrowed", false)
        };
        let _ = writeln!(
            src,
            "{runtime}::impl_typed_message!({name}, {view}, {mut_}{shared_tail} @single({slot}, {tag}, {runtime}::rt::{parse}, {verify}) ~ {merge});"
        );
    } else if parse::uses_prevalidated_merge(desc) {
        let _ = writeln!(
            src,
            "{runtime}::impl_typed_message!({name}, {view}, {mut_}, __pbrs_merge_prevalidated{shared_tail} ~ {merge});"
        );
    } else {
        let _ = writeln!(
            src,
            "{runtime}::impl_typed_message!({name}, {view}, {mut_}{shared_tail} ~ {merge});"
        );
    }
    if ENABLE_TYPE_NAMES.with(|enabled| enabled.get()) {
        let package = TYPE_FILES.with(|files| {
            files
                .borrow()
                .as_ref()
                .and_then(|files| files.get(&desc.full_name))
                .map(|(_, package, _)| package.clone())
                .unwrap_or_default()
        });
        let type_url = format!("{}/{}", type_name_domain(&desc.full_name), desc.full_name);
        let _ = writeln!(src, "impl {runtime}::Name for {name} {{");
        let _ = writeln!(src, "    const NAME: &'static str = {:?};", desc.name);
        let _ = writeln!(src, "    const PACKAGE: &'static str = {package:?};");
        let _ = writeln!(
            src,
            "    fn type_url() -> {string} {{ {type_url:?}.into() }}"
        );
        let _ = writeln!(src, "}}");
    }
}

pub(crate) fn emit_oneof_clear(
    src: &mut String,
    desc: &MessageDescriptor,
    f: &FieldDescriptor,
    cold: ColdPlacement,
) {
    let runtime = runtime_crate_path();
    let Some(idx) = f.oneof_index else {
        return;
    };
    let Some(members) = desc.oneofs.get(idx as usize) else {
        return;
    };
    let mut sorted_members = members.clone();
    sorted_members.sort();
    for n in &sorted_members {
        if *n == f.number {
            continue;
        }
        if let Some(sib) = desc.field(*n) {
            let st = cold.store_mut(sib);
            if is_lazy_msg(sib) {
                let _ = writeln!(src, "        {st} = ::core::default::Default::default();");
            } else if is_option(sib) && sib.field_type == FieldType::Bool {
                let _ = writeln!(src, "        {st} = {runtime}::rt::OptBool::NONE;");
            } else if is_option(sib) {
                let _ = writeln!(src, "        {st} = ::core::option::Option::None;");
            } else if sib.cardinality == Cardinality::Repeated || sib.is_map {
                let _ = writeln!(src, "        {st}.clear();");
            } else {
                let _ = writeln!(src, "        {st} = ::core::default::Default::default();");
            }
        }
    }
}

pub(crate) fn emit_accessors(
    src: &mut String,
    desc: &MessageDescriptor,
    f: &FieldDescriptor,
    cold: ColdPlacement,
) {
    let boxed = runtime_path("::std::boxed::Box");
    let runtime = runtime_crate_path();
    let id = field_id(f);
    let m = field_raw(f);
    if f.is_map {
        let (k, v) = map_kv(f);
        let st = cold.store_mut(f);
        let map = if is_btree_map(f) { "TreeMap" } else { "Map" };
        emit_field_getter_doc(src, desc, f);
        if cold.stored_cold(f) {
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> {runtime}::{map}View<'_, {k}, {v}> {{ self.cold.as_ref().map(|c| c.{id}.as_view()).unwrap_or_else({runtime}::{map}View::empty) }}"
            );
        } else {
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> {runtime}::{map}View<'_, {k}, {v}> {{ self.{id}.as_view() }}"
            );
        }
        emit_mut_doc(src, f, false);
        let absent = if !defers_mut(f) {
            String::new()
        } else {
            deferred_mut(f, cold, &format!("{runtime}::MapMut"), "&mut ", "")
        };
        let _ = writeln!(
            src,
            "    pub fn {id}_mut(&mut self) -> {runtime}::{map}Mut<'_, {k}, {v}> {{ self.cached_size.dirty(); {absent}{st}.as_mut() }}"
        );
        emit_set_doc(src, desc, f);
        let absent = if cold.stored_cold(f) {
            "if v.is_empty() && self.cold.is_none() { return; } "
        } else {
            ""
        };
        let _ = writeln!(
            src,
            "    pub fn set_{m}(&mut self, v: impl {runtime}::IntoProxied<{runtime}::{map}<{k}, {v}>>) {{ let v = v.into_proxied({runtime}::__internal::Private); {absent}self.cached_size.dirty(); {st} = v; }}"
        );
        if is_selected_bytes(f) {
            emit_bytes_shared_accessor(src, f, cold);
        }
        return;
    }
    if f.cardinality == Cardinality::Repeated {
        let t = element_type(f);
        let st = cold.store_mut(f);
        emit_field_getter_doc(src, desc, f);
        if cold.stored_cold(f) {
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> {runtime}::RepeatedView<'_, {t}> {{ self.cold.as_ref().map(|c| c.{id}.as_view()).unwrap_or_else(|| {runtime}::RepeatedView::from_slice(&[])) }}"
            );
        } else {
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> {runtime}::RepeatedView<'_, {t}> {{ self.{id}.as_view() }}"
            );
        }
        emit_mut_doc(src, f, false);
        let absent = deferred_mut(
            f,
            cold,
            &format!("{runtime}::RepeatedMut"),
            "",
            ".as_mut_vec()",
        );
        let _ = writeln!(
            src,
            "    pub fn {id}_mut(&mut self) -> {runtime}::RepeatedMut<'_, {t}> {{ self.cached_size.dirty(); {absent}{st}.as_mut() }}"
        );
        emit_set_doc(src, desc, f);
        let _ = writeln!(
            src,
            "    pub fn set_{m}(&mut self, v: impl {runtime}::IntoProxied<{runtime}::Repeated<{t}>>) {{"
        );
        let _ = writeln!(
            src,
            "        let v = v.into_proxied({runtime}::__internal::Private);"
        );
        if cold.stored_cold(f) {
            // No cold storage means an empty input already matches the field.
            let _ = writeln!(
                src,
                "        if v.is_empty() && self.cold.is_none() {{ return; }}"
            );
        }
        let _ = writeln!(src, "        self.cached_size.dirty();");
        let value = if is_packed_scalar(f) {
            format!("{runtime}::rt::Packed::from_repeated(v)")
        } else {
            "v".to_string()
        };
        let _ = writeln!(src, "        {st} = {value};");
        let _ = writeln!(src, "    }}");
        if f.field_type == FieldType::Bytes && is_selected_bytes(f) {
            emit_bytes_shared_accessor(src, f, cold);
        }
        return;
    }
    if f.field_type == FieldType::Message || f.field_type == FieldType::Group {
        let t = scalar_type(f);
        let st = cold.store_mut(f);
        if cold.stored_cold(f) {
            emit_has_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn has_{m}(&self) -> bool {{ self.cold.as_ref().is_some_and(|c| c.{id}.is_some()) }}"
            );
            emit_field_getter_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> {t}View<'_> {{ self.{id}_opt().unwrap_or_default() }}"
            );
            emit_opt_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn {id}_opt(&self) -> ::core::option::Option<{t}View<'_>> {{ self.cold.as_ref().and_then(|c| c.{id}.as_deref()).map({t}View) }}"
            );
        } else {
            emit_has_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn has_{m}(&self) -> bool {{ self.{id}.is_some() }}"
            );
            emit_field_getter_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> {t}View<'_> {{ self.{id}_opt().unwrap_or_default() }}"
            );
            emit_opt_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn {id}_opt(&self) -> ::core::option::Option<{t}View<'_>> {{ self.{id}.as_deref().map({t}View) }}"
            );
        }
        emit_view_doc(src, f);
        let _ = writeln!(
            src,
            "    pub fn {id}_view(&self) -> {t}View<'_> {{ self.{id}() }}"
        );
        emit_set_doc(src, desc, f);
        let _ = writeln!(
            src,
            "    pub fn set_{m}(&mut self, v: impl {runtime}::IntoProxied<{t}>) {{"
        );
        let _ = writeln!(
            src,
            "        let v = v.into_proxied({runtime}::__internal::Private);"
        );
        let _ = writeln!(src, "        self.cached_size.dirty();");
        emit_oneof_clear(src, desc, f, cold);
        if is_lazy_msg(f) {
            let _ = writeln!(src, "        {st}.set_owned(v);");
        } else {
            let _ = writeln!(
                src,
                "        {st} = ::core::option::Option::Some({boxed}::new(v));"
            );
        }
        let _ = writeln!(src, "    }}");
        emit_mut_doc(src, f, true);
        let _ = writeln!(src, "    pub fn {id}_mut(&mut self) -> {t}Mut<'_> {{");
        let _ = writeln!(src, "        self.cached_size.dirty();");
        emit_oneof_clear(src, desc, f, cold);
        if is_lazy_msg(f) {
            let _ = writeln!(src, "        {t}Mut({st}.get_or_insert())");
            let _ = writeln!(src, "    }}");
            emit_clear_doc(src, f);
            let absent = if cold.stored_cold(f) {
                "if self.cold.is_none() { return; } "
            } else {
                ""
            };
            let _ = writeln!(
                src,
                "    pub fn clear_{m}(&mut self) {{ {absent}self.cached_size.dirty(); {st}.clear(); }}"
            );
        } else {
            let _ = writeln!(
                src,
                "        {t}Mut({st}.get_or_insert_with(|| {boxed}::new({t}::default())).as_mut())"
            );
            let _ = writeln!(src, "    }}");
            emit_clear_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn clear_{m}(&mut self) {{ self.cached_size.dirty(); {st} = ::core::option::Option::None; }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::String {
        let fallback = string_default_lit(f);
        let st = cold.store_mut(f);
        let read = if cold.stored_cold(f) {
            format!("self.cold.as_ref().and_then(|c| c.{id}.as_ref())")
        } else {
            format!("self.{id}.as_ref()")
        };
        let read_view = if cold.stored_cold(f) {
            format!("self.cold.as_ref().map(|c| c.{id}.as_view())")
        } else {
            format!("::core::option::Option::Some(self.{id}.as_view())")
        };
        if is_option(f) {
            emit_has_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn has_{m}(&self) -> bool {{ {read}.is_some() }}"
            );
            emit_field_getter_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> &{runtime}::ProtoStr {{ {read}.map(|s| s.as_view()).unwrap_or_else(|| {runtime}::ProtoStr::from_bytes({fallback})) }}"
            );
            emit_opt_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn {id}_opt(&self) -> ::core::option::Option<&{runtime}::ProtoStr> {{ {read}.map(|s| s.as_view()) }}"
            );
            emit_set_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn set_{m}(&mut self, v: impl {runtime}::IntoProxied<{runtime}::ProtoString>) {{"
            );
            let _ = writeln!(src, "        self.cached_size.dirty();");
            emit_oneof_clear(src, desc, f, cold);
            let _ = writeln!(
                src,
                "        {st} = ::core::option::Option::Some({boxed}::new({runtime}::rt::LazyStr::owned(v.into_proxied({runtime}::__internal::Private))));"
            );
            let _ = writeln!(src, "    }}");
            emit_clear_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn clear_{m}(&mut self) {{ self.cached_size.dirty(); {st} = ::core::option::Option::None; }}"
            );
        } else {
            emit_field_getter_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> &{runtime}::ProtoStr {{ {read_view}.unwrap_or_else(|| {runtime}::ProtoStr::from_bytes({fallback})) }}"
            );
            emit_set_doc(src, desc, f);
            let skip = if cold.stored_cold(f) {
                "if v.is_empty() && self.cold.is_none() { return; } "
            } else {
                ""
            };
            let _ = writeln!(
                src,
                "    pub fn set_{m}(&mut self, v: impl {runtime}::IntoProxied<{runtime}::ProtoString>) {{ let v = v.into_proxied({runtime}::__internal::Private); {skip}self.cached_size.dirty(); {st} = {runtime}::rt::LazyStr::owned(v); }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::Bytes {
        if is_selected_bytes(f) {
            emit_selected_bytes_accessors(src, desc, f, cold);
            return;
        }
        let fallback = bytes_default_lit(f);
        let st = cold.store_mut(f);
        let read = if cold.stored_cold(f) {
            format!("self.cold.as_ref().and_then(|c| c.{id}.as_ref())")
        } else {
            format!("self.{id}.as_ref()")
        };
        let read_bytes = if cold.stored_cold(f) {
            format!("self.cold.as_ref().map(|c| c.{id}.as_bytes())")
        } else {
            format!("::core::option::Option::Some(self.{id}.as_bytes())")
        };
        if is_option(f) {
            emit_has_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn has_{m}(&self) -> bool {{ {read}.is_some() }}"
            );
            emit_field_getter_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> &[u8] {{ {read}.map(|b| b.as_bytes()).unwrap_or({fallback}) }}"
            );
            emit_opt_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn {id}_opt(&self) -> ::core::option::Option<&[u8]> {{ {read}.map(|b| b.as_bytes()) }}"
            );
            emit_set_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn set_{m}(&mut self, v: impl {runtime}::IntoProxied<{runtime}::ProtoBytes>) {{"
            );
            let _ = writeln!(src, "        self.cached_size.dirty();");
            emit_oneof_clear(src, desc, f, cold);
            let _ = writeln!(
                src,
                "        {st} = ::core::option::Option::Some({boxed}::new({runtime}::rt::LazyBytes::owned(v.into_proxied({runtime}::__internal::Private))));"
            );
            let _ = writeln!(src, "    }}");
            emit_clear_doc(src, f);
            let _ = writeln!(
                src,
                "    pub fn clear_{m}(&mut self) {{ self.cached_size.dirty(); {st} = ::core::option::Option::None; }}"
            );
        } else {
            emit_field_getter_doc(src, desc, f);
            let _ = writeln!(
                src,
                "    pub fn {id}(&self) -> &[u8] {{ {read_bytes}.unwrap_or({fallback}) }}"
            );
            emit_set_doc(src, desc, f);
            let skip = if cold.stored_cold(f) {
                "if v.is_empty() && self.cold.is_none() { return; } "
            } else {
                ""
            };
            let _ = writeln!(
                src,
                "    pub fn set_{m}(&mut self, v: impl {runtime}::IntoProxied<{runtime}::ProtoBytes>) {{ let v = v.into_proxied({runtime}::__internal::Private); {skip}self.cached_size.dirty(); {st} = {runtime}::rt::LazyBytes::owned(v); }}"
            );
        }
        return;
    }
    let t = scalar_type(f);
    let enum_ty = enum_api_ty(f);
    let get_ty = enum_ty.as_deref().unwrap_or(t.as_ref());
    let wrap_open = enum_ty
        .as_ref()
        .map(|e| format!("{e}("))
        .unwrap_or_default();
    let wrap_close = if enum_ty.is_some() { ")" } else { "" };
    let def = scalar_default_expr(f);
    let set_ty = get_ty;
    let set_val = if enum_ty.is_some() { "v.0" } else { "v" };
    if is_option(f) && f.field_type == FieldType::Bool {
        emit_has_doc(src, f);
        let _ = writeln!(
            src,
            "    pub fn has_{m}(&self) -> bool {{ self.{id}.is_some() }}"
        );
        emit_field_getter_doc(src, desc, f);
        let _ = writeln!(
            src,
            "    pub fn {id}(&self) -> bool {{ self.{id}.unwrap_or({def}) }}"
        );
        emit_opt_doc(src, f);
        let _ = writeln!(
            src,
            "    pub fn {id}_opt(&self) -> ::core::option::Option<bool> {{ self.{id}.get() }}"
        );
        emit_set_doc(src, desc, f);
        let _ = writeln!(src, "    pub fn set_{m}(&mut self, v: bool) {{");
        let _ = writeln!(src, "        self.cached_size.dirty();");
        emit_oneof_clear(src, desc, f, cold);
        let _ = writeln!(src, "        self.{id} = {runtime}::rt::OptBool::some(v);");
        let _ = writeln!(src, "    }}");
        emit_clear_doc(src, f);
        let _ = writeln!(
            src,
            "    pub fn clear_{m}(&mut self) {{ self.cached_size.dirty(); self.{id} = {runtime}::rt::OptBool::NONE; }}"
        );
    } else if is_option(f) {
        emit_has_doc(src, f);
        let _ = writeln!(
            src,
            "    pub fn has_{m}(&self) -> bool {{ self.{id}.is_some() }}"
        );
        emit_field_getter_doc(src, desc, f);
        let _ = writeln!(
            src,
            "    pub fn {id}(&self) -> {get_ty} {{ {wrap_open}self.{id}.unwrap_or({def}){wrap_close} }}"
        );
        emit_opt_doc(src, f);
        let _ = writeln!(
            src,
            "    pub fn {id}_opt(&self) -> ::core::option::Option<{get_ty}> {{ self.{id}.map(|v| {wrap_open}v{wrap_close}) }}"
        );
        emit_set_doc(src, desc, f);
        let _ = writeln!(src, "    pub fn set_{m}(&mut self, v: {set_ty}) {{");
        let _ = writeln!(src, "        self.cached_size.dirty();");
        emit_oneof_clear(src, desc, f, cold);
        let _ = writeln!(
            src,
            "        self.{id} = ::core::option::Option::Some({set_val});"
        );
        let _ = writeln!(src, "    }}");
        emit_clear_doc(src, f);
        let _ = writeln!(
            src,
            "    pub fn clear_{m}(&mut self) {{ self.cached_size.dirty(); self.{id} = ::core::option::Option::None; }}"
        );
    } else {
        emit_field_getter_doc(src, desc, f);
        let _ = writeln!(
            src,
            "    pub fn {id}(&self) -> {get_ty} {{ {wrap_open}self.{id}{wrap_close} }}"
        );
        emit_set_doc(src, desc, f);
        let _ = writeln!(
            src,
            "    pub fn set_{m}(&mut self, v: {set_ty}) {{ self.cached_size.dirty(); self.{id} = {set_val}; }}"
        );
    }
}

pub(crate) fn enum_api_ty(f: &FieldDescriptor) -> Option<String> {
    if f.field_type != FieldType::Enum {
        return None;
    }
    let name = f
        .enum_ty
        .as_ref()
        .map(|e| e.full_name.as_str())
        .or(f.type_name.as_deref())
        .unwrap_or("UnknownEnum");
    Some(rust_type_path(name))
}

pub(crate) fn enum_first_number(f: &FieldDescriptor) -> i32 {
    f.enum_ty
        .as_ref()
        .and_then(|e| e.listed.first().map(|x| x.0))
        .unwrap_or(0)
}

pub(crate) fn scalar_default_expr(f: &FieldDescriptor) -> String {
    if f.field_type == FieldType::Enum {
        if let Some(d) = f.default.as_deref() {
            if let Ok(n) = d.parse::<i32>() {
                return n.to_string();
            }
            if let Some(n) = f.enum_ty.as_ref().and_then(|e| e.names.get(d)) {
                return n.to_string();
            }
        }
        return enum_first_number(f).to_string();
    }
    let Some(d) = f.default.as_deref() else {
        return match f.field_type {
            FieldType::Bool => "false".into(),
            FieldType::Float | FieldType::Double => "0.0".into(),
            _ => "0".into(),
        };
    };
    match f.field_type {
        FieldType::Bool => {
            if d.eq_ignore_ascii_case("true") {
                "true".into()
            } else {
                "false".into()
            }
        }
        FieldType::Float | FieldType::Double => {
            let f32ty = f.field_type == FieldType::Float;
            let inf = if f32ty {
                "f32::INFINITY"
            } else {
                "f64::INFINITY"
            };
            let ninf = if f32ty {
                "f32::NEG_INFINITY"
            } else {
                "f64::NEG_INFINITY"
            };
            let nan = if f32ty { "f32::NAN" } else { "f64::NAN" };
            let lower = d.to_ascii_lowercase();
            if lower == "inf" || lower == "infinity" || lower == "+inf" || lower == "+infinity" {
                inf.into()
            } else if lower == "-inf" || lower == "-infinity" {
                ninf.into()
            } else if lower == "nan" {
                nan.into()
            } else if d.contains('.') || d.contains('e') || d.contains('E') {
                d.to_string()
            } else {
                format!("{d}.0")
            }
        }
        _ => d.to_string(),
    }
}

pub(crate) fn rust_byte_lit(bytes: &[u8]) -> String {
    let mut out = String::from("b\"");
    out.reserve(bytes.len() + 1);
    for &b in bytes {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(b as char),
            _ => {
                out.push_str("\\x");
                out.push(HEX_DIGITS[(b >> 4) as usize] as char);
                out.push(HEX_DIGITS[(b & 0xf) as usize] as char);
            }
        }
    }
    out.push('"');
    out
}

pub(crate) fn unescape_c_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 1;
            match b[i] {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                b'\'' => out.push(b'\''),
                b'x' if i + 2 < b.len() => {
                    let h = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("00");
                    out.push(u8::from_str_radix(h, 16).unwrap_or(0));
                    i += 2;
                }
                c if c.is_ascii_digit() => {
                    let mut v = 0u8;
                    let mut n = 0;
                    while i < b.len() && n < 3 && b[i].is_ascii_digit() {
                        v = v.saturating_mul(8).saturating_add(b[i] - b'0');
                        i += 1;
                        n += 1;
                    }
                    out.push(v);
                    continue;
                }
                c => out.push(c),
            }
            i += 1;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

pub(crate) fn string_default_lit(f: &FieldDescriptor) -> String {
    match f.default.as_deref() {
        Some(d) => rust_byte_lit(&unescape_c_bytes(d)),
        None => "b\"\"".into(),
    }
}

pub(crate) fn bytes_default_lit(f: &FieldDescriptor) -> String {
    string_default_lit(f)
}

pub(crate) fn emit_enum(src: &mut String, ed: &crate::dynamic::EnumDescriptor) {
    let fmt = runtime_path("::std::fmt");

    let runtime = runtime_crate_path();
    let name = rust_ident(&ed.full_name);
    // Keep caller diagnostics on the public type while allowing its own implementations
    // to name that type and read its tuple field under a strict consumer lint policy.
    let impl_deprecation_allowance = if ed.deprecated {
        "#[allow(deprecated, reason = \"generated implementations must name their deprecated enum type\")]\n"
    } else {
        ""
    };
    let values = rust_enum_values(&ed.name, &ed.listed);
    let first = ed.listed.first().map(|x| x.0).unwrap_or(0);
    let known = values
        .iter()
        .map(|v| v.number.to_string())
        .collect::<Vec<_>>()
        .join(" | ");
    emit_doc_comments(src, &ed.comments, "", &ed.full_name, None);
    if !ed.comments.is_empty() {
        let _ = writeln!(src, "///");
    }
    let _ = writeln!(src, "/// The `{}` enum.", ed.full_name);
    if ed.deprecated {
        let _ = writeln!(src, "///");
        let _ = writeln!(src, "/// # Deprecated");
        let _ = writeln!(src, "#[deprecated]");
    }
    emit_type_attributes(src, &ed.full_name, "");
    emit_enum_attributes(src, &ed.full_name, "");
    let _ = writeln!(src, "#[repr(transparent)]");
    let _ = writeln!(
        src,
        "#[derive(::core::clone::Clone, ::core::marker::Copy, ::core::cmp::PartialEq, ::core::cmp::Eq, ::core::hash::Hash, ::core::cmp::PartialOrd, ::core::cmp::Ord)]"
    );
    let _ = writeln!(src, "pub struct {name}(pub i32);");
    let _ = writeln!(
        src,
        "    #[allow(non_upper_case_globals, reason = \"protobuf enum names\")]"
    );
    let _ = writeln!(src, "{impl_deprecation_allowance}impl {name} {{");
    let use_proto_comment_names = selective_comments_enabled();
    for v in &values {
        if let Some(c) = ed.value_comments(v.number) {
            let proto_name = if use_proto_comment_names {
                ed.values
                    .get(&v.number)
                    .map(String::as_str)
                    .unwrap_or(&v.name)
            } else {
                &v.name
            };
            emit_doc_comments(src, c, "    ", &ed.full_name, Some(proto_name));
            let _ = writeln!(src, "    ///");
        }
        let _ = writeln!(src, "    /// Enum value `{}` ({}).", v.name, v.number);
        if ed.is_value_deprecated(v.number) {
            let _ = writeln!(src, "    ///");
            let _ = writeln!(src, "    /// # Deprecated");
            let _ = writeln!(src, "    #[deprecated]");
        }
        let _ = writeln!(
            src,
            "    pub const {}: {name} = {name}({});",
            v.name, v.number
        );
        for a in &v.aliases {
            let _ = writeln!(src, "    pub const {a}: {name} = {name}({});", v.number);
        }
    }
    let _ = writeln!(
        src,
        "    fn constant_name(self) -> ::core::option::Option<&'static str> {{"
    );
    let _ = writeln!(
        src,
        "        #[allow(unreachable_patterns, reason = \"open enums\")]"
    );
    let _ = writeln!(src, "        ::core::option::Option::Some(match self.0 {{");
    for v in &values {
        let _ = writeln!(src, "            {} => \"{}\",", v.number, v.name);
    }
    let _ = writeln!(src, "            _ => return ::core::option::Option::None,");
    let _ = writeln!(src, "        }})");
    let _ = writeln!(src, "    }}");
    let _ = writeln!(src, "}}");
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl ::core::convert::From<{name}> for i32 {{"
    );
    let _ = writeln!(src, "    fn from(v: {name}) -> i32 {{ v.0 }}");
    let _ = writeln!(src, "}}");
    if ed.closed {
        let _ = writeln!(
            src,
            "{impl_deprecation_allowance}impl ::core::convert::TryFrom<i32> for {name} {{"
        );
        let _ = writeln!(src, "    type Error = {runtime}::UnknownEnumValue<Self>;");
        let _ = writeln!(
            src,
            "    fn try_from(val: i32) -> ::core::result::Result<Self, Self::Error> {{"
        );
        let _ = writeln!(
            src,
            "        if <Self as {runtime}::Enum>::is_known(val) {{ ::core::result::Result::Ok(Self(val)) }} else {{ ::core::result::Result::Err({runtime}::UnknownEnumValue::new({runtime}::__internal::Private, val)) }}"
        );
        let _ = writeln!(src, "    }}");
        let _ = writeln!(src, "}}");
    } else {
        let _ = writeln!(
            src,
            "{impl_deprecation_allowance}impl ::core::convert::From<i32> for {name} {{"
        );
        let _ = writeln!(src, "    fn from(val: i32) -> Self {{ Self(val) }}");
        let _ = writeln!(src, "}}");
    }
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl ::core::default::Default for {name} {{"
    );
    let _ = writeln!(src, "    fn default() -> Self {{ Self({first}) }}");
    let _ = writeln!(src, "}}");
    if !skip_selected_debug(&ed.full_name) {
        let _ = writeln!(
            src,
            "{impl_deprecation_allowance}impl {fmt}::Debug for {name} {{"
        );
        let _ = writeln!(
            src,
            "    fn fmt(&self, f: &mut {fmt}::Formatter<'_>) -> {fmt}::Result {{"
        );
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(n) = self.constant_name() {{ write!(f, \"{name}::{{n}}\") }} else {{ write!(f, \"{name}::from({{}})\", self.0) }}"
        );
        let _ = writeln!(src, "    }}");
        let _ = writeln!(src, "}}");
    }
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl {runtime}::__internal::SealedInternal for {name} {{}}"
    );
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl {runtime}::__internal::EntityType for {name} {{ type Tag = {runtime}::__internal::entity_tag::EnumTag; }}"
    );
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl {runtime}::Proxied for {name} {{ type View<'msg> = {name}; }}"
    );
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl {runtime}::AsView for {name} {{"
    );
    let _ = writeln!(src, "    type Proxied = Self;");
    let _ = writeln!(src, "    fn as_view(&self) -> Self {{ *self }}");
    let _ = writeln!(src, "}}");
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl<'msg> {runtime}::IntoView<'msg> for {name} {{"
    );
    let _ = writeln!(
        src,
        "    fn into_view<'shorter>(self) -> Self where 'msg: 'shorter {{ self }}"
    );
    let _ = writeln!(src, "}}");
    let _ = writeln!(
        src,
        "{impl_deprecation_allowance}impl {runtime}::Enum for {name} {{"
    );
    let _ = writeln!(src, "    const NAME: &'static str = \"{name}\";");
    if known.is_empty() {
        let _ = writeln!(src, "    fn is_known(_: i32) -> bool {{ false }}");
    } else {
        let _ = writeln!(
            src,
            "    fn is_known(value: i32) -> bool {{ matches!(value, {known}) }}"
        );
    }
    let _ = writeln!(src, "}}");
}

pub(crate) fn emit_nested_mods(
    src: &mut String,
    messages: &[String],
    enums: &[String],
    extensions: &[NestedExtension],
    pool: &DescriptorPool,
) {
    let msg_set: std::collections::BTreeSet<&str> = messages.iter().map(|s| s.as_str()).collect();
    #[derive(Default)]
    struct Node {
        children: std::collections::BTreeMap<String, Node>,
        items: Vec<(String, String)>,
        oneofs: Vec<(std::sync::Arc<MessageDescriptor>, NamedOneof)>,
    }
    let mut root = Node::default();
    let mut add = |full: &str, is_msg: bool| {
        let ident = rust_ident(full);
        let last = type_public_ident(full);
        let mut cur = full;
        let mut path = Vec::new();
        while let Some((parent, _)) = cur.rsplit_once('.') {
            if !msg_set.contains(parent) {
                break;
            }
            path.push(to_snake(&ident_last(parent)));
            cur = parent;
        }
        if path.is_empty() {
            return;
        }
        path.reverse();
        let mut node = &mut root;
        for p in &path {
            node = node.children.entry(p.clone()).or_default();
        }
        node.items.push((last.clone(), ident.clone()));
        if is_msg {
            node.items
                .push((format!("{last}View"), format!("{ident}View")));
            node.items
                .push((format!("{last}Mut"), format!("{ident}Mut")));
        }
    };
    for m in messages {
        add(m, true);
    }
    for e in enums {
        add(e, false);
    }
    for m in messages {
        let Some(desc) = pool.get_message(m) else {
            continue;
        };
        for oneof in named_oneofs(&desc, pool) {
            let mut node = &mut root;
            for name in message_module_path(m, &msg_set) {
                node = node.children.entry(name).or_default();
            }
            node.oneofs.push((std::sync::Arc::clone(&desc), oneof));
        }
    }
    for extension in extensions {
        let mut node = &mut root;
        for name in message_module_path(&extension.scope, &msg_set) {
            node = node.children.entry(name).or_default();
        }
        node.items
            .push((extension.export.clone(), extension.constant.clone()));
    }
    fn emit_node(src: &mut String, name: &str, node: &Node, depth: usize) {
        let _ = writeln!(src, "pub mod {name} {{");
        let prefix = "super::".repeat(depth);
        let mut sorted_items = node.items.clone();
        sorted_items.sort();
        for (export, ident) in &sorted_items {
            if export == ident {
                let _ = writeln!(src, "    pub use {prefix}{ident};");
            } else {
                let _ = writeln!(src, "    pub use {prefix}{ident} as {export};");
            }
        }
        for (desc, oneof) in &node.oneofs {
            oneof.emit_types(src, desc, &prefix);
        }
        for (child_name, child) in &node.children {
            emit_node(src, child_name, child, depth + 1);
        }
        let _ = writeln!(src, "}}");
    }
    for (name, node) in &root.children {
        emit_node(src, name, node, 1);
    }
}

/// Module path, below the package module, for the items nested in a message.
fn message_module_path(full: &str, emitted: &std::collections::BTreeSet<&str>) -> Vec<String> {
    let mut path = Vec::new();
    let mut current = full;
    while emitted.contains(current) {
        path.push(to_snake(&ident_last(current)));
        let Some((parent, _)) = current.rsplit_once('.') else {
            break;
        };
        current = parent;
    }
    path.reverse();
    path
}

/// A oneof that the schema declares, with the Rust names of its API.
pub(crate) struct NamedOneof {
    /// Accessor name, with a raw prefix when it is a keyword.
    accessor: String,
    /// Accessor name of the case, such as `payload_case`.
    case_accessor: String,
    /// Name of the borrowed enum, such as `PayloadOneof`.
    data: String,
    /// Name of the fieldless enum, such as `PayloadCase`.
    case: String,
    /// Field number and variant name, in field number order.
    variants: Vec<(u32, String)>,
}

pub(crate) fn named_oneofs(desc: &MessageDescriptor, pool: &DescriptorPool) -> Vec<NamedOneof> {
    let names = pool.oneof_names(&desc.full_name);
    if names.iter().all(String::is_empty) {
        return Vec::new();
    }
    bind_field_idents(desc);
    let mut methods = std::collections::BTreeSet::new();
    for f in desc.fields.values() {
        methods.extend(field_accessor_names(f, &field_raw(f), &field_id(f)));
    }
    let mut types = std::collections::BTreeSet::new();
    let mut oneofs = Vec::new();
    for (name, members) in names.iter().zip(&desc.oneofs) {
        if name.is_empty() || members.is_empty() {
            continue;
        }
        let mut accessor = name.clone();
        while is_reserved_accessor(&accessor)
            || methods.contains(&accessor)
            || methods.contains(&format!("{accessor}_case"))
        {
            accessor.push('_');
        }
        let case_accessor = format!("{accessor}_case");
        methods.insert(accessor.clone());
        methods.insert(case_accessor.clone());

        let mut base = upper_camel(name);
        while ["Oneof", "Case"].iter().any(|suffix| {
            let nested = format!("{}.{base}{suffix}", desc.full_name);
            types.contains(&format!("{base}{suffix}"))
                || pool.get_message(&nested).is_some()
                || pool.get_enum(&nested).is_some()
        }) {
            base.push('_');
        }
        let (data, case) = (format!("{base}Oneof"), format!("{base}Case"));
        types.insert(data.clone());
        types.insert(case.clone());

        let mut numbers = members.clone();
        numbers.sort_unstable();
        let mut used = std::collections::BTreeSet::new();
        let variants = numbers
            .into_iter()
            .filter_map(|number| {
                let mut variant = upper_camel(&desc.field(number)?.name);
                if !used.insert(variant.clone()) {
                    variant = format!("{variant}_{number}");
                    used.insert(variant.clone());
                }
                Some((number, variant))
            })
            .collect();
        oneofs.push(NamedOneof {
            accessor: field_ident_base(&accessor),
            case_accessor,
            data,
            case,
            variants,
        });
    }
    oneofs
}

/// `foo_bar` to `FooBar`, as Google's generator names oneof variants.
fn upper_camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper = true;
    for c in name.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.push(c.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if matches!(out.as_str(), "Self" | "_") {
        out.push('_');
    }
    out
}

impl NamedOneof {
    fn emit_accessors(
        &self,
        src: &mut String,
        desc: &MessageDescriptor,
        emitted: &std::collections::BTreeSet<&str>,
    ) {
        let module = message_module_path(&desc.full_name, emitted).join("::");
        let Self {
            accessor,
            case_accessor,
            data,
            case,
            variants,
        } = self;
        let name = accessor.trim_start_matches("r#");
        let _ = writeln!(src, "    /// The member of the `{name}` oneof that is set.");
        let _ = writeln!(
            src,
            "    pub fn {accessor}(&self) -> {module}::{data}<'_> {{"
        );
        for (number, variant) in variants {
            if let Some(f) = desc.field(*number) {
                let (id, raw) = (field_id(f), field_raw(f));
                let _ = writeln!(
                    src,
                    "        if self.has_{raw}() {{ return {module}::{data}::{variant}(self.{id}()); }}"
                );
            }
        }
        let _ = writeln!(
            src,
            "        {module}::{data}::not_set(::core::marker::PhantomData)"
        );
        let _ = writeln!(src, "    }}");
        let _ = writeln!(src, "    /// Which member of the `{name}` oneof is set.");
        let _ = writeln!(
            src,
            "    pub fn {case_accessor}(&self) -> {module}::{case} {{"
        );
        for (number, variant) in variants {
            if let Some(f) = desc.field(*number) {
                let raw = field_raw(f);
                let _ = writeln!(
                    src,
                    "        if self.has_{raw}() {{ return {module}::{case}::{variant}; }}"
                );
            }
        }
        let _ = writeln!(src, "        {module}::{case}::not_set");
        let _ = writeln!(src, "    }}");
    }

    fn emit_types(&self, src: &mut String, desc: &MessageDescriptor, prefix: &str) {
        let runtime = runtime_crate_path();
        let nested = |path: String| {
            if path.starts_with("::") || path.starts_with("crate::") {
                path
            } else {
                format!("{prefix}{path}")
            }
        };
        let name = self.accessor.trim_start_matches("r#");
        let _ = writeln!(src, "    /// Value of the `{name}` oneof.");
        let _ = writeln!(src, "    #[non_exhaustive]");
        let _ = writeln!(
            src,
            "    #[derive(::core::fmt::Debug, ::core::clone::Clone, ::core::marker::Copy)]"
        );
        let _ = writeln!(src, "    #[repr(u32)]");
        let _ = writeln!(src, "    pub enum {}<'msg> {{", self.data);
        for (number, variant) in &self.variants {
            let Some(f) = desc.field(*number) else {
                continue;
            };
            let value = match f.field_type {
                FieldType::String => format!("&'msg {runtime}::ProtoStr"),
                FieldType::Bytes => "&'msg [u8]".to_string(),
                FieldType::Message | FieldType::Group => {
                    format!("{}View<'msg>", nested(scalar_type(f).to_string()))
                }
                _ => match enum_api_ty(f) {
                    Some(ty) => nested(ty.to_string()),
                    None => scalar_type(f).to_string(),
                },
            };
            let _ = writeln!(src, "        {variant}({value}) = {number},");
        }
        let _ = writeln!(
            src,
            "        not_set(::core::marker::PhantomData<&'msg ()>) = 0,"
        );
        let _ = writeln!(src, "    }}");
        let _ = writeln!(src, "    /// Member of the `{name}` oneof.");
        let _ = writeln!(src, "    #[non_exhaustive]");
        let _ = writeln!(
            src,
            "    #[derive(::core::fmt::Debug, ::core::clone::Clone, ::core::marker::Copy, ::core::cmp::PartialEq, ::core::cmp::Eq)]"
        );
        let _ = writeln!(src, "    #[repr(C)]");
        let _ = writeln!(src, "    pub enum {} {{", self.case);
        for (number, variant) in &self.variants {
            let _ = writeln!(src, "        {variant} = {number},");
        }
        let _ = writeln!(src, "        not_set = 0,");
        let _ = writeln!(src, "    }}");
    }
}

/// Repeats every reading accessor on the view. A view is `Copy`, so these
/// return data that outlives the view value, unlike the methods found through
/// `Deref`.
fn emit_view_accessors(src: &mut String, view: &str, accessors: &str) {
    let mut methods = String::new();
    let mut deprecated = false;
    for line in accessors.lines() {
        if line.starts_with("    #[deprecated") {
            deprecated = true;
        }
        if !line.starts_with("    pub fn ") {
            continue;
        }
        let marker = std::mem::take(&mut deprecated);
        let Some((name, rest)) = line
            .strip_prefix("    pub fn ")
            .and_then(|line| line.split_once("(&self"))
        else {
            continue;
        };
        let Some((signature, _)) = rest.split_once(" {") else {
            continue;
        };
        let signature = signature
            .replace("'_", "'msg")
            .replace("&[u8]", "&'msg [u8]")
            .replace("&::", "&'msg ::")
            .replace("&crate::", "&'msg crate::")
            .replace("&super::", "&'msg super::");
        let args = signature
            .split_once(") ->")
            .map_or("", |(params, _)| params.trim_start_matches(", "))
            .split(", ")
            .filter_map(|param| param.split_once(": ").map(|(arg, _)| arg))
            .collect::<Vec<_>>()
            .join(", ");
        if marker {
            let _ = writeln!(methods, "    #[deprecated]");
        }
        let _ = writeln!(
            methods,
            "    pub fn {name}(self{signature} {{ self.0.{name}({args}) }}"
        );
    }
    if !methods.is_empty() {
        let _ = writeln!(src, "impl<'msg> {view}<'msg> {{");
        src.push_str(&methods);
        let _ = writeln!(src, "}}");
    }
}
