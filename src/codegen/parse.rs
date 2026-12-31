//! Generated binary parsing, validation and required-field checks.

use super::*;
use crate::dynamic::{Cardinality, DescriptorPool, FieldDescriptor, FieldType, MessageDescriptor};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

/// Required initialization follows the final live message tree. Resolve this
/// graph once during generation, including cycles and imported/map-entry types.
/// Required-free schemas retain the existing validation and lazy parse paths.
pub(crate) fn required_message_types(pool: &DescriptorPool, names: &[String]) -> BTreeSet<String> {
    let mut required: BTreeSet<_> = names
        .iter()
        .filter_map(|name| {
            pool.get_message(name)
                .filter(|message| {
                    message
                        .fields
                        .values()
                        .any(|field| field.cardinality == Cardinality::Required)
                })
                .map(|_| name.clone())
        })
        .collect();
    if required.is_empty() {
        return required;
    }
    let mut parents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in names {
        if let Some(message) = pool.get_message(name) {
            for target in message.fields.values().filter_map(field_message_name) {
                parents
                    .entry(target.trim_start_matches('.').to_owned())
                    .or_default()
                    .push(name.clone());
            }
        }
    }
    let mut pending: VecDeque<_> = required.iter().cloned().collect();
    while let Some(name) = pending.pop_front() {
        if let Some(ancestors) = parents.get(&name) {
            for parent in ancestors {
                if required.insert(parent.clone()) {
                    pending.push_back(parent.clone());
                }
            }
        }
    }
    required
}

fn field_message_name(field: &FieldDescriptor) -> Option<&str> {
    if !matches!(field.field_type, FieldType::Message | FieldType::Group) {
        return None;
    }
    field.type_name.as_deref().or_else(|| {
        field
            .message
            .as_ref()
            .map(|message| message.full_name.as_str())
    })
}

fn needs_initialization(name: &str) -> bool {
    REQUIRED_MESSAGE_TYPES.with(|types| {
        types
            .borrow()
            .as_ref()
            .is_some_and(|types| types.contains(name.trim_start_matches('.')))
    })
}

fn field_needs_initialization(field: &FieldDescriptor) -> bool {
    field_message_name(field).is_some_and(needs_initialization)
}

fn emit_child_required_check(src: &mut String, field: &FieldDescriptor, owner: &str) {
    let slot = format!("{owner}.{}", field_id(field));
    if field.is_map {
        let _ = writeln!(
            src,
            "        for (_, child) in {slot}.iter() {{ child.check_required()?; }}"
        );
    } else if field.cardinality == Cardinality::Repeated {
        let _ = writeln!(
            src,
            "        for child in {slot}.iter() {{ child.check_required()?; }}"
        );
    } else {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(child) = {slot}.as_deref() {{ child.check_required()?; }}"
        );
    }
}

// A short leaf can decode directly into the validated child's cache.
// Exclude fields whose presence can allocate separate storage. Recursive
// schemas can still use the terminal scalar case.
fn compact_child(
    owner: &MessageDescriptor,
    field: &FieldDescriptor,
    pool: &DescriptorPool,
) -> Option<bool> {
    let name = field_message_name(field)?.trim_start_matches('.');
    let child = pool.get_message(name)?;
    if child.message_set_wire_format || child.is_map_entry || is_extern_type(name) {
        return None;
    }
    if child.fields.values().all(|f| {
        f.cardinality == Cardinality::Optional
            && !f.is_map
            && !f.delimited
            && !is_option(f)
            && !matches!(
                f.field_type,
                FieldType::Message | FieldType::Group | FieldType::Bytes
            )
    }) {
        return Some(true);
    }
    (name == owner.full_name.trim_start_matches('.') && borrowed_self_validation(owner, false))
        .then_some(false)
}

/// The function that reads a child whose wire was already checked, or None
/// for a type that this generator did not write.
fn checked_child_merge(field: &FieldDescriptor, pool: &DescriptorPool) -> Option<&'static str> {
    let name = field_message_name(field)?.trim_start_matches('.');
    let child = pool.get_message(name)?;
    if child.message_set_wire_format || child.is_map_entry || is_extern_type(name) {
        return None;
    }
    Some(if uses_prevalidated_merge(&child) {
        "__pbrs_merge_prevalidated"
    } else {
        "merge_inner"
    })
}

pub(crate) fn uses_prevalidated_merge(desc: &MessageDescriptor) -> bool {
    desc.fields
        .values()
        .any(|field| is_lazy_msg(field) && !field_needs_initialization(field))
}

// A map-free, group-free, self-recursive subset can validate through borrowed
// subslices. Other targets keep the existing Wire path, including extern types
// and graphs that require merged-message initialization.
fn borrowed_self_validation(desc: &MessageDescriptor, initialize_tree: bool) -> bool {
    if initialize_tree
        || desc.message_set_wire_format
        || desc.is_map_entry
        || OWNED_MESSAGE_FIELDS.with(|owned| owned.get())
        || HAS_BOXED_FIELDS.with(|has| has.get())
    {
        return false;
    }
    let mut self_reference = false;
    for field in desc.fields.values() {
        if field.is_map
            || field.cardinality == Cardinality::Required
            || field.field_type == FieldType::Group
            || field.delimited
        {
            return false;
        }
        if matches!(field.field_type, FieldType::Message | FieldType::Group) {
            if field_message_name(field).map(|name| name.trim_start_matches('.'))
                != Some(desc.full_name.trim_start_matches('.'))
            {
                return false;
            }
            self_reference = true;
        }
    }
    self_reference && !is_extern_type(&desc.full_name)
}

pub(crate) fn emit_codec(
    src: &mut String,
    desc: &MessageDescriptor,
    cold: ColdPlacement,
    pool: &DescriptorPool,
) {
    let runtime = runtime_crate_path();
    let initialize_tree = needs_initialization(&desc.full_name);
    let borrowed_self = borrowed_self_validation(desc, initialize_tree);
    let required: Vec<_> = desc
        .fields
        .values()
        .filter(|f| f.cardinality == Cardinality::Required)
        .collect();
    let _ = writeln!(
        src,
        "    #[inline(always)] pub fn check_required(&self) -> ::core::result::Result<(), {runtime}::ParseError> {{"
    );
    for f in &required {
        let id = field_id(f);
        if is_option(f) {
            let missing = if cold.stored_cold(f) {
                format!("self.cold.as_deref().is_none_or(|c| c.{id}.is_none())")
            } else {
                format!("self.{id}.is_none()")
            };
            let _ = writeln!(
                src,
                "        if {missing} {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"missing required field\")); }}"
            );
        }
    }
    for field in desc
        .fields
        .values()
        .filter(|field| cold.stored_hot(field) && field_needs_initialization(field))
    {
        emit_child_required_check(src, field, "self");
    }
    let cold_children: Vec<_> = desc
        .fields
        .values()
        .filter(|field| cold.stored_cold(field) && field_needs_initialization(field))
        .collect();
    if !cold_children.is_empty() {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(c) = self.cold.as_deref() {{"
        );
        for field in cold_children {
            emit_child_required_check(src, field, "c");
        }
        let _ = writeln!(src, "        }}");
    }
    let _ = writeln!(src, "        ::core::result::Result::Ok(())");
    let _ = writeln!(src, "    }}");
    // A lone implicit scalar has no oneof, required fields or nested values.
    // Commit only after consuming the entire input. Duplicates and unknown
    // fields still go through the ordinary merge loop in wire order.
    let scalar = desc.fields.values().next().filter(|f| {
        f.number < 16
            && desc.fields.len() == 1
            && !cold.uses_cold_storage()
            && messages::can_merge_implicit_scalars(desc)
    });
    let direct = if let Some(field) = scalar {
        let _ = writeln!(src, "    #[inline(always)]");
        let slot = field_id(field);
        let key = field.number << 3;
        let kind = encode::wire_const(field.field_type);
        let read = read_scalar_expr(field.field_type, "data", "&mut end");
        format!(
            "if data.first() == ::core::option::Option::Some(&(({key} | {kind}) as u8)) && depth <= {runtime}::RECURSION_LIMIT {{
            let mut end = 1;
            let value = {read};
            if end == data.len() {{
                self.{slot} = value;
                self.cached_size.dirty();
                return ::core::result::Result::Ok(());
            }}
        }}
        "
        )
    } else {
        String::new()
    };
    let _ = writeln!(
        src,
        "    pub fn merge_bytes(&mut self, data: &[u8], depth: u32) -> ::core::result::Result<(), {runtime}::ParseError> {{ if data.is_empty() {{ return self.check_required(); }} {direct}let mut pos = 0; let mut wire = ::core::option::Option::None; self.merge_inner(data, &mut wire, &mut pos, depth, true, ::core::option::Option::None) }}"
    );
    let _ = writeln!(
        src,
        "    pub fn merge_bytes_dont_enforce(&mut self, data: &[u8], depth: u32) -> ::core::result::Result<(), {runtime}::ParseError> {{ if data.is_empty() {{ return ::core::result::Result::Ok(()); }} let mut pos = 0; let mut wire = ::core::option::Option::None; self.merge_inner(data, &mut wire, &mut pos, depth, false, ::core::option::Option::None) }}"
    );
    let _ = writeln!(
        src,
        "    pub fn merge_group(&mut self, data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, pos: &mut usize, num: u32, depth: u32) -> ::core::result::Result<(), {runtime}::ParseError> {{ self.merge_inner(data, wire, pos, depth, false, ::core::option::Option::Some(num)) }}"
    );
    let lights: Vec<_> = desc
        .fields
        .values()
        .filter(|f| is_light_merge_field(f))
        .collect();
    let heavies: Vec<_> = desc
        .fields
        .values()
        .filter(|f| !is_light_merge_field(f))
        .collect();
    let split_heavy = !desc.message_set_wire_format
        && (1..=4).contains(&lights.len())
        && !heavies.is_empty()
        && !OWNED_MESSAGE_FIELDS.with(|owned| owned.get());
    // A split loop is small enough to compile once for each mode, so that the
    // first parse does not carry the read of a checked child.
    let (mode, unchecked, checked) = if split_heavy {
        ("<const PREVALIDATED: bool>", "::<false>", "::<true>")
    } else {
        ("", "", "")
    };
    let (mode_arg, unchecked_arg, checked_arg) = if split_heavy {
        ("", "", "")
    } else {
        (", prevalidated: bool", ", false", ", true")
    };
    let prevalidated = uses_prevalidated_merge(desc);
    if prevalidated {
        let _ = writeln!(
            src,
            "    pub fn merge_inner(&mut self, data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, pos: &mut usize, depth: u32, enforce: bool, until: ::core::option::Option<u32>) -> ::core::result::Result<(), {runtime}::ParseError> {{ self.__pbrs_merge_mode{unchecked}(data, wire, pos, depth, enforce, until{unchecked_arg}) }}"
        );
        let _ = writeln!(
            src,
            "    #[doc(hidden)] pub fn __pbrs_merge_prevalidated(&mut self, data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, pos: &mut usize, depth: u32, enforce: bool, until: ::core::option::Option<u32>) -> ::core::result::Result<(), {runtime}::ParseError> {{ self.__pbrs_merge_mode{checked}(data, wire, pos, depth, enforce, until{checked_arg}) }}"
        );
        let _ = writeln!(
            src,
            "    fn __pbrs_merge_mode{mode}(&mut self, data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, pos: &mut usize, depth: u32, enforce: bool, until: ::core::option::Option<u32>{mode_arg}) -> ::core::result::Result<(), {runtime}::ParseError> {{"
        );
        if split_heavy {
            let _ = writeln!(src, "        let prevalidated = PREVALIDATED;");
        }
    } else {
        let _ = writeln!(
            src,
            "    pub fn merge_inner(&mut self, data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, pos: &mut usize, depth: u32, enforce: bool, until: ::core::option::Option<u32>) -> ::core::result::Result<(), {runtime}::ParseError> {{"
        );
    }
    let _ = writeln!(
        src,
        "        if depth > {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }} let _ = enforce;"
    );
    if messages::needs_size_cache(desc) {
        let _ = writeln!(src, "        self.cached_size.dirty();");
    }
    let _ = writeln!(src, "        while *pos < data.len() {{");
    if prevalidated && split_heavy {
        emit_short_merges(src, desc, cold, pool);
    }
    let _ = writeln!(
        src,
        "            let (n, w) = {runtime}::rt::decode_tag(data, pos)?;"
    );
    let _ = writeln!(
        src,
        "            if let ::core::option::Option::Some(g) = until {{ if w == {runtime}::rt::WIRE_EGROUP {{ if n != g {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"mismatched end-group\")); }} return ::core::result::Result::Ok(()); }} }}"
    );
    if split_heavy {
        for f in &lights {
            let _ = writeln!(src, "            if n == {} {{", f.number);
            let _ = writeln!(src, "                match w {{");
            emit_merge_arm(src, desc, f, cold, pool);
            let _ = writeln!(
                src,
                "                    _ => self.unknown.fields.push({runtime}::rt::capture_unknown_with_depth(data, pos, n, w, depth)?),"
            );
            let _ = writeln!(src, "                }}");
            let _ = writeln!(src, "                continue;");
            let _ = writeln!(src, "            }}");
        }
        if prevalidated {
            let _ = writeln!(
                src,
                "            self.__pbrs_merge_heavy(n, w, data, wire, pos, depth, prevalidated)?;"
            );
        } else {
            let _ = writeln!(
                src,
                "            self.merge_heavy(n, w, data, wire, pos, depth)?;"
            );
        }
    } else {
        let _ = writeln!(src, "            match n {{");
        if desc.message_set_wire_format {
            emit_message_set_merge(src, desc);
        }
        for f in desc.fields.values() {
            if desc.message_set_wire_format && f.number == 1 {
                continue;
            }
            let _ = writeln!(src, "            {} => match w {{", f.number);
            emit_merge_arm(src, desc, f, cold, pool);
            let _ = writeln!(
                src,
                "                _ => self.unknown.fields.push({runtime}::rt::capture_unknown_with_depth(data, pos, n, w, depth)?),"
            );
            let _ = writeln!(src, "            }}");
        }
        let _ = writeln!(
            src,
            "                _ => self.unknown.fields.push({runtime}::rt::capture_unknown_with_depth(data, pos, n, w, depth)?),"
        );
        let _ = writeln!(src, "            }}");
    }
    let _ = writeln!(src, "        }}");
    let _ = writeln!(
        src,
        "        if until.is_some() {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"truncated group\")); }}"
    );
    let _ = writeln!(src, "        if enforce {{ self.check_required()?; }}");
    let _ = writeln!(src, "        ::core::result::Result::Ok(())");
    let _ = writeln!(src, "    }}");
    if split_heavy {
        let _ = writeln!(src, "    #[inline(never)]");
        if prevalidated {
            let _ = writeln!(
                src,
                "    fn __pbrs_merge_heavy(&mut self, n: u32, w: u32, data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, pos: &mut usize, depth: u32, prevalidated: bool) -> ::core::result::Result<(), {runtime}::ParseError> {{"
            );
        } else {
            let _ = writeln!(
                src,
                "    fn merge_heavy(&mut self, n: u32, w: u32, data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, pos: &mut usize, depth: u32) -> ::core::result::Result<(), {runtime}::ParseError> {{"
            );
        }
        let _ = writeln!(src, "        match n {{");
        for f in &heavies {
            let _ = writeln!(src, "            {} => match w {{", f.number);
            emit_merge_arm(src, desc, f, cold, pool);
            let _ = writeln!(
                src,
                "                _ => self.unknown.fields.push({runtime}::rt::capture_unknown_with_depth(data, pos, n, w, depth)?),"
            );
            let _ = writeln!(src, "            }}");
        }
        let _ = writeln!(
            src,
            "            _ => self.unknown.fields.push({runtime}::rt::capture_unknown_with_depth(data, pos, n, w, depth)?),"
        );
        let _ = writeln!(src, "        }}");
        let _ = writeln!(src, "        ::core::result::Result::Ok(())");
        let _ = writeln!(src, "    }}");
    }

    let _ = writeln!(
        src,
        "    pub fn validate_inner(wire: &{runtime}::rt::Wire, pos: &mut usize, depth: u32) -> ::core::result::Result<(), {runtime}::ParseError> {{ Self::validate_until(wire, pos, depth, ::core::option::Option::None) }}"
    );
    let _ = writeln!(
        src,
        "    pub fn validate_until(wire: &{runtime}::rt::Wire, pos: &mut usize, depth: u32, until: ::core::option::Option<u32>) -> ::core::result::Result<(), {runtime}::ParseError> {{"
    );
    if borrowed_self {
        let _ = writeln!(
            src,
            "        fn __pbrs_validate_self(data: &[u8], pos: &mut usize, mut depth: u32, until: ::core::option::Option<u32>) -> ::core::result::Result<(), {runtime}::ParseError> {{"
        );
    }
    let _ = writeln!(
        src,
        "        if depth > {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }}"
    );
    if initialize_tree {
        // A stateless per-occurrence validator cannot initialize a split
        // singular message or discard a replaced oneof/map value correctly.
        let _ = writeln!(
            src,
            "        let mut value = Self::default(); let mut source = ::core::option::Option::Some(wire.clone()); value.merge_inner(wire.as_slice(), &mut source, pos, depth, false, until)?; value.check_required()"
        );
        let _ = writeln!(src, "    }}");
    } else {
        if !borrowed_self {
            let _ = writeln!(src, "        let data = wire.as_slice();");
        }
        if !required.is_empty() {
            let _ = writeln!(src, "        let mut seen = 0u64;");
        }
        let _ = writeln!(src, "        while *pos < data.len() {{");
        if borrowed_self {
            emit_short_checks(src, desc);
        }
        let _ = writeln!(
            src,
            "            let (n, w) = {runtime}::rt::decode_tag(data, pos)?;"
        );
        let _ = writeln!(
            src,
            "            if let ::core::option::Option::Some(g) = until {{ if w == {runtime}::rt::WIRE_EGROUP {{ if n != g {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"mismatched end-group\")); }} return ::core::result::Result::Ok(()); }} }}"
        );
        let _ = writeln!(src, "            match n {{");
        if desc.message_set_wire_format {
            let _ = writeln!(src, "            1 => match w {{");
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_LEN => {{ let inner = {runtime}::rt::read_len_bytes(data, pos)?; let mut ip = 0; while ip < inner.len() {{ let (nn, ww) = {runtime}::rt::decode_tag(inner, &mut ip)?; {runtime}::rt::skip_field_with_number_and_depth(inner, &mut ip, nn, ww, depth + 1)?; }} }}"
            );
            let _ = writeln!(
                src,
                "                _ => {runtime}::rt::skip_field_with_number_and_depth(data, pos, n, w, depth)?,"
            );
            let _ = writeln!(src, "            }}");
        }
        for f in desc.fields.values() {
            if desc.message_set_wire_format && f.number == 1 {
                continue;
            }
            let bit = required.iter().position(|r| r.number == f.number);
            let _ = writeln!(src, "            {} => match w {{", f.number);
            emit_validate_arm(src, f, bit, borrowed_self);
            let _ = writeln!(
                src,
                "                _ => {runtime}::rt::skip_field_with_number_and_depth(data, pos, n, w, depth)?,"
            );
            let _ = writeln!(src, "            }}");
        }
        let _ = writeln!(
            src,
            "                _ => {runtime}::rt::skip_field_with_number_and_depth(data, pos, n, w, depth)?,"
        );
        let _ = writeln!(src, "            }}");
        let _ = writeln!(src, "        }}");
        let _ = writeln!(
            src,
            "        if until.is_some() {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"truncated group\")); }}"
        );
        if !required.is_empty() {
            let all = (1u64 << required.len()) - 1;
            let _ = writeln!(
                src,
                "        if seen != {all} {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"missing required field\")); }}"
            );
        }
        let _ = writeln!(src, "        ::core::result::Result::Ok(())");
        if borrowed_self {
            let _ = writeln!(src, "        }}");
            let _ = writeln!(
                src,
                "        __pbrs_validate_self(wire.as_slice(), pos, depth, until)"
            );
        }
        let _ = writeln!(src, "    }}");
    }

    if messages::needs_size_cache(desc) {
        let _ = writeln!(src, "    pub fn compute_size(&self) -> u64 {{");
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(n) = self.cached_size.get() {{ return n; }}"
        );
        let _ = writeln!(src, "        let mut n = self.unknown.encoded_len();");
        if desc.message_set_wire_format {
            emit_message_set_size(src, desc);
        } else {
            for f in desc.fields.values().filter(|f| cold.stored_hot(f)) {
                emit_size(src, f, "self");
            }
            if cold.uses_cold_storage() {
                let _ = writeln!(
                    src,
                    "        if let ::core::option::Option::Some(c) = self.cold.as_deref() {{"
                );
                for f in desc.fields.values().filter(|f| cold.stored_cold(f)) {
                    emit_size(src, f, "c");
                }
                let _ = writeln!(src, "        }}");
            }
        }
        let _ = writeln!(src, "        self.cached_size.set(n);");
        let _ = writeln!(src, "        n");
        let _ = writeln!(src, "    }}");
    } else {
        let _ = writeln!(
            src,
            "    #[inline] pub fn compute_size(&self) -> u64 {{ self.unknown.encoded_len() }}"
        );
    }

    if encode::message_can_share_bytes(desc) {
        let _ = writeln!(src, "    #[doc(hidden)]");
        let _ = writeln!(src, "    #[inline]");
        let _ = writeln!(src, "    pub fn __pbrs_shared_bytes_len(&self) -> usize {{");
        let _ = writeln!(src, "        let mut n = 0usize;");
        for f in desc
            .fields
            .values()
            .filter(|f| cold.stored_hot(f) && encode::field_can_share_bytes(f))
        {
            encode::emit_shared_size(src, f, "self");
        }
        if cold.uses_cold_storage()
            && desc
                .fields
                .values()
                .any(|f| cold.stored_cold(f) && encode::field_can_share_bytes(f))
        {
            let _ = writeln!(
                src,
                "        if let ::core::option::Option::Some(c) = self.cold.as_deref() {{"
            );
            for f in desc
                .fields
                .values()
                .filter(|f| cold.stored_cold(f) && encode::field_can_share_bytes(f))
            {
                encode::emit_shared_size(src, f, "c");
            }
            let _ = writeln!(src, "        }}");
        }
        let _ = writeln!(src, "        n");
        let _ = writeln!(src, "    }}");
    }

    let _ = writeln!(
        src,
        "    pub fn write_to(&self, out: &mut impl {runtime}::rt::WireOut) {{"
    );
    if desc.message_set_wire_format {
        emit_message_set_write(src, desc);
    } else if cold.uses_cold_storage() {
        // Keep the wire order independent of the storage layout.  Duplicate
        // the hot-field emission in the two arms so encoding still pays for
        // only one cold-storage presence check.
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(c) = self.cold.as_deref() {{"
        );
        for f in desc.fields.values() {
            emit_write(src, f, if cold.stored_cold(f) { "c" } else { "self" });
        }
        let _ = writeln!(src, "        }} else {{");
        for f in desc.fields.values().filter(|f| cold.stored_hot(f)) {
            emit_write(src, f, "self");
        }
        let _ = writeln!(src, "        }}");
    } else {
        for f in desc.fields.values() {
            emit_write(src, f, "self");
        }
    }
    let _ = writeln!(src, "        self.unknown.encode(out);");
    let _ = writeln!(src, "    }}");
}

pub(crate) fn emit_message_set_merge(src: &mut String, desc: &MessageDescriptor) {
    let boxed = runtime_path("::std::boxed::Box");

    let runtime = runtime_crate_path();
    let _ = writeln!(
        src,
        "            1 => match w {{ {runtime}::rt::WIRE_SGROUP | {runtime}::rt::WIRE_LEN => {{"
    );
    let _ = writeln!(
        src,
        "                    let mut type_id: ::core::option::Option<u32> = ::core::option::Option::None; let mut payload: ::core::option::Option<&[u8]> = ::core::option::Option::None;"
    );
    let _ = writeln!(
        src,
        "                    if w == {runtime}::rt::WIRE_LEN {{ let inner = {runtime}::rt::read_len_bytes(data, pos)?; let mut p = 0; while p < inner.len() {{ let (n, ww) = {runtime}::rt::decode_tag(inner, &mut p)?; match (n, ww) {{ (2, {runtime}::rt::WIRE_VARINT) => {{ let number = {runtime}::rt::decode_varint(inner, &mut p)? as u32; if number == 0 {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"invalid message set type id\")); }} if type_id.is_none() {{ type_id = ::core::option::Option::Some(number); }} }}, (3, {runtime}::rt::WIRE_LEN) => {{ let body = {runtime}::rt::read_len_bytes(inner, &mut p)?; if payload.is_none() {{ payload = ::core::option::Option::Some(body); }} }}, _ => {runtime}::rt::skip_field_with_number_and_depth(inner, &mut p, n, ww, depth + 1)?, }} }} }} else {{ loop {{ let (n, ww) = {runtime}::rt::decode_tag(data, pos)?; if ww == {runtime}::rt::WIRE_EGROUP && n == 1 {{ break; }} match (n, ww) {{ (2, {runtime}::rt::WIRE_VARINT) => {{ let number = {runtime}::rt::decode_varint(data, pos)? as u32; if number == 0 {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"invalid message set type id\")); }} if type_id.is_none() {{ type_id = ::core::option::Option::Some(number); }} }}, (3, {runtime}::rt::WIRE_LEN) => {{ let body = {runtime}::rt::read_len_bytes(data, pos)?; if payload.is_none() {{ payload = ::core::option::Option::Some(body); }} }}, _ => {runtime}::rt::skip_field_with_number_and_depth(data, pos, n, ww, depth + 1)?, }} }} }}"
    );
    let _ = writeln!(
        src,
        "                    let (::core::option::Option::Some(type_id), ::core::option::Option::Some(payload)) = (type_id, payload) else {{ continue; }};"
    );
    let _ = writeln!(src, "                    match type_id {{");
    for f in desc.fields.values() {
        let id = field_id(f);
        let t = scalar_type(f);
        let num = f.number;
        let merge = if field_needs_initialization(f) {
            "merge_bytes_dont_enforce"
        } else {
            "merge_bytes"
        };
        if is_lazy_msg(f) {
            let _ = writeln!(
                src,
                "                        {num} => {{ if self.{id}.is_some() {{ self.{id}.get_or_insert().{merge}(payload, depth + 1)?; }} else {{ let mut inner = {t}::default(); inner.{merge}(payload, depth + 1)?; self.{id} = {runtime}::rt::LazyMsg::from_owned(inner); }} }}"
            );
        } else {
            let _ = writeln!(
                src,
                "                        {num} => {{ match &mut self.{id} {{ ::core::option::Option::Some(existing) => existing.{merge}(payload, depth + 1)?, ::core::option::Option::None => {{ let mut inner = {t}::default(); inner.{merge}(payload, depth + 1)?; self.{id} = ::core::option::Option::Some({boxed}::new(inner)); }} }} }}"
            );
        }
    }
    let _ = writeln!(
        src,
        "                        _ => {{ let mut u = {runtime}::UnknownFields::default(); u.fields.push({runtime}::rt::UnknownField::Varint {{ number: 2, value: u64::from(type_id) }}); u.fields.push({runtime}::rt::UnknownField::LengthDelimited {{ number: 3, value: payload.to_vec() }}); self.unknown.fields.push({runtime}::rt::UnknownField::Group {{ number: 1, fields: u }}); }}"
    );
    let _ = writeln!(src, "                    }}");
    let _ = writeln!(src, "                }}");
    let _ = writeln!(
        src,
        "                _ => self.unknown.fields.push({runtime}::rt::capture_unknown_with_depth(data, pos, n, w, depth)?),"
    );
    let _ = writeln!(src, "            }}");
}

pub(crate) fn emit_message_set_size(src: &mut String, desc: &MessageDescriptor) {
    let runtime = runtime_crate_path();
    for f in desc.fields.values() {
        let id = field_id(f);
        let num = f.number;
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(m) = self.{id}.as_deref() {{ let inner = m.compute_size(); let item = {runtime}::rt::tag_len(2, {runtime}::rt::WIRE_VARINT) + {runtime}::rt::varint_len({num} as u64) + {runtime}::rt::key_len_value_len(3, inner); n += {runtime}::rt::tag_len(1, {runtime}::rt::WIRE_SGROUP) + item + {runtime}::rt::tag_len(1, {runtime}::rt::WIRE_EGROUP); }}"
        );
    }
}

pub(crate) fn emit_message_set_write(src: &mut String, desc: &MessageDescriptor) {
    let runtime = runtime_crate_path();
    for f in desc.fields.values() {
        let id = field_id(f);
        let num = f.number;
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(m) = self.{id}.as_deref() {{ {runtime}::rt::encode_tag(out, 1, {runtime}::rt::WIRE_SGROUP); {runtime}::rt::encode_tag(out, 2, {runtime}::rt::WIRE_VARINT); {runtime}::rt::encode_varint(out, {num} as u64); {runtime}::rt::encode_len_header(out, 3, m.compute_size()); m.write_to(out); {runtime}::rt::encode_tag(out, 1, {runtime}::rt::WIRE_EGROUP); }}"
        );
    }
}

pub(crate) fn read_scalar_expr(ty: FieldType, buf: &str, pos: &str) -> String {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::Double => format!("f64::from_bits({runtime}::rt::read_fixed64({buf}, {pos})?)"),
        FieldType::Float => format!("f32::from_bits({runtime}::rt::read_fixed32({buf}, {pos})?)"),
        FieldType::Fixed64 => format!("{runtime}::rt::read_fixed64({buf}, {pos})?"),
        FieldType::Sfixed64 => format!("{runtime}::rt::read_fixed64({buf}, {pos})? as i64"),
        FieldType::Fixed32 => format!("{runtime}::rt::read_fixed32({buf}, {pos})?"),
        FieldType::Sfixed32 => format!("{runtime}::rt::read_fixed32({buf}, {pos})? as i32"),
        FieldType::Sint32 => {
            format!("{runtime}::rt::decode_zigzag32({runtime}::rt::decode_varint({buf}, {pos})?)")
        }
        FieldType::Sint64 => {
            format!("{runtime}::rt::decode_zigzag64({runtime}::rt::decode_varint({buf}, {pos})?)")
        }
        FieldType::Bool => format!("{runtime}::rt::decode_varint({buf}, {pos})? != 0"),
        FieldType::Int64 => format!("{runtime}::rt::decode_varint({buf}, {pos})? as i64"),
        FieldType::Uint64 => format!("{runtime}::rt::decode_varint({buf}, {pos})?"),
        FieldType::Uint32 => format!("{runtime}::rt::decode_varint({buf}, {pos})? as u32"),
        _ => format!("{runtime}::rt::decode_varint({buf}, {pos})? as i32"),
    }
}

/// The tag of a field that generated parsers look for before they decode one.
fn short_tag(f: &FieldDescriptor, types: &[FieldType]) -> Option<u32> {
    let wire = match f.field_type {
        FieldType::Message => 2,
        _ => 0,
    };
    (f.number < 16
        && f.cardinality == Cardinality::Optional
        && !f.is_map
        && !f.delimited
        && types.contains(&f.field_type))
    .then_some(f.number << 3 | wire)
}

const SHORT_SCALARS: [FieldType; 5] = [
    FieldType::Int32,
    FieldType::Uint32,
    FieldType::Int64,
    FieldType::Uint64,
    FieldType::Bool,
];

/// Read one-byte integers and short children of a checked tree without the
/// general field loop. Any other form falls through to it.
fn emit_short_merges(
    src: &mut String,
    desc: &MessageDescriptor,
    cold: ColdPlacement,
    pool: &DescriptorPool,
) {
    let runtime = runtime_crate_path();
    let plain = |f: &&FieldDescriptor| f.oneof_index.is_none() && cold.stored_hot(f);
    for f in desc.fields.values().filter(plain) {
        let st = cold.store_mut(f);
        if let Some(tag) = short_tag(f, &SHORT_SCALARS).filter(|_| !is_option(f)) {
            let value = match f.field_type {
                FieldType::Bool => "value != 0".to_string(),
                FieldType::Int32 => "i32::from(value)".to_string(),
                FieldType::Uint32 => "u32::from(value)".to_string(),
                FieldType::Int64 => "i64::from(value)".to_string(),
                _ => "u64::from(value)".to_string(),
            };
            let _ = writeln!(
                src,
                "            if let ::core::option::Option::Some(value) = {runtime}::rt::short_varint(data, pos, {tag}) {{ {st} = {value}; continue; }}"
            );
        } else if let Some(tag) = short_tag(f, &[FieldType::Message])
            .filter(|_| is_lazy_msg(f) && !field_needs_initialization(f))
        {
            let Some(merge) = checked_child_merge(f, pool) else {
                continue;
            };
            let t = scalar_type(f);
            let _ = writeln!(
                src,
                "            if prevalidated && {st}.is_none() && depth < {runtime}::RECURSION_LIMIT && data[*pos] == {tag} {{ *pos += 1; let (s, e) = {runtime}::rt::read_len_span(data, pos)?; {st}.fill({runtime}::rt::LazyMsg::read_child(wire, data, s..e, depth + 1, {t}::{merge})?); continue; }}"
            );
        }
    }
}

/// The same for the validator of a message that contains itself. A child that
/// ends with its parent needs no call, because nothing follows it.
fn emit_short_checks(src: &mut String, desc: &MessageDescriptor) {
    let runtime = runtime_crate_path();
    for f in desc.fields.values() {
        if let Some(tag) = short_tag(f, &SHORT_SCALARS) {
            let _ = writeln!(
                src,
                "            if {runtime}::rt::short_varint(data, pos, {tag}).is_some() {{ continue; }}"
            );
        } else if let Some(tag) = short_tag(f, &[FieldType::Message]) {
            let _ = writeln!(
                src,
                "            if data[*pos] == {tag} {{ *pos += 1; let (s, e) = {runtime}::rt::read_len_span(data, pos)?; if e == data.len() && until.is_none() {{ if depth >= {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }} *pos = s; depth += 1; continue; }} __pbrs_validate_self(&data[s..e], &mut 0, depth + 1, ::core::option::Option::None)?; continue; }}"
            );
        }
    }
}

pub(crate) fn emit_validate_arm(
    src: &mut String,
    f: &FieldDescriptor,
    req_bit: Option<usize>,
    borrowed_self: bool,
) {
    let runtime = runtime_crate_path();
    let num = f.number;
    let mark = if let Some(b) = req_bit {
        format!(" seen |= 1 << {b};")
    } else {
        String::new()
    };
    if f.is_map {
        let _ = writeln!(src, "                {runtime}::rt::WIRE_LEN => {{");
        let _ = writeln!(
            src,
            "                    if depth >= {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }}"
        );
        let _ = writeln!(
            src,
            "                    let entry_depth = depth + 1; let (s, e) = {runtime}::rt::read_len_span(data, pos)?; let mut ip = 0; wire.with_window(s, e, |w| -> ::core::result::Result<(), {runtime}::ParseError> {{ let d = w.as_slice();"
        );
        // A lazy child is stored once this passes. Reading it later has no way
        // to report an error, so check every string its decoder will check.
        let mut arms = String::new();
        for (number, ty) in [(1, map_key_ty(f)), (2, map_val_ty(f))] {
            let entry_field = f.message.as_ref().and_then(|entry| entry.field(number));
            let utf8 = f.utf8_validate || entry_field.is_some_and(|field| field.utf8_validate);
            if ty == FieldType::String && utf8 {
                let _ = write!(
                    arms,
                    "({number}, {runtime}::rt::WIRE_LEN) => {{ let (s, e) = {runtime}::rt::read_len_span(d, &mut ip)?; {runtime}::rt::require_utf8(&d[s..e])?; }}, "
                );
            }
        }
        if matches!(map_val_ty(f), FieldType::Message | FieldType::Group) {
            let (_, value_type) = map_kv(f);
            let _ = write!(
                arms,
                "(2, {runtime}::rt::WIRE_LEN) => {{ if entry_depth >= {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }} let (vs, ve) = {runtime}::rt::read_len_span(d, &mut ip)?; let mut vp = 0; w.with_window(vs, ve, |w| {value_type}::validate_inner(w, &mut vp, entry_depth + 1))?; }}, "
            );
        }
        let skip = format!(
            "{runtime}::rt::skip_field_with_number_and_depth(d, &mut ip, nn, ww, entry_depth)?"
        );
        let body = if arms.is_empty() {
            format!("{skip};")
        } else {
            format!("match (nn, ww) {{ {arms}_ => {skip}, }}")
        };
        let _ = writeln!(
            src,
            "                    while ip < d.len() {{ let (nn, ww) = {runtime}::rt::decode_tag(d, &mut ip)?; {body} }} ::core::result::Result::Ok(()) }})?;{mark}"
        );
        let _ = writeln!(src, "                }}");
        return;
    }
    if f.cardinality == Cardinality::Repeated {
        if f.field_type == FieldType::String {
            let utf = if f.utf8_validate {
                runtime_path("::pbrs::rt::require_utf8(&data[s..e])?;")
            } else {
                Cow::Borrowed("")
            };
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; {utf}{mark} }}"
            );
        } else if f.field_type == FieldType::Bytes {
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_LEN => {{ {runtime}::rt::read_len_span(data, pos)?;{mark} }}"
            );
        } else if f.field_type == FieldType::Message {
            if borrowed_self {
                let _ = writeln!(
                    src,
                    "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; let mut ip = 0; __pbrs_validate_self(&data[s..e], &mut ip, depth + 1, ::core::option::Option::None)?;{mark} }}"
                );
            } else {
                let t = scalar_type(f);
                let _ = writeln!(
                    src,
                    "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; let mut ip = 0; wire.with_window(s, e, |wire| {t}::validate_inner(wire, &mut ip, depth + 1))?;{mark} }}"
                );
            }
        } else if f.field_type == FieldType::Group || f.delimited {
            let t = scalar_type(f);
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_SGROUP => {{ {t}::validate_until(wire, pos, depth + 1, ::core::option::Option::Some({num}))?;{mark} }}"
            );
        } else if f.field_type.is_packable() {
            let packed_ty = packed_storage_ty(f);
            let unpacked = read_scalar_expr(f.field_type, "data", "pos");
            let packed_wire = wire_const(f.field_type);
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; <{packed_ty}>::validate_bytes(&data[s..e])?;{mark} }}"
            );
            let _ = writeln!(
                src,
                "                {packed_wire} => {{ let _ = {unpacked};{mark} }}"
            );
        } else {
            let unpacked = read_scalar_expr(f.field_type, "data", "pos");
            let w = wire_const(f.field_type);
            let _ = writeln!(
                src,
                "                {w} => {{ let _ = {unpacked};{mark} }}"
            );
        }
        return;
    }
    if f.field_type == FieldType::Message {
        if f.field_type == FieldType::Group || f.delimited {
            let t = scalar_type(f);
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_SGROUP => {{ {t}::validate_until(wire, pos, depth + 1, ::core::option::Option::Some({num}))?;{mark} }}"
            );
        } else {
            if borrowed_self {
                let _ = writeln!(
                    src,
                    "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; let mut ip = 0; __pbrs_validate_self(&data[s..e], &mut ip, depth + 1, ::core::option::Option::None)?;{mark} }}"
                );
            } else {
                let t = scalar_type(f);
                let _ = writeln!(
                    src,
                    "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; let mut ip = 0; wire.with_window(s, e, |wire| {t}::validate_inner(wire, &mut ip, depth + 1))?;{mark} }}"
                );
            }
        }
        return;
    }
    if f.field_type == FieldType::Group || f.delimited {
        let t = scalar_type(f);
        let _ = writeln!(
            src,
            "                {runtime}::rt::WIRE_SGROUP => {{ {t}::validate_until(wire, pos, depth + 1, ::core::option::Option::Some({num}))?;{mark} }}"
        );
        return;
    }
    if f.field_type == FieldType::String {
        let utf = if f.utf8_validate {
            runtime_path("::pbrs::rt::require_utf8(&data[s..e])?;")
        } else {
            Cow::Borrowed("")
        };
        let _ = writeln!(
            src,
            "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; {utf}{mark} }}"
        );
        return;
    }
    if f.field_type == FieldType::Bytes {
        let _ = writeln!(
            src,
            "                {runtime}::rt::WIRE_LEN => {{ {runtime}::rt::read_len_span(data, pos)?;{mark} }}"
        );
        return;
    }
    let expr = read_scalar_expr(f.field_type, "data", "pos");
    let w = wire_const(f.field_type);
    let _ = writeln!(src, "                {w} => {{ let _ = {expr};{mark} }}");
}

pub(crate) fn lazy_str_from_parse(f: &FieldDescriptor) -> Cow<'static, str> {
    if f.utf8_validate {
        runtime_path("::pbrs::rt::LazyStr::from_parse_span(wire, data, s, e)?")
    } else {
        runtime_path("::pbrs::rt::LazyStr::from_parse_span_unchecked(wire, data, s, e)")
    }
}

// A canonical tag for fields 1 through 15 fits in a single byte. Leave any
// other byte for the outer parser, which also handles noncanonical tags and
// reports malformed tags and group endings.
fn repeated_tag_run(num: u32, wire: &str, body: &str) -> String {
    let runtime = runtime_crate_path();
    if num <= 15 {
        format!(
            "while *pos < data.len() && data[*pos] == (({num} << 3) | {wire}) as u8 {{ *pos += 1; {body} }}"
        )
    } else {
        format!(
            "while *pos < data.len() {{ let save = *pos; match {runtime}::rt::decode_tag(data, pos) {{ ::core::result::Result::Ok((n2, w2)) if n2 == {num} && w2 == {wire} => {{ {body} }} ::core::result::Result::Ok(_) => {{ *pos = save; break; }} ::core::result::Result::Err(e) => return ::core::result::Result::Err(e), }} }}"
        )
    }
}

fn repeated_len_tag(num: u32) -> (String, usize) {
    let mut tag = Vec::new();
    crate::wire::encode_tag(&mut tag, num, crate::wire::WIRE_LEN);
    let pattern = tag.iter().map(u8::to_string).collect::<Vec<_>>().join(", ");
    (pattern, tag.len())
}

/// Look ahead through at most four children. The first three normally fit in
/// the initial vector with room for an append. If the run ends at four, bound
/// the hint so that unrelated payloads cannot dictate the reservation. Only
/// the merge loop consumes input, validates children and mutates their values.
fn emit_repeated_message_run(src: &mut String, num: u32, st: &str, merge: &str) {
    // Allow a second run up to twice the size, then an append and a merge.
    const SPLIT_ROOM: usize = 4 + 8 + 2;
    let runtime = runtime_crate_path();
    let (pattern, width) = repeated_len_tag(num);
    let _ = writeln!(
        src,
        "                {runtime}::rt::WIRE_LEN => {{
            let (s, e) = {runtime}::rt::read_len_span(data, pos)?;
            let rest = data.len().saturating_sub(e);
            let hint = if rest > 2 {{ 1 + rest / (e - s + 4) }} else {{ 1 }};
            if hint > 4 {{
                let mut look = &data[e..];
                let mut count = 1;
                while let [{pattern}, first, tail @ ..] = look {{
                    if count == 3 {{
                        let ends_here = if *first < 128 {{
                            tail.get(*first as usize..).is_some_and(|next| !next.starts_with(&[{pattern}]))
                        }} else {{
                            let mut end = {width};
                            {runtime}::rt::read_len_span(look, &mut end).is_ok() && !look[end..].starts_with(&[{pattern}])
                        }};
                        let capacity = if ends_here {{ hint.min({SPLIT_ROOM}) }} else {{ hint }};
                        {st}.reserve(capacity);
                        break;
                    }}
                    if *first >= 128 {{
                        let mut start = {width};
                        let ::core::result::Result::Ok((_, end)) = {runtime}::rt::read_len_span(look, &mut start) else {{ break; }};
                        look = &look[end..];
                    }} else if let ::core::option::Option::Some(next) = tail.get(*first as usize..) {{
                        look = next;
                    }} else {{ break; }}
                    count += 1;
                }}
            }}
            {merge}
            while let [{pattern}, first, tail @ ..] = &data[*pos..] {{
                *pos += {width};
                let (s, e) = if *first < 128 && (*first as usize) <= tail.len() {{
                    let s = *pos + 1;
                    *pos = s + *first as usize;
                    (s, *pos)
                }} else {{
                    {runtime}::rt::read_len_span(data, pos)?
                }};
                {merge}
            }}
        }}"
    );
}

/// Count complete, adjacent length-delimited items before reserving storage.
/// The cursor only skips payloads. It never validates strings or consumes input.
/// Stop at a different tag, a noncanonical tag or a truncated item and leave
/// the outer loop to decode it, preserving merge order and error reporting.
pub(crate) fn emit_repeated_len_run(src: &mut String, num: u32, st: &str, push: &str) {
    let runtime = runtime_crate_path();
    let (pattern, width) = repeated_len_tag(num);
    // Up to run_end the scan proved every tag and payload boundary. For
    // one-byte lengths the second pass can advance directly on the same
    // immutable input. Longer lengths go through the usual span reader.
    let _ = writeln!(
        src,
        "                {runtime}::rt::WIRE_LEN => {{
            let (mut s, mut e) = {runtime}::rt::read_len_span(data, pos)?;
            let mut rest = &data[e..];
            let mut count = 1;
            while let [{pattern}, first, tail @ ..] = rest {{
                if *first < 128 {{
                    let ::core::option::Option::Some(next) = tail.get(*first as usize..) else {{ break; }};
                    rest = next;
                }} else {{
                    let mut start = {width};
                    let ::core::result::Result::Ok(len) = {runtime}::rt::decode_varint(rest, &mut start) else {{ break; }};
                    if len > (rest.len() - start) as u64 {{ break; }}
                    rest = &rest[start + len as usize..];
                }}
                count += 1;
            }}
            let run_end = data.len() - rest.len();
            if count > 1 {{ {st}.reserve(count); }}
            loop {{
                {st}.push({push});
                if e == run_end {{ break; }}
                let first = data[e + {width}];
                if first < 128 {{
                    s = e + {header};
                    e = s + first as usize;
                    *pos = e;
                }} else {{
                    *pos = e + {width};
                    (s, e) = {runtime}::rt::read_len_span(data, pos)?;
                }}
            }}
        }}",
        header = width + 1,
    );
}

// Only reason about children with a known, local generated parser.
fn local_child<'a>(
    parent: &MessageDescriptor,
    field: &'a FieldDescriptor,
) -> Option<&'a MessageDescriptor> {
    field.message.as_deref().filter(|child| {
        field.field_type == FieldType::Message
            && !field.delimited
            && !field.is_map
            && field.extendee.is_none()
            && !child.file_name.is_empty()
            && child.file_name == parent.file_name
            && !child.is_map_entry
            && !child.message_set_wire_format
            && child.extension_ranges.is_empty()
            && !is_extern_type(&child.full_name)
    })
}

fn scalar_fields(message: &MessageDescriptor) -> bool {
    message
        .fields
        .values()
        .all(|f| f.cardinality != Cardinality::Repeated && f.field_type.is_packable())
}

fn child_input(
    parent: &MessageDescriptor,
    field: &FieldDescriptor,
    cold: ColdPlacement,
    pool: &DescriptorPool,
) -> Cow<'static, str> {
    let none = "::core::option::Option::None";
    let window = "wire.as_ref().map(|source| source.window(s, e))";
    if !matches!(field.field_type, FieldType::Message | FieldType::Group) {
        return none.into();
    }
    if bytes_child_shares_wire(field) {
        return window.into();
    }
    if !eager_message_field(field) {
        return none.into();
    }
    // Keep cold storage unchanged. Skipping its windows slowed slice forwarding.
    let Some(child) = local_child(parent, field).filter(|_| cold.stored_hot(field)) else {
        return window.into();
    };
    // Scalars and unknown fields only need the borrowed subslice.
    if scalar_fields(child) {
        return none.into();
    }
    // Child links on fields are shallow. Resolve one level in the pool
    // only for globally eager messages, never for a parent's boxed fields.
    if OWNED_MESSAGE_FIELDS.with(|owned| owned.get())
        && child
            .fields
            .values()
            .any(|f| f.field_type == FieldType::String)
        && pool.get_message(&child.full_name).is_some_and(|resolved| {
            resolved.fields.values().all(|f| {
                f.cardinality != Cardinality::Repeated
                    && (f.field_type.is_packable()
                        || f.field_type == FieldType::String
                        || local_child(child, f).is_some_and(scalar_fields))
            })
        })
    {
        // A string needs at least one tag byte and one length byte. In
        // smaller payloads even the longest possible string is copied inline.
        let limit = crate::lazy::LazyStr::INLINE + 2;
        let runtime = runtime_crate_path();
        return format!(
            "wire.as_ref().and_then(|source| {{
                #[inline(never)]
                fn child_window(w: &{runtime}::rt::Wire, s: usize, e: usize) -> ::core::option::Option<{runtime}::rt::Wire> {{
                    (e - s > {limit}).then(|| w.window(s, e))
                }}
                child_window(source, s, e)
            }})"
        )
        .into();
    }
    window.into()
}

pub(crate) fn emit_merge_arm(
    src: &mut String,
    desc: &MessageDescriptor,
    f: &FieldDescriptor,
    cold: ColdPlacement,
    pool: &DescriptorPool,
) {
    let boxed = runtime_path("::std::boxed::Box");

    let runtime = runtime_crate_path();
    let st = cold.store_mut(f);
    let num = f.number;
    let child_wire = child_input(desc, f, cold, pool);
    if f.is_map {
        let _ = writeln!(src, "                {runtime}::rt::WIRE_LEN => {{");
        let _ = writeln!(
            src,
            "                    if depth >= {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }}"
        );
        let _ = writeln!(
            src,
            "                    let (s, e) = {runtime}::rt::read_len_span(data, pos)?;"
        );
        let decode = format!(
            "decode_map_entry_{}_{}_{num}(data, wire, s, e, depth + 1)?",
            rust_ident(&desc.full_name).replace("r#", ""),
            field_id(f).replace("r#", "")
        );
        if map_value_field(f).is_some_and(|v| closed_enum_ty(v, pool).is_some()) {
            // An unknown value keeps the whole entry in the unknown fields.
            let _ = writeln!(
                src,
                "                    match {decode} {{ ::core::option::Option::Some((kk, vv)) => {st}.push_entry(kk, vv), ::core::option::Option::None => self.unknown.fields.push({runtime}::rt::UnknownField::LengthDelimited {{ number: {num}, value: data[s..e].to_vec() }}), }}"
            );
        } else {
            let _ = writeln!(src, "                    let (kk, vv) = {decode};");
            let _ = writeln!(src, "                    {st}.push_entry(kk, vv);");
        }
        let _ = writeln!(src, "                }}");
        return;
    }
    if f.cardinality == Cardinality::Repeated {
        if f.field_type == FieldType::String && f.utf8_validate && num < 16 {
            // The runtime can check adjacent strings in one pass when the
            // separating tags and lengths are single ASCII bytes.
            let tag = (num << 3) | crate::wire::WIRE_LEN;
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_LEN => {runtime}::rt::LazyStr::merge_run(&mut {st}, wire, data, pos, {tag})?,"
            );
        } else if f.field_type == FieldType::String {
            emit_repeated_len_run(src, num, &st, &lazy_str_from_parse(f));
        } else if f.field_type == FieldType::Bytes && !is_selected_bytes(f) && num < 16 {
            // One update of the parent's reference count covers the run.
            let tag = (num << 3) | crate::wire::WIRE_LEN;
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_LEN => {runtime}::rt::LazyBytes::merge_run(&mut {st}, wire, data, pos, {tag})?,"
            );
        } else if f.field_type == FieldType::Bytes {
            emit_repeated_len_run(
                src,
                num,
                &st,
                &if is_selected_bytes(f) {
                    runtime_path("::pbrs::rt::parse_proto_bytes(wire, data, s, e)")
                } else {
                    runtime_path("::pbrs::rt::LazyBytes::from_parse_span(wire, data, s, e)")
                },
            );
        } else if f.field_type == FieldType::Message || f.field_type == FieldType::Group {
            let t = scalar_type(f);
            let enforce = !field_needs_initialization(f);
            if f.field_type == FieldType::Group || f.delimited {
                let _ = writeln!(
                    src,
                    "                {runtime}::rt::WIRE_SGROUP => {{ let mut inner = {t}::default(); inner.merge_group(data, wire, pos, {num}, depth + 1)?; {st}.push(inner); }}"
                );
            } else {
                let merge = format!(
                    "let mut inner = {t}::default(); let mut ip = 0; let mut sw = {child_wire}; inner.merge_inner(&data[s..e], &mut sw, &mut ip, depth + 1, {enforce}, ::core::option::Option::None)?; {st}.push(inner);"
                );
                emit_repeated_message_run(src, num, &st, &merge);
            }
        } else if let Some(ty) = closed_enum_ty(f, pool) {
            emit_closed_enum_run(src, f, &ty, &st);
        } else if f.field_type.is_packable() {
            let unpacked = read_element_expr(f, "data", "pos");
            let packed_wire = wire_const(f.field_type);
            if f.packed {
                let fixed = is_memcpy_packed(f);
                let mut append = if fixed {
                    format!("{st}.append_fixed_span(wire.as_ref(), data, s, e)?;")
                } else {
                    format!("{st}.append_varint_run(wire, data, s, e)?;")
                };
                if cold.stored_cold(f) {
                    // Validate the length before skipping an empty run. Avoid
                    // creating the cold group just to append zero elements.
                    // Keep append_varint_run's offset checks on large inputs.
                    let guard = if fixed {
                        "s != e"
                    } else {
                        "s != e || data.len() > ::core::primitive::u32::MAX as usize"
                    };
                    append = format!("if {guard} {{ {append} }}");
                }
                let _ = writeln!(
                    src,
                    "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; {append} }}"
                );
            } else {
                let expr = read_element_expr(f, "p", "&mut i");
                let _ = writeln!(
                    src,
                    "                {runtime}::rt::WIRE_LEN => {{ let p = {runtime}::rt::read_len_bytes(data, pos)?; let mut i = 0; while i < p.len() {{ {st}.push({expr}); }} }}"
                );
            }
            let run = repeated_tag_run(num, &packed_wire, &format!("{st}.push({unpacked});"));
            let _ = writeln!(
                src,
                "                {packed_wire} => {{ {st}.push({unpacked}); let rest = data.len().saturating_sub(*pos); if rest > 2 {{ {st}.reserve(rest / 3); }} {run} }}"
            );
        } else {
            let unpacked = read_scalar_expr(f.field_type, "data", "pos");
            let w = wire_const(f.field_type);
            let _ = writeln!(src, "                {w} => {st}.push({unpacked}),");
        }
        return;
    }
    if f.field_type == FieldType::Message || f.field_type == FieldType::Group {
        let t = scalar_type(f);
        if f.field_type == FieldType::Group || f.delimited {
            let _ = writeln!(src, "                {runtime}::rt::WIRE_SGROUP => {{");
            emit_oneof_clear(src, desc, f, cold);
            let _ = writeln!(
                src,
                "                    match &mut {st} {{ ::core::option::Option::Some(existing) => existing.merge_group(data, wire, pos, {num}, depth + 1)?, ::core::option::Option::None => {{ let mut inner = {t}::default(); inner.merge_group(data, wire, pos, {num}, depth + 1)?; {st} = ::core::option::Option::Some({boxed}::new(inner)); }} }}"
            );
            let _ = writeln!(src, "                    }}");
        } else {
            let _ = writeln!(src, "                {runtime}::rt::WIRE_LEN => {{");
            emit_oneof_clear(src, desc, f, cold);
            let _ = writeln!(
                src,
                "                    let (s, e) = {runtime}::rt::read_len_span(data, pos)?;"
            );
            if is_lazy_msg(f) {
                if field_needs_initialization(f) {
                    let _ = writeln!(
                        src,
                        "                    if depth >= {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }} let child = {st}.get_or_insert(); let mut ip = 0; let mut sw = wire.as_ref().map(|source| source.window(s, e)); child.merge_inner(&data[s..e], &mut sw, &mut ip, depth + 1, false, ::core::option::Option::None)?;"
                    );
                } else {
                    let read_child = if let Some(leaf) = compact_child(desc, f, pool) {
                        format!(
                            "{st} = {runtime}::rt::LazyMsg::parse_child::<{leaf}>(wire, data, s..e, depth + 1, prevalidated, {t}::validate_inner, {t}::merge_bytes)?;"
                        )
                    } else {
                        format!(
                            "let child_wire = {runtime}::rt::Wire::child_window(wire, data, s, e);
                        if !prevalidated {{ {t}::validate_inner(&child_wire, &mut 0, depth + 1)?; }}
                        {st} = {runtime}::rt::LazyMsg::from_validated_wire(child_wire);"
                        )
                    };
                    let read_child = match checked_child_merge(f, pool) {
                        Some(merge) => format!(
                            "if prevalidated {{
                            {st} = {runtime}::rt::LazyMsg::read_child(wire, data, s..e, depth + 1, {t}::{merge})?;
                        }} else {{ {read_child} }}"
                        ),
                        None => read_child,
                    };
                    let _ = writeln!(
                        src,
                        "                    if {st}.is_some() {{
                        let mut ip = 0;
                        let mut sw = {child_wire};
                        {st}.get_or_insert().merge_inner(&data[s..e], &mut sw, &mut ip, depth + 1, true, ::core::option::Option::None)?;
                    }} else {{
                        if depth >= {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }}
                        {read_child}
                    }}"
                    );
                }
            } else {
                let enforce = !field_needs_initialization(f);
                let _ = writeln!(
                    src,
                    "                    match &mut {st} {{ ::core::option::Option::Some(existing) => {{ let mut ip = 0; let mut sw = {child_wire}; existing.merge_inner(&data[s..e], &mut sw, &mut ip, depth + 1, {enforce}, ::core::option::Option::None)?; }} ::core::option::Option::None => {{ let mut inner = {t}::default(); let mut ip = 0; let mut sw = {child_wire}; inner.merge_inner(&data[s..e], &mut sw, &mut ip, depth + 1, {enforce}, ::core::option::Option::None)?; {st} = ::core::option::Option::Some({boxed}::new(inner)); }} }}"
                );
            }
            let _ = writeln!(src, "                    }}");
        }
        return;
    }
    if f.field_type == FieldType::String {
        let parse = lazy_str_from_parse(f);
        let assign = if is_option(f) {
            format!("{st} = ::core::option::Option::Some({boxed}::new({parse}))")
        } else {
            format!("{st} = {parse}")
        };
        let _ = writeln!(src, "                {runtime}::rt::WIRE_LEN => {{");
        emit_oneof_clear(src, desc, f, cold);
        let _ = writeln!(
            src,
            "                    let (s, e) = {runtime}::rt::read_len_span(data, pos)?; {assign};"
        );
        let _ = writeln!(src, "                    }}");
        return;
    }
    if f.field_type == FieldType::Bytes {
        let parse = if is_selected_bytes(f) {
            "parse_proto_bytes"
        } else {
            "LazyBytes::from_parse_span"
        };
        let assign = if is_option(f) {
            format!(
                "{st} = ::core::option::Option::Some({boxed}::new({runtime}::rt::{parse}(wire, data, s, e)))"
            )
        } else {
            format!("{st} = {runtime}::rt::{parse}(wire, data, s, e)")
        };
        let _ = writeln!(src, "                {runtime}::rt::WIRE_LEN => {{");
        emit_oneof_clear(src, desc, f, cold);
        let _ = writeln!(
            src,
            "                    let (s, e) = {runtime}::rt::read_len_span(data, pos)?; {assign};"
        );
        let _ = writeln!(src, "                    }}");
        return;
    }
    if f.field_type == FieldType::Enum {
        if let Some(en) = f.enum_ty.as_ref().filter(|en| en.closed) {
            let known = en
                .values
                .keys()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" | ");
            let is_known = if known.is_empty() {
                "false".to_string()
            } else {
                format!("matches!(value as i32, {known})")
            };
            let assign = if is_option(f) {
                format!("{st} = ::core::option::Option::Some(value as i32)")
            } else {
                format!("{st} = value as i32")
            };
            let _ = writeln!(
                src,
                "                {runtime}::rt::WIRE_VARINT => {{ let value = {runtime}::rt::decode_varint(data, pos)?; if {is_known} {{"
            );
            emit_oneof_clear(src, desc, f, cold);
            let _ = writeln!(src, "                    {assign};");
            let _ = writeln!(
                src,
                "                }} else {{ self.unknown.fields.push({runtime}::rt::UnknownField::Varint {{ number: {num}, value }}); }} }}"
            );
            return;
        }
    }
    let expr = read_scalar_expr(f.field_type, "data", "pos");
    let w = wire_const(f.field_type);
    let assign = if is_option(f) && f.field_type == FieldType::Bool {
        format!("{st} = {runtime}::rt::OptBool::some({expr})")
    } else if is_option(f) {
        format!("{st} = ::core::option::Option::Some({expr})")
    } else {
        format!("{st} = {expr}")
    };
    let _ = writeln!(src, "                {w} => {{");
    emit_oneof_clear(src, desc, f, cold);
    let _ = writeln!(src, "                    {assign};");
    let _ = writeln!(src, "                    }}");
}

/// The Rust type of a closed enum. Map entries link enums only by name.
pub(crate) fn closed_enum_ty(f: &FieldDescriptor, pool: &DescriptorPool) -> Option<String> {
    if f.field_type != FieldType::Enum {
        return None;
    }
    let closed = match f.enum_ty.as_ref() {
        Some(en) => en.closed,
        None => pool.get_enum(f.type_name.as_deref()?)?.closed,
    };
    closed.then(|| enum_api_ty(f)).flatten()
}

fn read_element_expr(f: &FieldDescriptor, buf: &str, pos: &str) -> String {
    let value = read_scalar_expr(f.field_type, buf, pos);
    match enum_api_ty(f) {
        Some(ty) => format!("{ty}({value})"),
        None => value,
    }
}

/// Repeated closed enums keep known values and move each unknown one to the
/// unknown fields. A packed run without unknown values keeps the bulk path.
fn emit_closed_enum_run(src: &mut String, f: &FieldDescriptor, ty: &str, st: &str) {
    let runtime = runtime_crate_path();
    let num = f.number;
    let known = format!("<{ty} as {runtime}::Enum>::is_known");
    let element = format!(
        "if {known}(value as i32) {{ {st}.push({ty}(value as i32)); }} else {{ self.unknown.fields.push({runtime}::rt::UnknownField::Varint {{ number: {num}, value }}); }}"
    );
    let bulk = if f.packed {
        format!(
            "if {runtime}::rt::enum_run_is_known(&data[s..e], {known})? {{ if s != e {{ {st}.append_varint_run(wire, data, s, e)?; }} }} else "
        )
    } else {
        String::new()
    };
    let _ = writeln!(
        src,
        "                {runtime}::rt::WIRE_LEN => {{ let (s, e) = {runtime}::rt::read_len_span(data, pos)?; {bulk}{{ let run = &data[s..e]; let mut i = 0; while i < run.len() {{ let value = {runtime}::rt::decode_varint(run, &mut i)?; {element} }} }} }}"
    );
    let _ = writeln!(
        src,
        "                {runtime}::rt::WIRE_VARINT => {{ let value = {runtime}::rt::decode_varint(data, pos)?; {element} }}"
    );
}

// Scalar map values consume their wire eagerly. A parent frame is still needed
// when ordinary eager descendants may share it, even if this value does not.
// Keep the old policy outside an enclosing scalar-only/map-only schema.
fn scalar_map_value(field: &FieldDescriptor, pool: &DescriptorPool) -> bool {
    field
        .message
        .as_ref()
        .and_then(|entry| entry.field(2))
        .and_then(field_message_name)
        .and_then(|name| pool.get_message(name))
        .is_some_and(|value| {
            !value.message_set_wire_format
                && !is_extern_type(&value.full_name)
                && value.fields.values().all(|field| {
                    field.cardinality != Cardinality::Repeated
                        && !matches!(
                            field.field_type,
                            FieldType::String
                                | FieldType::Bytes
                                | FieldType::Message
                                | FieldType::Group
                        )
                })
        })
}

fn scalar_map_parent(desc: &MessageDescriptor, pool: &DescriptorPool) -> bool {
    !desc.message_set_wire_format
        && desc.fields.values().all(|field| {
            if field.is_map {
                scalar_map_value(field, pool)
            } else {
                field.cardinality != Cardinality::Repeated
                    && !matches!(
                        field.field_type,
                        FieldType::String
                            | FieldType::Bytes
                            | FieldType::Message
                            | FieldType::Group
                    )
            }
        })
}

pub(crate) fn emit_map_decoders(
    src: &mut String,
    desc: &MessageDescriptor,
    edition2024: bool,
    pool: &DescriptorPool,
) -> Result<(), CodegenError> {
    // emit_message already bound this descriptor's field names and storage selectors.
    let runtime = runtime_crate_path();
    let msg = rust_ident(&desc.full_name).replace("r#", "");
    let mut scalar_parent = None;
    for f in desc.fields.values() {
        if !f.is_map {
            continue;
        }
        let (key_utf8, val_utf8) = if edition2024 {
            f.message
                .as_ref()
                .and_then(|entry| entry.field(1).zip(entry.field(2)))
                .map(|(key, val)| (key.utf8_validate, val.utf8_validate))
                .ok_or_else(|| CodegenError::MalformedDescriptor {
                    detail: format!(
                        "Edition 2024 map {}.{} has no resolved key/value entry",
                        desc.full_name, f.name
                    ),
                    path: Some(PathBuf::from(&desc.file_name)),
                })?
        } else {
            (f.utf8_validate, f.utf8_validate)
        };
        let id = field_id(f).replace("r#", "");
        let num = f.number;
        let (k, v) = map_kv(f);
        let kty = map_key_ty(f);
        let vty = map_val_ty(f);
        let message_value = matches!(vty, FieldType::Message | FieldType::Group);
        let closed = map_value_field(f).and_then(|value| closed_enum_ty(value, pool));
        let entry = if closed.is_some() {
            format!("::core::option::Option<({k}, {v})>")
        } else {
            format!("({k}, {v})")
        };
        let _ = writeln!(
            src,
            "fn decode_map_entry_{msg}_{id}_{num}(parent_data: &[u8], wire: &mut ::core::option::Option<{runtime}::rt::Wire>, start: usize, end: usize, depth: u32) -> ::core::result::Result<{entry}, {runtime}::ParseError> {{"
        );
        let _ = writeln!(
            src,
            "    if depth > {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }}"
        );
        let _ = writeln!(
            src,
            "    let data = &parent_data[start..end]; let mut key = {k}::default();"
        );
        if message_value {
            // A present value has its own wire frame. Defer construction until
            // its guard passes; an omitted value still receives the old default.
            let _ = writeln!(
                src,
                "    let mut val: ::core::option::Option<{v}> = ::core::option::Option::None;"
            );
        } else {
            let _ = writeln!(src, "    let mut val = <{v}>::default();");
        }
        if closed.is_some() {
            let _ = writeln!(src, "    let mut known = true;");
        }
        let _ = writeln!(src, "    let mut pos = 0;");
        let _ = writeln!(
            src,
            "    while pos < data.len() {{ let (n, w) = {runtime}::rt::decode_tag(data, &mut pos)?; match (n, w) {{"
        );
        emit_map_scalar_decode(src, 1, "key", kty, key_utf8, false);
        if message_value {
            let enforce = !f
                .message
                .as_ref()
                .and_then(|entry| entry.field(2))
                .is_some_and(field_needs_initialization);
            let owned = OWNED_MESSAGE_FIELDS.with(|owned| owned.get());
            let elide_parent = owned
                && scalar_map_value(f, pool)
                && *scalar_parent.get_or_insert_with(|| scalar_map_parent(desc, pool));
            let child_wire = if owned && !elide_parent {
                runtime_path(
                    "::core::option::Option::Some(::pbrs::rt::Wire::ensure(wire, parent_data).window(start + s, start + e))",
                )
            } else if owned || bytes_child_shares_wire(f) {
                Cow::Borrowed("wire.as_ref().map(|source| source.window(start + s, start + e))")
            } else {
                Cow::Borrowed("::core::option::Option::None")
            };
            let _ = writeln!(
                src,
                "        (2, {runtime}::rt::WIRE_LEN) => {{ if depth >= {runtime}::RECURSION_LIMIT {{ return ::core::result::Result::Err({runtime}::ParseError::new(\"recursion limit exceeded\")); }} let (s, e) = {runtime}::rt::read_len_span(data, &mut pos)?; let mut ip = 0; let mut sw = {child_wire}; val.get_or_insert_with({v}::default).merge_inner(&data[s..e], &mut sw, &mut ip, depth + 1, {enforce}, ::core::option::Option::None)?; }},"
            );
        } else if let Some(ty) = &closed {
            // Reject the entry even if a later value in it is known.
            let _ = writeln!(
                src,
                "        (2, {runtime}::rt::WIRE_VARINT) => {{ let value = {runtime}::rt::decode_varint(data, &mut pos)? as i32; known &= <{ty} as {runtime}::Enum>::is_known(value); val = {ty}(value); }},"
            );
        } else if vty == FieldType::Enum {
            let _ = writeln!(
                src,
                "        (2, {runtime}::rt::WIRE_VARINT) => val = {v}({runtime}::rt::decode_varint(data, &mut pos)? as i32),"
            );
        } else {
            emit_map_scalar_decode(src, 2, "val", vty, val_utf8, is_selected_bytes(f));
        }
        let _ = writeln!(
            src,
            "        _ => {runtime}::rt::skip_field_with_number_and_depth(data, &mut pos, n, w, depth)?,"
        );
        let _ = writeln!(src, "    }} }}");
        if message_value {
            let _ = writeln!(
                src,
                "    ::core::result::Result::Ok((key, val.unwrap_or_default()))"
            );
        } else if closed.is_some() {
            let _ = writeln!(
                src,
                "    ::core::result::Result::Ok(known.then_some((key, val)))"
            );
        } else {
            let _ = writeln!(src, "    ::core::result::Result::Ok((key, val))");
        }
        let _ = writeln!(src, "}}");
    }
    Ok(())
}

pub(crate) fn emit_map_scalar_decode(
    src: &mut String,
    n: u32,
    var: &str,
    ty: FieldType,
    utf8: bool,
    shared_bytes: bool,
) {
    let runtime = runtime_crate_path();
    match ty {
        FieldType::String => {
            if utf8 {
                let _ = writeln!(
                    src,
                    "        ({n}, {runtime}::rt::WIRE_LEN) => {{ let (s, e) = {runtime}::rt::read_len_span(data, &mut pos)?; {runtime}::rt::require_utf8(&data[s..e])?; {var} = {runtime}::rt::LazyStr::from_map_parse_span(wire, parent_data, start + s, start + e); }},"
                );
            } else {
                let _ = writeln!(
                    src,
                    "        ({n}, {runtime}::rt::WIRE_LEN) => {{ let (s, e) = {runtime}::rt::read_len_span(data, &mut pos)?; {var} = {runtime}::rt::LazyStr::from_map_parse_span(wire, parent_data, start + s, start + e); }},"
                );
            }
        }
        FieldType::Bytes => {
            let parse = if shared_bytes {
                "parse_proto_bytes"
            } else {
                "LazyBytes::from_parse_span"
            };
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_LEN) => {{ let (s, e) = {runtime}::rt::read_len_span(data, &mut pos)?; {var} = {runtime}::rt::{parse}(wire, parent_data, start + s, start + e); }},"
            );
        }
        FieldType::Message | FieldType::Group => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_LEN) => {{ let (s, e) = {runtime}::rt::read_len_span(data, &mut pos)?; let mut ip = 0; let mut sw = ::core::option::Option::None; {var}.merge_inner(&data[s..e], &mut sw, &mut ip, depth, true, ::core::option::Option::None)?; }},"
            );
        }
        FieldType::Float => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_I32) => {var} = f32::from_bits({runtime}::rt::read_fixed32(data, &mut pos)?),"
            );
        }
        FieldType::Double => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_I64) => {var} = f64::from_bits({runtime}::rt::read_fixed64(data, &mut pos)?),"
            );
        }
        FieldType::Fixed32 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_I32) => {var} = {runtime}::rt::read_fixed32(data, &mut pos)?,"
            );
        }
        FieldType::Sfixed32 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_I32) => {var} = {runtime}::rt::read_fixed32(data, &mut pos)? as i32,"
            );
        }
        FieldType::Fixed64 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_I64) => {var} = {runtime}::rt::read_fixed64(data, &mut pos)?,"
            );
        }
        FieldType::Sfixed64 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_I64) => {var} = {runtime}::rt::read_fixed64(data, &mut pos)? as i64,"
            );
        }
        FieldType::Sint32 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_VARINT) => {var} = {runtime}::rt::decode_zigzag32({runtime}::rt::decode_varint(data, &mut pos)?),"
            );
        }
        FieldType::Sint64 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_VARINT) => {var} = {runtime}::rt::decode_zigzag64({runtime}::rt::decode_varint(data, &mut pos)?),"
            );
        }
        FieldType::Bool => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_VARINT) => {var} = {runtime}::rt::decode_varint(data, &mut pos)? != 0,"
            );
        }
        FieldType::Uint64 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_VARINT) => {var} = {runtime}::rt::decode_varint(data, &mut pos)?,"
            );
        }
        FieldType::Int64 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_VARINT) => {var} = {runtime}::rt::decode_varint(data, &mut pos)? as i64,"
            );
        }
        FieldType::Uint32 => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_VARINT) => {var} = {runtime}::rt::decode_varint(data, &mut pos)? as u32,"
            );
        }
        _ => {
            let _ = writeln!(
                src,
                "        ({n}, {runtime}::rt::WIRE_VARINT) => {var} = {runtime}::rt::decode_varint(data, &mut pos)? as i32,"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dynamic::Presence;

    fn child(number: u32, target: &str) -> FieldDescriptor {
        let mut field = FieldDescriptor::new(
            format!("child{number}"),
            number,
            FieldType::Message,
            Cardinality::Optional,
            Presence::Explicit,
        );
        field.type_name = Some(format!(".{target}"));
        field
    }

    #[test]
    fn self_validation_selects_only_safe_recursive_descriptors() {
        let _guard = CodegenStateGuard::new();
        let node = MessageDescriptor::builder("pkg.Node")
            .field(child(1, "pkg.Node"))
            .build();
        assert!(borrowed_self_validation(&node, false));
        assert!(!borrowed_self_validation(&node, true));
        let dotted = MessageDescriptor::builder(".pkg.Node")
            .field(child(1, "pkg.Node"))
            .build();
        assert!(borrowed_self_validation(&dotted, false));
        let mut repeated_child = child(1, "pkg.Node");
        repeated_child.cardinality = Cardinality::Repeated;
        let repeated = MessageDescriptor::builder("pkg.Node")
            .field(repeated_child)
            .build();
        assert!(borrowed_self_validation(&repeated, false));
        let mut oneof_child = child(1, "pkg.Node");
        oneof_child.oneof_index = Some(0);
        let oneof = MessageDescriptor::builder("pkg.Node")
            .field(oneof_child)
            .build();
        assert!(borrowed_self_validation(&oneof, false));
        let mixed = MessageDescriptor::builder("pkg.Node")
            .field(child(1, "pkg.Node"))
            .field(child(2, "pkg.Other"))
            .build();
        assert!(!borrowed_self_validation(&mixed, false));
        let required_scalar = FieldDescriptor::new(
            "id",
            2,
            FieldType::Int32,
            Cardinality::Required,
            Presence::Explicit,
        );
        let required = MessageDescriptor::builder("pkg.Node")
            .field(child(1, "pkg.Node"))
            .field(required_scalar)
            .build();
        assert!(!borrowed_self_validation(&required, false));
        let mut map = child(2, "pkg.Node");
        map.is_map = true;
        let mapped = MessageDescriptor::builder("pkg.Node")
            .field(child(1, "pkg.Node"))
            .field(map)
            .build();
        assert!(!borrowed_self_validation(&mapped, false));
        let mut delimited = child(2, "pkg.Node");
        delimited.delimited = true;
        let grouped = MessageDescriptor::builder("pkg.Node")
            .field(child(1, "pkg.Node"))
            .field(delimited)
            .build();
        assert!(!borrowed_self_validation(&grouped, false));
        let plain = MessageDescriptor::builder("pkg.Node").build();
        assert!(!borrowed_self_validation(&plain, false));
        let mut entry = node.clone();
        entry.is_map_entry = true;
        assert!(!borrowed_self_validation(&entry, false));
        OWNED_MESSAGE_FIELDS.with(|owned| owned.set(true));
        assert!(!borrowed_self_validation(&node, false));
        OWNED_MESSAGE_FIELDS.with(|owned| owned.set(false));
        EXTERN_PATHS.with(|paths| {
            paths
                .borrow_mut()
                .push((".pkg.Node".into(), "::external".into()))
        });
        assert!(!borrowed_self_validation(&node, false));
    }

    #[test]
    fn required_graph_follows_imported_types_cycles_and_map_values() {
        let mut pool = DescriptorPool::new();
        let mut imported = MessageDescriptor::builder("foreign.Required")
            .field(FieldDescriptor::new(
                "value",
                1,
                FieldType::Int32,
                Cardinality::Required,
                Presence::Explicit,
            ))
            .build();
        imported.file_name = "dependency.proto".into();
        pool.register_message(imported);
        pool.register_message(
            MessageDescriptor::builder("local.A")
                .field(child(1, "local.B"))
                .build(),
        );
        pool.register_message(
            MessageDescriptor::builder("local.B")
                .field(child(1, "local.A"))
                .field(child(2, "foreign.Required"))
                .build(),
        );
        let mut entry = MessageDescriptor::builder("local.Entry")
            .field(child(2, "foreign.Required"))
            .build();
        entry.is_map_entry = true;
        pool.register_message(entry);
        let mut map = child(1, "local.Entry");
        map.is_map = true;
        map.cardinality = Cardinality::Repeated;
        pool.register_message(
            MessageDescriptor::builder("local.MapParent")
                .field(map)
                .build(),
        );
        pool.register_message(
            MessageDescriptor::builder("free.A")
                .field(child(1, "free.B"))
                .build(),
        );
        pool.register_message(
            MessageDescriptor::builder("free.B")
                .field(child(1, "free.A"))
                .build(),
        );
        let names = pool.collect_names();
        assert_eq!(
            required_message_types(&pool, &names),
            [
                "foreign.Required",
                "local.A",
                "local.B",
                "local.Entry",
                "local.MapParent"
            ]
            .into_iter()
            .map(str::to_owned)
            .collect()
        );
    }

    #[test]
    fn required_free_recursive_graph_needs_no_initialization_walk() {
        let mut pool = DescriptorPool::new();
        pool.register_message(
            MessageDescriptor::builder("Self")
                .field(child(1, "Self"))
                .build(),
        );
        assert!(required_message_types(&pool, &pool.collect_names()).is_empty());
    }
}
