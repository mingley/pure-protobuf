//! Select field representations from schema properties.

use super::{eager_message_field, field_id};
use crate::dynamic::{Cardinality, FieldDescriptor, FieldType, MessageDescriptor, Presence};

pub(crate) fn is_option(field: &FieldDescriptor) -> bool {
    !field.is_map
        && field.cardinality != Cardinality::Repeated
        && (field.field_type == FieldType::Message
            || field.field_type == FieldType::Group
            || field.presence == Presence::Explicit)
}

pub(crate) fn is_packed_scalar(f: &FieldDescriptor) -> bool {
    !f.is_map && f.cardinality == Cardinality::Repeated && f.packed && f.field_type.is_packable()
}

pub(crate) fn is_lazy_msg(f: &FieldDescriptor) -> bool {
    !f.is_map
        && f.cardinality != Cardinality::Repeated
        && f.field_type == FieldType::Message
        && !f.delimited
        && !eager_message_field(f)
}

pub(crate) fn is_wkt_msg(f: &FieldDescriptor) -> bool {
    let name = f
        .type_name
        .as_deref()
        .or_else(|| f.message.as_ref().map(|m| m.full_name.as_str()))
        .unwrap_or("")
        .trim_start_matches('.');
    name.starts_with("google.protobuf.")
}

pub(crate) fn is_memcpy_packed(f: &FieldDescriptor) -> bool {
    f.packed
        && matches!(
            f.field_type,
            FieldType::Fixed32
                | FieldType::Fixed64
                | FieldType::Sfixed32
                | FieldType::Sfixed64
                | FieldType::Float
                | FieldType::Double
        )
}

pub(crate) fn is_light_merge_field(f: &FieldDescriptor) -> bool {
    if f.is_map || f.cardinality == Cardinality::Repeated {
        return false;
    }
    !matches!(
        f.field_type,
        FieldType::String | FieldType::Bytes | FieldType::Message | FieldType::Group
    )
}

// Keep variable-length collections and packed fixed-width runs beside
// the parent. The latter can write their input bytes back without decoding.
fn is_cold_field(f: &FieldDescriptor) -> bool {
    if f.cardinality == Cardinality::Repeated {
        return !f.is_map && f.field_type.is_packable() && !is_memcpy_packed(f);
    }
    is_lazy_msg(f) && is_wkt_msg(f)
}

/// Compute the placement once. Every emitter uses the same decision
/// for the struct, its accessors, parsing and serialization.
#[derive(Clone, Copy)]
pub(crate) enum ColdPlacement {
    Inline,
    Sparse,
    Grouped,
}

impl ColdPlacement {
    pub(crate) fn for_message(desc: &MessageDescriptor) -> Self {
        let mut light = 0;
        let mut cold = 0;
        for field in desc.fields.values() {
            light += usize::from(is_light_merge_field(field));
            cold += usize::from(is_cold_field(field));
        }
        // Keep the common scalar-only case small on otherwise rich messages.
        if !desc.message_set_wire_format
            && (1..=4).contains(&light)
            && desc.fields.len() - light >= 3
        {
            Self::Sparse
        } else if cold >= 6 {
            Self::Grouped
        } else {
            Self::Inline
        }
    }

    pub(crate) fn uses_cold_storage(&self) -> bool {
        !matches!(self, Self::Inline)
    }

    pub(crate) fn stored_cold(&self, f: &FieldDescriptor) -> bool {
        match self {
            Self::Inline => false,
            Self::Sparse => !is_light_merge_field(f),
            Self::Grouped => is_cold_field(f),
        }
    }

    pub(crate) fn stored_hot(&self, f: &FieldDescriptor) -> bool {
        !self.stored_cold(f)
    }

    pub(crate) fn store_mut(&self, f: &FieldDescriptor) -> String {
        let id = field_id(f);
        if self.stored_cold(f) {
            format!("self.cold_mut().{id}")
        } else {
            format!("self.{id}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_placement_depends_only_on_schema_shape() {
        fn repeated(name: &str, number: u32, ty: FieldType) -> FieldDescriptor {
            let mut field =
                FieldDescriptor::new(name, number, ty, Cardinality::Repeated, Presence::Explicit);
            field.packed = ty.is_packable();
            field
        }

        let mut schema = MessageDescriptor::builder("example.Sample");
        for number in 1..=8 {
            schema = schema.field(repeated(&format!("stat{number}"), number, FieldType::Int32));
        }
        let desc = schema
            .field(repeated("packed_values", 9, FieldType::Fixed32))
            .field(repeated("timestamps", 10, FieldType::Fixed32))
            .field(repeated("repeated_nested_message", 11, FieldType::Message))
            .field(repeated("events", 12, FieldType::Message))
            .build();
        let layout = ColdPlacement::for_message(&desc);
        assert!(layout.uses_cold_storage());
        for (a, b) in [(9, 10), (11, 12)] {
            assert_eq!(
                layout.stored_cold(&desc.fields[&a]),
                layout.stored_cold(&desc.fields[&b])
            );
        }
    }
}
