//! Merge one generated message into another field by field.

use super::*;
use crate::dynamic::{Cardinality, FieldDescriptor, FieldType, MessageDescriptor};

/// Hidden inherent method behind `MergeFrom` for generated messages.
pub(crate) const MERGE_MESSAGE: &str = "__pbrs_merge_message";

pub(crate) fn emit_merge(
    src: &mut String,
    desc: &MessageDescriptor,
    cold: ColdPlacement,
    size_cache: bool,
) {
    let _ = writeln!(src, "    #[doc(hidden)]");
    let _ = writeln!(src, "    pub fn {MERGE_MESSAGE}(&mut self, from: &Self) {{");
    if size_cache {
        let _ = writeln!(src, "        self.cached_size.dirty();");
    }
    for f in desc.fields.values().filter(|f| cold.stored_hot(f)) {
        emit_field_merge(src, desc, f, cold);
    }
    let mut cold_fields = desc
        .fields
        .values()
        .filter(|f| cold.stored_cold(f))
        .peekable();
    if cold_fields.peek().is_some() {
        let _ = writeln!(
            src,
            "        if let ::core::option::Option::Some(from) = from.cold.as_deref() {{"
        );
        for f in cold_fields {
            emit_field_merge(src, desc, f, cold);
        }
        let _ = writeln!(src, "        }}");
    }
    let _ = writeln!(
        src,
        "        self.unknown.fields.extend(from.unknown.fields.iter().cloned());"
    );
    let _ = writeln!(src, "    }}");
}

fn emit_field_merge(
    src: &mut String,
    desc: &MessageDescriptor,
    f: &FieldDescriptor,
    cold: ColdPlacement,
) {
    let runtime = runtime_crate_path();
    let id = field_id(f);
    let slot = cold.store_mut(f);
    let from = format!("from.{id}");
    let collection = f.is_map || f.cardinality == Cardinality::Repeated;
    let present = if collection {
        format!("!{from}.is_empty()")
    } else if is_option(f) {
        format!("{from}.is_some()")
    } else {
        encode::implicit_present(&from, f.field_type)
    };
    let _ = writeln!(src, "        if {present} {{");
    emit_oneof_clear(src, desc, f, cold);
    let message = matches!(f.field_type, FieldType::Message | FieldType::Group);
    let _ = if collection || is_lazy_msg(f) {
        writeln!(
            src,
            "        {runtime}::rt::MergeStorage::merge_storage(&mut {slot}, &{from});"
        )
    } else if message {
        writeln!(
            src,
            "        {runtime}::rt::merge_boxed(&mut {slot}, &{from});"
        )
    } else {
        writeln!(
            src,
            "        {slot} = ::core::clone::Clone::clone(&{from});"
        )
    };
    let _ = writeln!(src, "        }}");
}
