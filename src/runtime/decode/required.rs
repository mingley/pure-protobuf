//! Required fields are checked after all singular fragments have merged.
use super::{FieldKind, FieldType, MiniField, MsgData, ParseError, descend};

/// Validate the retained tree after merging singular fragments and replacing
/// oneof cases and map entries. Map-value frame checks also run while decoding.
/// The walk uses existing arena storage and allocates no temporary tree.
pub(super) fn check_initialized(data: &MsgData, depth: u32) -> Result<(), ParseError> {
    let data = data.resolved();
    // SAFETY: linked MiniTables outlive their arena messages and are immutable.
    let Some(table) = (unsafe { data.mt.0.as_ref() }) else {
        return Ok(());
    };
    if depth > crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    if let Some(checks) = table.checks() {
        for &index in checks {
            check_field(data, depth, index, &table.fields[index])?;
        }
        return Ok(());
    }
    for (index, field) in table.fields.iter().enumerate() {
        // Optional scalar fields cannot contain an uninitialized child.
        // Skip them before reading the message slot.
        let nested = matches!(field.ty, FieldType::Message | FieldType::Group);
        if !nested && !field.required {
            continue;
        }
        check_field(data, depth, index, field)?;
    }
    Ok(())
}

fn check_field(
    data: &MsgData,
    depth: u32,
    index: usize,
    field: &MiniField,
) -> Result<(), ParseError> {
    let nested = matches!(field.ty, FieldType::Message | FieldType::Group);
    if !data.has(index) {
        if field.required {
            return Err(ParseError::new("required"));
        }
        return Ok(());
    }
    if !nested {
        return Ok(());
    }
    match data.slots.get(index).copied().unwrap_or(FieldKind::Empty) {
        FieldKind::Msg(raw) => {
            // SAFETY: the arena keeps inline and overflow children at stable
            // addresses, including after fusion.
            if let Some(child) = unsafe { raw.as_ref() } {
                check_initialized(child, descend(depth)?)?;
            }
        }
        FieldKind::Repeated(raw) => {
            // SAFETY: the live arena owns this array and every message item.
            if let Some(array) = unsafe { raw.as_ref() } {
                for value in array.items.borrow().iter() {
                    if let FieldKind::Msg(raw) = *value {
                        if let Some(child) = unsafe { raw.as_ref() } {
                            check_initialized(child, descend(depth)?)?;
                        }
                    }
                }
            }
        }
        FieldKind::Map(raw) => {
            // SAFETY: this field's linked entry table and raw map remain
            // live throughout the read-only validation walk.
            if let Some(map) = unsafe { raw.as_ref() } {
                let value_field = unsafe { field.sub.0.as_ref() }
                    .and_then(|entry| entry.fields.iter().find(|field| field.number == 2));
                let Some(value_field) =
                    value_field.filter(|f| matches!(f.ty, FieldType::Message | FieldType::Group))
                else {
                    return Ok(());
                };
                for (_, value) in map.entries.read().iter() {
                    check_map_child(*value, value_field, descend(depth)?)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// A map entry consumes a wire level. Its absent child has no wire payload:
/// checking that child's direct required fields must not consume another level.
pub(super) fn check_map_child(
    value: FieldKind,
    field: &MiniField,
    entry_depth: u32,
) -> Result<(), ParseError> {
    match value {
        FieldKind::Msg(raw) => {
            // SAFETY: the owning arena keeps this parsed or default child alive.
            let Some(child) = (unsafe { raw.as_ref() }) else {
                return Ok(());
            };
            let child = child.resolved();
            if entry_depth < crate::RECURSION_LIMIT
                || child.slots.iter().any(FieldKind::is_present)
                || !child.unknown.fields.is_empty()
            {
                return check_initialized(child, descend(entry_depth)?);
            }
        }
        FieldKind::Empty => {}
        _ => return Ok(()),
    }
    // SAFETY: the linked child table outlives this parse.
    if unsafe { field.sub.0.as_ref() }.is_some_and(|table| table.fields.iter().any(|f| f.required))
    {
        return Err(ParseError::new("required"));
    }
    Ok(())
}
