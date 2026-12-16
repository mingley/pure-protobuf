// Source-level API and lifetime controls for an external Rust consumer.
use protobuf::runtime::{FieldType, MiniField, MiniTable, MiniTablePtr};
use std::mem::{align_of, size_of};

fn manual_string(number: u32, repeated: bool) -> MiniField {
    MiniField {
        number,
        ty: FieldType::String,
        repeated,
        packed: false,
        proto3_singular: false,
        required: false,
        is_map: false,
        sub: MiniTablePtr::dangling(),
        closed_enum: None,
        oneof_group: 0,
    }
}

// Adding an alternative enum discriminant also breaks existing exhaustive code.
fn wire(ty: FieldType) -> u8 {
    use FieldType::*;
    match ty {
        Double | Fixed64 | SFixed64 => 1,
        Float | Fixed32 | SFixed32 => 5,
        Int32 | Int64 | UInt32 | UInt64 | SInt32 | SInt64 | Bool | Enum => 0,
        String | Bytes | Message => 2,
        Group => 3,
    }
}

fn main() {
    // The hidden path used by protoc and the public path accept the same type.
    let builders: [unsafe fn(&'static str) -> MiniTablePtr; 2] = [
        protobuf::__internal::runtime::build_mini_table,
        protobuf::runtime::build_mini_table,
    ];
    for build in builders {
        // These tables are unshared and unlinked. Take ownership of their
        // individual Box allocations as in the runtime's own tests.
        let (mut first, other) = unsafe {
            let MiniTablePtr(first) = build("$1TE");
            let MiniTablePtr(other) = build("$1ET");
            (
                Box::from_raw(first.cast_mut()),
                Box::from_raw(other.cast_mut()),
            )
        };
        assert_eq!(
            first
                .fields
                .iter()
                .map(|f| first.verifies_utf8(f))
                .collect::<Vec<_>>(),
            [true, false]
        );
        assert_eq!(
            other
                .fields
                .iter()
                .map(|f| other.verifies_utf8(f))
                .collect::<Vec<_>>(),
            [false, true]
        );
        let original = first.fields[0];
        let mt_address = std::ptr::from_ref(&*first);
        let field_address = first.fields.as_ptr();
        let MiniTable {
            mut fields,
            is_map,
            enforce_utf8,
        } = std::mem::replace(
            &mut *first,
            MiniTable {
                fields: vec![],
                is_map: false,
                enforce_utf8: false,
            },
        );
        fields[0] = manual_string(1, false);
        fields[1] = manual_string(2, true);
        *first = MiniTable {
            fields,
            is_map,
            enforce_utf8,
        };
        assert_eq!(std::ptr::from_ref(&*first), mt_address);
        assert_eq!(first.fields.as_ptr(), field_address);
        assert!(first.fields.iter().all(|f| wire(f.ty) == 2));
        assert!(first.fields.iter().all(|f| !first.verifies_utf8(f)));
        assert!(first.verifies_utf8(&original));
        assert_eq!(
            other
                .fields
                .iter()
                .map(|f| other.verifies_utf8(f))
                .collect::<Vec<_>>(),
            [false, true]
        );
        // Drop before allocating anything else. The program does not depend on
        // an allocator ever recycling the same address.
    }
    println!(
        "literal, exhaustive match, ownership, moved fields and same-address replacement: pass"
    );
    println!(
        "MiniField {}/{} MiniTable {}/{} MiniTablePtr {}/{}",
        size_of::<MiniField>(),
        align_of::<MiniField>(),
        size_of::<MiniTable>(),
        align_of::<MiniTable>(),
        size_of::<MiniTablePtr>(),
        align_of::<MiniTablePtr>()
    );
}
