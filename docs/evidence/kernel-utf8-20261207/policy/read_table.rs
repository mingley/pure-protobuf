//! Inspect the existing public table-wide flag for trusted generated descriptors.
use protobuf::runtime::{build_mini_table, FieldType, MiniTable, MiniTablePtr};
use std::io::{self, BufRead};

fn owned_table(descriptor: &'static str) -> Box<MiniTable> {
    // SAFETY: protoc produced the descriptor. This probe owns its fresh
    // unlinked table. Tuple construction and destructuring also work for
    // callers passing ordinary, manually constructed MiniTables.
    let MiniTablePtr(raw) = unsafe { build_mini_table(descriptor) };
    unsafe { Box::from_raw(raw.cast_mut()) }
}

fn check_mixed_policy_collision() {
    // These two strings occur in the 36 protoc-generated policy fixtures.
    // Their C decoders enforce opposite fields. All scalar field data,
    // including null subtable/enum links, are visible in derived Debug.
    let first = owned_table("$1TE");
    let second = owned_table("$1ET");
    assert_eq!(format!("{first:?}"), format!("{second:?}"));
    assert!(!first.enforce_utf8);
    assert_eq!(first.fields.len(), 2);
    assert_eq!(first.fields[0].ty, FieldType::String);
    assert_eq!(first.fields[1].ty, FieldType::String);
    assert!(!first.fields[0].repeated && first.fields[1].repeated);
}

fn main() {
    check_mixed_policy_collision();
    for line in io::stdin().lock().lines() {
        let descriptor = Box::leak(line.expect("read descriptor").into_boxed_str());
        let table = owned_table(descriptor);
        let policy = if table.enforce_utf8 { "VERIFY" } else { "NONE" };
        println!("{policy}");
    }
}
