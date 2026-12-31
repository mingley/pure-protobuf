#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use std::fmt::Debug;

pub type MiniTableEnumPtr = *const MiniTableEnum;

/// Known wire numbers of a closed enum, owned for the generated table's lifetime.
#[derive(Debug)]
pub struct MiniTableEnum {
    // Sorted unsigned bit patterns also represent negative i32 enum values.
    values: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct MiniTableEnumInitPtr(pub MiniTableEnumPtr);
unsafe impl Send for MiniTableEnumInitPtr {}
unsafe impl Sync for MiniTableEnumInitPtr {}

impl MiniTableEnumInitPtr {
    pub const fn dangling() -> Self {
        Self(std::ptr::null())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MiniTableInitPtr(pub MiniTablePtr);
unsafe impl Send for MiniTableInitPtr {}
unsafe impl Sync for MiniTableInitPtr {}

#[derive(Clone, Copy, Debug)]
pub struct MiniTablePtr(pub *const MiniTable);
unsafe impl Send for MiniTablePtr {}
unsafe impl Sync for MiniTablePtr {}

impl MiniTablePtr {
    pub const fn dangling() -> Self {
        Self(std::ptr::null())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FieldType {
    Double,
    Float,
    Int32,
    Int64,
    UInt32,
    UInt64,
    SInt32,
    SInt64,
    Fixed32,
    Fixed64,
    SFixed32,
    SFixed64,
    Bool,
    String,
    Bytes,
    Message,
    Group,
    Enum,
}

#[derive(Clone, Copy, Debug)]
pub struct MiniField {
    pub number: u32,
    pub ty: FieldType,
    pub repeated: bool,
    pub packed: bool,
    pub proto3_singular: bool,
    pub required: bool,
    pub is_map: bool,
    /// Linked message or group. In a mixed string table a verified string
    /// links immutable validation metadata. Use [`MiniTable::verifies_utf8`]
    /// for the effective policy. Callers never own a linked table via `sub`.
    pub sub: MiniTablePtr,
    /// None for open enums/non-enums; a linked, immutable table for closed enums.
    /// Some(null) is only the not-yet-linked descriptor-building state.
    pub closed_enum: Option<MiniTableEnumPtr>,
    pub oneof_group: u32,
}

impl MiniField {
    pub(crate) fn accepts_enum(&self, value: i32) -> bool {
        self.closed_enum.is_none_or(|table| {
            // SAFETY: generated linking installs an immutable enum table that
            // outlives the message MiniTable, just like a linked submessage.
            unsafe { table.as_ref() }
                .is_some_and(|table| table.values.binary_search(&(value as u32)).is_ok())
        })
    }
}

#[derive(Debug)]
pub struct MiniTable {
    pub fields: Vec<MiniField>,
    pub is_map: bool,
    /// True when every string requires verification. Mixed policies use
    /// per-field links instead. See [`Self::verifies_utf8`].
    pub enforce_utf8: bool,
    // Only installed for immutable tables decoded from trusted descriptors.
    plan: Option<DecodePlan>,
}

#[derive(Debug)]
struct DecodePlan {
    // Field numbers are sparse and may exceed 2^28. Bound the table by both
    // schema size and the width of the index. Zero denotes an absent field.
    slots: Box<[Slot]>,
    checks: Box<[usize]>,
    #[cfg(feature = "rust-out-extensions")]
    utf8_extensions: &'static [u32],
    required: usize,
}

// A small entry also carries the scalar operation. A missing field
// or a different wire kind reuses the normal parser, including unknowns.
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub(super) enum Kind {
    Invalid,
    Bool,
    I32,
    U32,
    Wide,
    Fixed32,
    Fixed64,
    Data,
    Text,
    Child,
    Group,
    Packed,
}

// One word, so that a loaded entry stays in a register. Copying a struct of
// small fields goes through memory in pieces, and reading it back waits for
// every pending store. Bits 0 to 7 hold the wire type and flags, 8 to 15
// the kind, 16 to 23 the type and 32 to 47 the field index plus one.
#[derive(Clone, Copy)]
pub(super) struct Slot(u64);

impl Debug for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot")
            .field("position", &self.position())
            .field("kind", &self.kind())
            .field("ty", &self.ty())
            .finish_non_exhaustive()
    }
}

impl Slot {
    const EMPTY: Self = Self::pack(0, 7, FieldType::Group, Kind::Invalid);
    const IMPLICIT: u8 = 8;
    const REPEATED: u8 = 16;
    const REQUIRED: u8 = 32;
    const SCALAR: u8 = 64;

    const fn pack(position: u16, flags: u8, ty: FieldType, kind: Kind) -> Self {
        Self(flags as u64 | (kind as u64) << 8 | (ty as u64) << 16 | (position as u64) << 32)
    }
    // The field index plus one. Zero marks an absent field.
    #[inline(always)]
    fn position(self) -> u16 {
        (self.0 >> 32) as u16
    }
    #[inline(always)]
    pub(super) fn kind(self) -> Kind {
        // SAFETY: `pack` stored a valid discriminant in this byte.
        unsafe { std::mem::transmute::<u8, Kind>((self.0 >> 8) as u8) }
    }

    fn new(i: usize, table: &MiniTable, f: &MiniField) -> Self {
        use FieldType::*;
        let (wire, kind) = if f.oneof_group != 0 || f.closed_enum.is_some() {
            (7, Kind::Invalid)
        } else if f.packed {
            (2, Kind::Packed)
        } else {
            match f.ty {
                Bool => (0, Kind::Bool),
                Int32 | Enum => (0, Kind::I32),
                UInt32 | SInt32 => (0, Kind::U32),
                Int64 | UInt64 | SInt64 => (0, Kind::Wide),
                Fixed32 | SFixed32 | Float => (5, Kind::Fixed32),
                Fixed64 | SFixed64 | Double => (1, Kind::Fixed64),
                String if table.verifies_utf8(f) => (2, Kind::Text),
                String | Bytes => (2, Kind::Data),
                Group => (3, Kind::Group),
                Message => (2, Kind::Child),
            }
        };
        let mut flags = wire;
        if f.proto3_singular {
            flags |= Self::IMPLICIT;
        }
        if f.required {
            flags |= Self::REQUIRED;
        }
        if f.repeated && !f.packed {
            flags |= Self::REPEATED;
        }
        if !f.repeated && matches!(wire, 0 | 1 | 5) && f.ty != Enum {
            flags |= Self::SCALAR;
        }
        Self::pack(u16::try_from(i + 1).unwrap_or_default(), flags, f.ty, kind)
    }
    #[inline(always)]
    pub(super) fn implicit(self) -> bool {
        self.0 & u64::from(Self::IMPLICIT) != 0
    }
    /// Whether a tag has the wire type of this entry. An absent field has
    /// wire type seven, which is invalid in a tag as well.
    #[inline(always)]
    pub(super) fn accepts(self, tag: u32) -> bool {
        (self.0 as u32 ^ tag) & 7 == 0
    }
    /// One if the field is required.
    #[inline(always)]
    pub(super) fn required_unit(self) -> usize {
        usize::from(self.0 & u64::from(Self::REQUIRED) != 0)
    }
    #[inline(always)]
    pub(super) fn ty(self) -> FieldType {
        // SAFETY: `pack` stored a valid discriminant in this byte.
        unsafe { std::mem::transmute::<u8, FieldType>((self.0 >> 16) as u8) }
    }
    #[inline(always)]
    pub(super) fn repeats(self) -> bool {
        self.0 & u64::from(Self::REPEATED) != 0
    }
    /// Whether one value needs no storage outside its message.
    #[inline(always)]
    pub(super) fn is_plain(self) -> bool {
        use Kind::*;
        !matches!(self.kind(), Invalid | Child | Group | Packed)
    }
    #[inline(always)]
    pub(super) fn index(self) -> usize {
        usize::from(self.position()) - 1
    }
}
impl MiniTable {
    /// A hand-built table that can verify frames like a generated one.
    #[cfg(test)]
    pub(super) fn planned(mut self) -> Self {
        self.plan = Some(DecodePlan::new(&self, &[]));
        self
    }

    // Field numbers use 29 bits. Keep verified numbers unchanged for older
    // bindings and sort unchecked declarations after them in the same slice.
    #[cfg(any(feature = "codegen", feature = "rust-out-extensions"))]
    pub(crate) const UNCHECKED_EXTENSION: u32 = 1 << 31;

    #[cfg(feature = "rust-out-extensions")]
    pub(super) fn has_extension_policy(&self, number: u32, verify: bool) -> bool {
        let key = if verify {
            number
        } else {
            number | Self::UNCHECKED_EXTENSION
        };
        self.plan
            .as_ref()
            .is_some_and(|plan| plan.utf8_extensions.binary_search(&key).is_ok())
    }

    #[inline(always)]
    pub(super) fn required_count(&self) -> Option<usize> {
        self.plan.as_ref().map(|p| p.required)
    }
    #[inline(always)]
    pub(super) fn slots(&self) -> Option<&[Slot]> {
        self.plan.as_ref().map(|plan| &*plan.slots)
    }
    #[inline(always)]
    pub(super) fn scalar_slot(&self, number: u32, wire: u32) -> Option<(usize, FieldType, bool)> {
        let slot = self.plan.as_ref()?.slots.get(number as usize)?;
        if slot.0 as u8 & (7 | Slot::SCALAR) != wire as u8 | Slot::SCALAR {
            return None;
        }
        Some((slot.index(), slot.ty(), slot.implicit()))
    }
    #[inline(always)]
    pub(super) fn check(&self, number: u32, wire: u32) -> Option<Slot> {
        let slot = if let Some(&slot) = self.plan.as_ref()?.slots.get(number as usize) {
            slot
        } else {
            let (i, f) = self.field_by_number(number)?;
            if i >= u16::MAX as usize {
                return None;
            }
            Slot::new(i, self, f)
        };
        if !slot.accepts(wire) || wire == 7 {
            return None;
        }
        Some(slot)
    }
}

impl DecodePlan {
    fn new(table: &MiniTable, _utf8_extensions: &'static [u32]) -> Self {
        let fields = &table.fields;
        let limit = fields.len().saturating_mul(8).min(u16::MAX as usize);
        let width = if fields.len() <= u16::MAX as usize {
            fields
                .iter()
                .map(|f| f.number as usize)
                .filter(|&n| n <= limit)
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        let mut slots = vec![Slot::EMPTY; width + 1];
        let mut checks = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            if f.number != 0 {
                if let Some(slot) = slots.get_mut(f.number as usize) {
                    if slot.position() == 0 {
                        *slot = Slot::new(i, table, f);
                    }
                }
            }
            if f.required || matches!(f.ty, FieldType::Message | FieldType::Group) {
                checks.push(i);
            }
        }
        Self {
            slots: slots.into_boxed_slice(),
            checks: checks.into_boxed_slice(),
            #[cfg(feature = "rust-out-extensions")]
            utf8_extensions: _utf8_extensions,
            required: fields.iter().filter(|f| f.required).count(),
        }
    }
}

// A real, immutable leaf table shared by verified strings in mixed tables.
// The link travels with the field even if a consumer moves the fields out
// of their original Box. No registry or per-table allocation is required.
static VERIFIED_STRING: MiniTablePtr = {
    // Bind the reference first so the empty Vec lives for 'static on Rust 1.85.
    const TABLE: &MiniTable = &MiniTable {
        fields: Vec::new(),
        is_map: false,
        enforce_utf8: true,
        plan: None,
    };
    MiniTablePtr(TABLE)
};

pub mod __unstable {
    pub struct DescriptorInfo {
        pub descriptor: &'static [u8],
        pub deps: &'static [&'static DescriptorInfo],
    }
}

const FROM92: [i8; 95] = [
    0, 1, -1, 2, 3, 4, 5, -1, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
    24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
    48, 49, 50, 51, 52, 53, 54, 55, 56, 57, -1, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70,
    71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91,
];

fn from92(ch: u8) -> i8 {
    if !(b' '..=b'~').contains(&ch) {
        return -1;
    }
    FROM92[(ch - b' ') as usize]
}

fn encoded_type(ty: i8) -> FieldType {
    match ty {
        0 => FieldType::Double,
        1 => FieldType::Float,
        2 => FieldType::Fixed32,
        3 => FieldType::Fixed64,
        4 => FieldType::SFixed32,
        5 => FieldType::SFixed64,
        6 => FieldType::Int32,
        7 => FieldType::UInt32,
        8 => FieldType::SInt32,
        9 => FieldType::Int64,
        10 => FieldType::UInt64,
        11 => FieldType::SInt64,
        12 => FieldType::Enum,
        13 => FieldType::Bool,
        14 => FieldType::Bytes,
        15 => FieldType::String,
        16 => FieldType::Group,
        17 => FieldType::Message,
        18 => FieldType::Enum,
        _ => FieldType::Int32,
    }
}

fn decode_base92_varint(s: &[u8], i: &mut usize, first: u8, min: u8, max: u8) -> u32 {
    let mut val = 0u32;
    let mut shift = 0u32;
    let bits = {
        let span = (from92(max) - from92(min)) as u32;
        32 - span.leading_zeros()
    };
    let mut ch = first;
    loop {
        let bits_val = (from92(ch) - from92(min)) as u32;
        val |= bits_val << shift;
        if *i >= s.len() || s[*i] < min || s[*i] > max {
            return val;
        }
        ch = s[*i];
        *i += 1;
        shift += bits;
        if shift >= 32 {
            return val;
        }
    }
}

pub unsafe fn build_mini_table(mini_descriptor: &'static str) -> MiniTablePtr {
    generated_table(mini_descriptor, &[])
}

/// Build a generated table with sorted extension policies. Verified entries
/// use plain field numbers. Unchecked entries have bit 31 set.
///
/// # Safety
/// The descriptor and tags must come from this generated message's schema.
/// Link the table before publishing it, as for `build_mini_table`.
#[doc(hidden)]
#[cfg(feature = "rust-out-extensions")]
// SAFETY: The generated call supplies a static, per-message list. The
// returned allocation follows the ordinary MiniTable linking contract.
pub unsafe fn build_mini_table_with_extensions(
    utf8_extensions: &'static [u32],
    mini_descriptor: &'static str,
) -> MiniTablePtr {
    generated_table(mini_descriptor, utf8_extensions)
}

fn generated_table(mini_descriptor: &str, utf8_extensions: &'static [u32]) -> MiniTablePtr {
    let mut mt = decode_mini_table(mini_descriptor.as_bytes());
    mt.plan = Some(DecodePlan::new(&mt, utf8_extensions));
    MiniTablePtr(Box::into_raw(Box::new(mt)))
}

/// Builds owned, immutable validation metadata for a generated closed enum.
///
/// # Safety
/// The descriptor must describe the generated enum. The returned allocation
/// must remain live while any linked MiniTable can be used; generated code
/// retains it permanently in a OnceLock, like message MiniTables.
pub unsafe fn build_enum_mini_table(mini_descriptor: &'static str) -> MiniTableEnumPtr {
    Box::into_raw(Box::new(
        decode_enum_mini_table(mini_descriptor.as_bytes())
            .expect("valid generated enum descriptor"),
    ))
}

fn decode_enum_mini_table(bytes: &[u8]) -> Result<MiniTableEnum, &'static str> {
    let mut values = Vec::new();
    if bytes.is_empty() {
        return Ok(MiniTableEnum { values });
    }
    if bytes[0] != b'!' {
        return Err("invalid enum mini descriptor version");
    }
    let mut i = 1;
    let mut base = 0u32;
    // Pinned upb mini_descriptor/build_enum.c uses five-value masks and
    // base92 skips. Arithmetic wraps at u32::MAX for negative enum numbers.
    while i < bytes.len() {
        let ch = bytes[i];
        i += 1;
        if ch <= b'A' && from92(ch) >= 0 {
            let mask = from92(ch) as u32;
            for bit in 0..5 {
                if mask & (1 << bit) != 0 {
                    values.push(base);
                }
                base = base.wrapping_add(1);
            }
        } else if (b'_'..=b'~').contains(&ch) {
            base = base.wrapping_add(decode_base92_varint(bytes, &mut i, ch, b'_', b'~'));
        } else {
            return Err("invalid enum mini descriptor character");
        }
    }
    values.sort_unstable();
    values.dedup();
    Ok(MiniTableEnum { values })
}

/// Links freshly built tables before generated code publishes them for use.
///
/// # Safety
/// `mini_table` must be exclusively accessible for linking. All supplied
/// pointers must come from the corresponding table builder, remain immutable
/// after linking, and outlive every message using the linked table. Subtables
/// must be in the generator's field order, with enums only for closed fields.
pub unsafe fn link_mini_table(
    mini_table: MiniTablePtr,
    submessages: &[MiniTablePtr],
    subenums: &[MiniTableEnumPtr],
) {
    if mini_table.0.is_null() {
        return;
    }
    let mt = unsafe { &mut *mini_table.0.cast_mut() };
    let mut si = 0usize;
    let mut ei = 0usize;
    for f in &mut mt.fields {
        if f.closed_enum.is_some() {
            f.closed_enum = Some(subenums[ei]);
            ei += 1;
        }
        if (f.ty == FieldType::Message || f.ty == FieldType::Group || f.is_map)
            && si < submessages.len()
        {
            f.sub = submessages[si];
            si += 1;
        }
    }
    for f in &mut mt.fields {
        if f.ty != FieldType::String && !f.sub.0.is_null() {
            if let Some(sub) = unsafe { f.sub.0.as_ref() } {
                if sub.is_map {
                    f.is_map = true;
                }
            }
        }
    }
}

fn decode_mini_table(bytes: &[u8]) -> MiniTable {
    if bytes.is_empty() {
        return MiniTable {
            fields: Vec::new(),
            is_map: false,
            enforce_utf8: false,
            plan: None,
        };
    }
    let mut i = 0usize;
    let ver = bytes[i];
    i += 1;
    let is_map = ver == b'%';
    let mut fields = Vec::new();
    let mut last_num = 0u32;
    let mut enforce_utf8 = false;
    let mut default_is_packed = false;
    let mut string_fields = 0usize;
    let mut verified_strings = 0usize;
    while i < bytes.len() {
        let ch = bytes[i];
        i += 1;
        if ch <= b'I' {
            last_num += 1;
            let mut tyv = from92(ch);
            let mut repeated = false;
            if tyv >= 20 {
                tyv -= 20;
                repeated = true;
            }
            let ty = encoded_type(tyv);
            string_fields += usize::from(ty == FieldType::String);
            let packable = !matches!(
                ty,
                FieldType::String | FieldType::Bytes | FieldType::Message | FieldType::Group
            );
            fields.push(MiniField {
                number: last_num,
                ty,
                repeated,
                packed: default_is_packed && repeated && packable,
                proto3_singular: false,
                required: false,
                is_map: false,
                sub: MiniTablePtr::dangling(),
                closed_enum: (tyv == 18).then_some(std::ptr::null()),
                oneof_group: 0,
            });
        } else if (b'L'..=b'[').contains(&ch) {
            let modv = decode_base92_varint(bytes, &mut i, ch, b'L', b'[');
            if let Some(f) = fields.last_mut() {
                if modv & 1 != 0 {
                    f.packed = !f.packed;
                }
                if modv & 2 != 0 {
                    f.required = true;
                }
                f.proto3_singular |= modv & 4 != 0;
                if f.ty == FieldType::String && modv & 8 != 0 {
                    // upb 35.1 permits this modifier only to enable
                    // verification when the message default is off.
                    f.sub = VERIFIED_STRING;
                    verified_strings += 1;
                }
            } else {
                enforce_utf8 |= modv & 1 != 0;
                default_is_packed |= modv & 2 != 0;
            }
        } else if (b'_'..=b'~').contains(&ch) {
            // Before the oneof section, '~' is the high digit of a field-number skip.
            let skip = decode_base92_varint(bytes, &mut i, ch, b'_', b'~');
            last_num = last_num.saturating_add(skip).saturating_sub(1);
        } else if ch == b'^' {
            let mut group = 1u32;
            while i < bytes.len() {
                let och = bytes[i];
                i += 1;
                if och == b'~' {
                    group += 1;
                    continue;
                }
                if och == b'|' {
                    continue;
                }
                let num = decode_base92_varint(bytes, &mut i, och, b' ', b'b');
                if let Some(f) = fields.iter_mut().find(|f| f.number == num) {
                    f.oneof_group = group;
                }
            }
            break;
        }
    }
    if is_map {
        for f in &mut fields {
            f.is_map = false;
        }
    }
    // Preserve the existing uniform representation, including null string
    // links, when protoc spells out VERIFY on every string individually.
    if verified_strings != 0 && verified_strings == string_fields {
        enforce_utf8 = true;
        for f in &mut fields {
            if f.ty == FieldType::String {
                f.sub = MiniTablePtr::dangling();
            }
        }
    }
    MiniTable {
        plan: None,
        fields,
        is_map,
        enforce_utf8,
    }
}

impl MiniTable {
    /// Construct a hand-built table. The fields may change before publishing.
    pub const fn new(fields: Vec<MiniField>, is_map: bool, enforce_utf8: bool) -> Self {
        Self {
            fields,
            is_map,
            enforce_utf8,
            plan: None,
        }
    }

    #[inline]
    pub(super) fn checks(&self) -> Option<&[usize]> {
        self.plan.as_ref().map(|p| &*p.checks)
    }

    /// Whether parsing this field in this table requires valid UTF-8.
    pub fn verifies_utf8(&self, field: &MiniField) -> bool {
        // Only recognize the builder's own immutable link. A hand-built
        // string's unrelated sub pointer must never be dereferenced.
        field.ty == FieldType::String && (self.enforce_utf8 || field.sub.0 == VERIFIED_STRING.0)
    }

    /// Fields before the cursor have consecutive numbers starting at one.
    /// A lookup in that prefix is the first match even for hand-built tables
    /// with duplicate numbers. Only the remaining suffix needs a linear search.
    ///
    /// `decode_tag` supplies numbers in `1..=MAX_FIELD_NUMBER`. The cursor
    /// starts at zero and only advances inside the table. An advancing lookup
    /// stops when it reaches the requested number. Thus the cursor fits in
    /// u32, and `number - 1` fits in usize inside the established prefix.
    #[inline]
    pub(crate) fn field_for_decode(
        &self,
        number: u32,
        dense_prefix: &mut usize,
    ) -> Option<(usize, &MiniField)> {
        if let Some(plan) = &self.plan {
            if let Some(&slot) = plan.slots.get(number as usize) {
                let i = slot.position().checked_sub(1)? as usize;
                return Some((i, &self.fields[i]));
            }
            return self.field_by_number(number);
        }
        if number <= *dense_prefix as u32 {
            let index = (number - 1) as usize;
            return self.fields.get(index).map(|field| (index, field));
        }
        let mut suffix = &self.fields[*dense_prefix..];
        // A field number beyond a dense table can only exist in the sparse
        // suffix. Preserve the regular search cost for that case.
        if usize::try_from(number).is_ok_and(|n| n <= self.fields.len()) {
            while let Some((field, rest)) = suffix.split_first() {
                let next = *dense_prefix;
                if field.number != next as u32 + 1 {
                    break;
                }
                *dense_prefix += 1;
                if field.number == number {
                    return Some((next, field));
                }
                suffix = rest;
            }
        }
        suffix.iter().enumerate().find_map(|(offset, field)| {
            (field.number == number).then_some((*dense_prefix + offset, field))
        })
    }

    pub(crate) fn field_by_number(&self, n: u32) -> Option<(usize, &MiniField)> {
        self.fields.iter().enumerate().find(|(_, f)| f.number == n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "rust-out-extensions")]
    #[test]
    fn legacy_extension_lists_leave_unmentioned_numbers_available() {
        const MAX: u32 = crate::wire::MAX_FIELD_NUMBER;
        let mut table = decode_mini_table(b"$P");
        table.plan = Some(DecodePlan::new(&table, &[101, MAX]));
        assert!(table.has_extension_policy(101, true));
        assert!(table.has_extension_policy(MAX, true));
        assert!(!table.has_extension_policy(102, true));
        assert!(!table.has_extension_policy(102, false));

        let mixed = &[101, MAX | MiniTable::UNCHECKED_EXTENSION];
        table.plan = Some(DecodePlan::new(&table, mixed));
        assert!(table.has_extension_policy(101, true));
        assert!(table.has_extension_policy(MAX, false));
        assert!(!table.has_extension_policy(MAX, true));
    }

    #[test]
    fn dense_decode_cursor_preserves_the_first_matching_field() {
        const NUMBERS: [u32; 6] = [1, 2, 3, 4, 17, u32::MAX];
        let mut table = decode_mini_table(b"$((((");
        assert_eq!(table.fields.len(), 4);
        for mut pattern in 0..NUMBERS.len().pow(4) {
            for field in &mut table.fields {
                field.number = NUMBERS[pattern % NUMBERS.len()];
                pattern /= NUMBERS.len();
            }
            let full_prefix = table
                .fields
                .iter()
                .enumerate()
                .take_while(|(index, field)| field.number == *index as u32 + 1)
                .count();
            for initial in 0..=full_prefix {
                for number in [1, 2, 3, 4, 5, 17, crate::wire::MAX_FIELD_NUMBER] {
                    let mut prefix = initial;
                    let found = table.field_for_decode(number, &mut prefix).map(|(i, _)| i);
                    let expected = table.fields.iter().position(|field| field.number == number);
                    assert_eq!(found, expected);
                    assert!((initial..=full_prefix).contains(&prefix));
                }
            }
        }
    }

    #[test]
    fn generated_sparse_field_skips_and_oneof_separators_share_a_digit() {
        // protoc 35.1, proto2: skips of 30, 31, 32, 63 and 1023, the
        // highest legal tag, and two oneofs separated after '^'.
        let table = decode_mini_table(b"$(}(~(_`(~`(~~((~((~(bx}~~n(^?4|_4~`4|>5");
        let numbers: Vec<_> = table.fields.iter().map(|field| field.number).collect();
        assert_eq!(
            numbers,
            [
                1,
                31,
                62,
                94,
                157,
                1180,
                1181,
                1212,
                1213,
                1244,
                536_870_911
            ]
        );
        let groups: Vec<_> = table.fields.iter().map(|field| field.oneof_group).collect();
        assert_eq!(groups, [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 0]);

        let original = decode_mini_table(b"$(N~`(~|b(");
        assert_eq!(
            original.fields.iter().map(|f| f.number).collect::<Vec<_>>(),
            [1, 64, 4095]
        );
    }

    #[test]
    fn string_policy_moves_with_the_field_without_changing_uniform_tables() {
        let uniform = decode_mini_table(b"$1TET0");
        assert!(uniform.enforce_utf8);
        assert!(uniform.fields.iter().all(|f| f.sub.0.is_null()));
        assert!(!uniform.verifies_utf8(&uniform.fields[2])); // bytes

        let mut mixed = decode_mini_table(b"$1TE");
        assert!(!mixed.enforce_utf8);
        assert!(mixed.fields.iter().all(|f| f.ty == FieldType::String));
        let verified = mixed.fields[0];
        mixed.fields[0] = MiniField {
            sub: MiniTablePtr(&uniform),
            ..verified
        };
        assert!(!mixed.verifies_utf8(&mixed.fields[0]));
        assert!(!mixed.verifies_utf8(&mixed.fields[1]));
        assert!(mixed.verifies_utf8(&verified));
    }

    #[test]
    fn address_mini_table_one_string() {
        let mt = decode_mini_table(b"$M1P");
        assert_eq!(mt.fields.len(), 1);
        assert_eq!(mt.fields[0].number, 1);
        assert_eq!(mt.fields[0].ty, FieldType::String);
    }

    #[test]
    fn closed_enum_descriptor_masks_skips_and_negative_values() {
        // Exact strings emitted by the pinned generator for NestedEnum and
        // TestSparseEnum in rust/test/unittest.proto.
        assert_eq!(
            decode_enum_mini_table(b"!0y~~~~~b!").unwrap().values,
            [1, 2, 3, u32::MAX]
        );
        let mut expected = [123i32, 62374, 12589234, -15, -53452, 0, 2].map(|number| number as u32);
        expected.sort_unstable();
        assert_eq!(
            decode_enum_mini_table(b"!&ub!ex{`!fgh}j!|rd}r~b!wds`!")
                .unwrap()
                .values,
            expected
        );
        assert!(decode_enum_mini_table(b"$E0").is_err());
        assert!(decode_enum_mini_table(b"!J").is_err());
    }

    #[test]
    fn mini_descriptor_distinguishes_open_and_closed_enums() {
        let table = decode_mini_table(b"$4.4");
        assert_eq!(table.fields.len(), 3);
        assert!(table.fields[0].closed_enum.is_some());
        assert!(table.fields[1].closed_enum.is_none());
        assert!(table.fields[2].closed_enum.is_some());
    }
}
