//! Tables that are built while the program runs.
//!
//! [`TableSet::new`] takes a neutral description of some message types and lays
//! out their memory. Reflection and tests use it. The tables equal those of
//! generated code in form, but not in the order of fields in memory.
use super::encode::by_table;
use super::node::{List, Node};
use super::table::{
    Entry, EnumValues, Field, Kind, Layout, Table, choose_hash, fill_second, presence_words,
};
use std::ptr::NonNull;

/// The type of a field, as in a `.proto` file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Double,
    Float,
    Int64,
    Uint64,
    Int32,
    Fixed64,
    Fixed32,
    Bool,
    /// Checked to be UTF-8.
    String,
    /// Bytes, and strings that are not checked.
    Bytes,
    Uint32,
    /// Any value is kept. For a closed enum set [`FieldSpec::values`].
    Enum,
    Sfixed32,
    Sfixed64,
    Sint32,
    Sint64,
    /// A message with a length. The number is its place in the set.
    Message(usize),
    /// A message between group tags.
    Group(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    /// Has presence.
    Optional,
    /// Has no presence: zero is not written.
    Implicit,
    Required,
    Repeated,
    Packed,
    /// Repeated messages with a key (1) and a value (2).
    Map,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldSpec {
    pub number: u32,
    pub ty: Type,
    pub label: Label,
    /// Fields of a message with the same number here exclude each other.
    pub oneof: Option<u32>,
    /// The values of a closed enum.
    pub values: Option<Vec<i32>>,
}
impl FieldSpec {
    pub fn new(number: u32, ty: Type, label: Label) -> Self {
        FieldSpec {
            number,
            ty,
            label,
            oneof: None,
            values: None,
        }
    }
    pub fn oneof(mut self, oneof: u32) -> Self {
        self.oneof = Some(oneof);
        self
    }
    pub fn values(mut self, values: Vec<i32>) -> Self {
        self.values = Some(values);
        self
    }
}
/// The fields of one message type, in any order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageSpec {
    pub fields: Vec<FieldSpec>,
}

/// Why a description makes no sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecError {
    /// A number is out of range or used twice.
    Number(u32),
    /// The type, label or oneof of this field do not go together, or it refers
    /// to a message that does not exist.
    Field(u32),
    /// A message has too many fields.
    Size,
}

/// Tables that refer to each other, freed together.
pub struct TableSet {
    tables: NonNull<Table>,
    len: usize,
    /// What the tables point to.
    fields: Vec<NonNull<[Field]>>,
    seconds: Vec<NonNull<[Entry]>>,
    masks: Vec<NonNull<[(u16, u64)]>>,
    required: Vec<NonNull<[u64]>>,
    values: Vec<NonNull<EnumValues>>,
    lists: Vec<NonNull<[i32]>>,
}
// SAFETY: shared tables are only read, apart from the atomic hints.
unsafe impl Send for TableSet {}
// SAFETY: as above.
unsafe impl Sync for TableSet {}

/// A slice that lives until `free_all`.
fn keep<T>(all: &mut Vec<NonNull<[T]>>, items: Vec<T>) -> &'static [T] {
    let p = NonNull::from(Box::leak(items.into_boxed_slice()));
    all.push(p);
    // SAFETY: only the set frees it, after the tables.
    unsafe { p.as_ref() }
}
fn free_all<T: ?Sized>(all: &mut Vec<NonNull<T>>) {
    for p in all.drain(..) {
        // SAFETY: each came from a leaked box and is freed once.
        drop(unsafe { Box::from_raw(p.as_ptr()) });
    }
}
impl Drop for TableSet {
    fn drop(&mut self) {
        let tables = std::ptr::slice_from_raw_parts_mut(self.tables.as_ptr(), self.len);
        // SAFETY: `new` leaked this box.
        drop(unsafe { Box::from_raw(tables) });
        free_all(&mut self.fields);
        free_all(&mut self.seconds);
        free_all(&mut self.masks);
        free_all(&mut self.required);
        free_all(&mut self.values);
        free_all(&mut self.lists);
    }
}

fn kind_of(spec: &FieldSpec) -> (Kind, u16) {
    match spec.ty {
        Type::Double | Type::Fixed64 | Type::Sfixed64 => (Kind::F64, 0),
        Type::Float | Type::Fixed32 | Type::Sfixed32 => (Kind::F32, 0),
        Type::Int64 | Type::Uint64 => (Kind::V64, 0),
        Type::Int32 => (Kind::V32, Field::SIGNED),
        Type::Uint32 => (Kind::V32, 0),
        Type::Enum if spec.values.is_some() => (Kind::Enum, 0),
        Type::Enum => (Kind::V32, Field::SIGNED),
        Type::Bool => (Kind::Bool, 0),
        Type::String => (Kind::Str, 0),
        Type::Bytes => (Kind::Bytes, 0),
        Type::Sint32 => (Kind::Z32, 0),
        Type::Sint64 => (Kind::Z64, 0),
        Type::Message(_) => (Kind::Msg, 0),
        Type::Group(_) => (Kind::Group, 0),
    }
}
fn child_of(ty: Type) -> Option<usize> {
    match ty {
        Type::Message(i) | Type::Group(i) => Some(i),
        _ => None,
    }
}
fn check(specs: &[MessageSpec], f: &FieldSpec) -> Result<(), SpecError> {
    if f.number == 0 || f.number >= 1 << 29 {
        return Err(SpecError::Number(f.number));
    }
    let (kind, _) = kind_of(f);
    let single = matches!(f.label, Label::Optional | Label::Implicit);
    let bad = child_of(f.ty).is_some_and(|i| i >= specs.len())
        || f.label == Label::Packed && !kind.is_scalar()
        || f.label == Label::Map && !matches!(f.ty, Type::Message(_))
        || f.label == Label::Implicit && child_of(f.ty).is_some()
        || f.oneof.is_some() && !single
        || f.values.is_some() && f.ty != Type::Enum;
    if bad {
        Err(SpecError::Field(f.number))
    } else {
        Ok(())
    }
}

/// Members of a oneof other than field `me`.
fn others(fields: &[&FieldSpec], me: usize) -> (u64, Vec<(u16, u64)>) {
    let (mut low, mut wide) = (0, Vec::<(u16, u64)>::new());
    let Some(oneof) = fields[me].oneof else {
        return (low, wide);
    };
    for (i, _) in fields
        .iter()
        .enumerate()
        .filter(|&(i, f)| i != me && f.oneof == Some(oneof))
    {
        if i < 63 {
            low |= 1 << i;
            continue;
        }
        let (word, bit) = (((i - 63) / 64) as u16, 1 << ((i - 63) % 64));
        match wide.last_mut() {
            Some(last) if last.0 == word => last.1 |= bit,
            _ => wide.push((word, bit)),
        }
    }
    (low, wide)
}

/// Offsets of the fields, and the size. Members of a oneof share their place.
fn lay_out(fields: &[&FieldSpec], words: usize) -> (Vec<usize>, usize) {
    // Largest alignment first, so that there are no holes.
    let shape = |f: &FieldSpec| {
        if matches!(f.label, Label::Repeated | Label::Packed | Label::Map) {
            return (align_of::<List>(), size_of::<List>());
        }
        let kind = kind_of(f).0;
        (kind.align(), kind.width())
    };
    // (alignment, size, members)
    let mut slots: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut unions = std::collections::HashMap::new();
    for (i, f) in fields.iter().enumerate() {
        let (align, size) = shape(f);
        let at = f
            .oneof
            .map_or(slots.len(), |o| *unions.entry(o).or_insert(slots.len()));
        if at == slots.len() {
            slots.push((align, size, Vec::new()));
        }
        let slot = &mut slots[at];
        slot.0 = slot.0.max(align);
        slot.1 = slot.1.max(size).next_multiple_of(slot.0);
        slot.2.push(i);
    }
    slots.sort_by_key(|slot| std::cmp::Reverse((slot.0, slot.1 % 16 == 0)));
    let mut offsets = vec![0; fields.len()];
    let mut end = size_of::<Node>() + words * size_of::<u64>();
    for (align, size, members) in slots {
        end = end.next_multiple_of(align);
        members.into_iter().for_each(|i| offsets[i] = end);
        end += size;
    }
    (offsets, end.next_multiple_of(8))
}

impl TableSet {
    pub fn new(specs: &[MessageSpec]) -> Result<TableSet, SpecError> {
        // Children refer to tables that do not exist yet, so all get their
        // address first.
        let blank = specs
            .iter()
            // SAFETY: it has no fields.
            .map(|_| unsafe { Table::new(Layout::EMPTY) })
            .collect::<Vec<_>>();
        let mut set = TableSet {
            tables: NonNull::from(Box::leak(blank.into_boxed_slice())).cast(),
            len: specs.len(),
            fields: Vec::new(),
            seconds: Vec::new(),
            masks: Vec::new(),
            required: Vec::new(),
            values: Vec::new(),
            lists: Vec::new(),
        };
        for (i, spec) in specs.iter().enumerate() {
            let table = set.build(specs, i, spec)?;
            // SAFETY: the place is in the array, and nothing reads it yet.
            unsafe { set.tables.add(i).write(table) };
        }
        Ok(set)
    }

    /// # Safety
    /// The result is only valid as long as the set. Every message of this type
    /// has to go first.
    pub unsafe fn get(&self, i: usize) -> &'static Table {
        assert!(i < self.len, "no such message type");
        // SAFETY: the place is in the array.
        unsafe { self.tables.add(i).as_ref() }
    }
    /// Gives a type without fields the wire format of a MessageSet. Call this
    /// before the first use of the set.
    pub fn set_message_set(&mut self, i: usize) {
        assert!(i < self.len, "no such message type");
        // SAFETY: the place is in the array, and nobody else has the set.
        let table = unsafe { self.tables.add(i).as_mut() };
        assert!(table.fields.is_empty(), "a MessageSet has no fields");
        table.message_set = true;
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn build(
        &mut self,
        specs: &[MessageSpec],
        me: usize,
        spec: &MessageSpec,
    ) -> Result<Table, SpecError> {
        let mut sorted: Vec<&FieldSpec> = spec.fields.iter().collect();
        sorted.sort_by_key(|f| f.number);
        for (i, f) in sorted.iter().enumerate() {
            check(specs, f)?;
            if i > 0 && sorted[i - 1].number == f.number {
                return Err(SpecError::Number(f.number));
            }
        }
        // `node::unset` has zeroes for this many.
        if sorted.len() > 15_000 {
            return Err(SpecError::Size);
        }
        // An entry without a value stands for an empty one, which is incomplete
        // when its type has required fields.
        let is_entry = |f: &FieldSpec| f.label == Label::Map && f.ty == Type::Message(me);
        let entry = specs.iter().flat_map(|m| &m.fields).any(is_entry);
        let needs_value = |f: &FieldSpec| {
            let required = |f: &FieldSpec| f.label == Label::Required;
            entry && child_of(f.ty).is_some_and(|i| specs[i].fields.iter().any(required))
        };
        let words = presence_words(sorted.len());
        let (offsets, size) = lay_out(&sorted, words);
        let mut fields = Vec::with_capacity(sorted.len());
        let mut required_wide = vec![0u64; words];
        for (i, spec) in sorted.iter().enumerate() {
            let (kind, flags) = kind_of(spec);
            let flags = flags
                | match spec.label {
                    _ if needs_value(spec) => Field::REQUIRED,
                    Label::Optional => 0,
                    Label::Implicit if spec.oneof.is_some() => 0,
                    Label::Implicit => Field::IMPLICIT,
                    Label::Required => Field::REQUIRED,
                    Label::Repeated => Field::REPEATED,
                    Label::Packed => Field::REPEATED | Field::PACKED,
                    Label::Map => Field::REPEATED | Field::MAP,
                };
            let mut f = Field::new(spec.number, kind, offsets[i]).with(flags);
            if let Some(child) = child_of(spec.ty) {
                // SAFETY: `check` saw that the child exists. Its table is freed
                // together with this one.
                f = f.message_at(unsafe { self.tables.add(child).as_ptr() });
                if presence_words(specs[child].fields.len()) != 0 {
                    f = f.with(Field::WIDE_CHILD);
                }
            }
            if let Some(values) = &spec.values {
                f = f.values(self.enum_values(values));
            }
            let (low, wide) = others(&sorted, i);
            if low != 0 || !wide.is_empty() {
                f = f.oneof(low, keep(&mut self.masks, wide));
            }
            if spec.label == Label::Required && i >= 63 {
                required_wide[(i - 63) / 64] |= 1 << ((i - 63) % 64);
            }
            fields.push(f);
        }
        let used_as_group = specs.iter().flat_map(|m| &m.fields);
        let mut used_as_group = used_as_group.filter(|f| f.ty == Type::Group(me));
        let group = used_as_group.next().map_or(0, |f| f.number);
        let (mul, shift) = choose_hash(&fields, group);
        let mut second = vec![Entry::EMPTY; 1 << (32 - shift)];
        fill_second(&fields, group, mul, shift, &mut second);
        // SAFETY: the offsets are from `lay_out`, and all it refers to is kept in
        // this set.
        Ok(unsafe {
            Table::new(Layout {
                size,
                words,
                fields: keep(&mut self.fields, fields),
                second: keep(&mut self.seconds, second),
                mul,
                shift,
                group,
                required_wide: keep(&mut self.required, required_wide),
                encode: by_table,
                message_set: false,
            })
        })
    }
    fn enum_values(&mut self, values: &[i32]) -> &'static EnumValues {
        let (low, mut rest): (Vec<i32>, Vec<i32>) =
            values.iter().partition(|&v| (0..64).contains(v));
        rest.sort_unstable();
        let low = low.iter().fold(0, |bits, v| bits | 1 << v);
        let values = EnumValues::new(low, keep(&mut self.lists, rest));
        let p = NonNull::from(Box::leak(Box::new(values)));
        self.values.push(p);
        // SAFETY: only the set frees it, after the tables.
        unsafe { p.as_ref() }
    }
}
