//! What the engine knows about a message type.
//!
//! A [`Table`] is one static. [`spec::TableSet`](super::spec::TableSet) builds
//! the same tables while the program runs. Generated code writes them like
//! this, with the memory layout of a `repr(C)` struct:
//!
//! ```ignore
//! #[repr(C)]
//! struct PersonData { node: Node, more: [u64; 0], name: Str, phones: List, id: i32 }
//!
//! static PERSON_FIELDS: [Field; 3] = [
//!     Field::new(1, Kind::Str, offset_of!(PersonData, name)),
//!     Field::new(2, Kind::V32, offset_of!(PersonData, id)).with(Field::SIGNED),
//!     Field::new(4, Kind::Msg, offset_of!(PersonData, phones)).with(Field::REPEATED).message(&PHONE),
//! ];
//! static PERSON: Table = unsafe { Table::new(Layout {
//!     size: size_of::<PersonData>(),
//!     fields: &PERSON_FIELDS,
//!     second: &const { second_level::<2>(&PERSON_FIELDS, 0, MUL, SHIFT) },
//!     mul: MUL,
//!     shift: SHIFT,
//!     ..Layout::EMPTY
//! }) };
//! ```
//!
//! `MUL` and `SHIFT` come from [`choose_hash`], which the generator runs.
//!
//! # Fields and presence
//!
//! `fields` is sorted by number. The index of a field is its presence bit. The
//! first 63 bits are in [`Node::has`](super::node::Node::has), whose last bit
//! says that there are unknown fields. More fields use `u64` words right after
//! the node, 64 each. The parser keeps the first word in a register, so later
//! fields take a slower handler.
//!
//! # Hot entries
//!
//! `first` is indexed by one-byte tags, `second` by a hash of two-byte tags.
//! An [`Entry`] packs all that a handler needs. A field that does not fit gets
//! an entry of [`Kind::Wide`], or none, and is then found by its number.
//!
//! # Extensions
//!
//! A type does not know its extensions. Each has a table of its own, for a
//! message with that one field. See [`extension`](super::extension).
use super::block::Hints;
use super::node::{List, Node, Str, UNSET};
use super::output::Out;

/// How a value is stored and read. The parser's handlers are indexed by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// No hot entry: look at the tag again.
    Slow = 0,
    /// Text that is checked to be UTF-8.
    Str,
    /// Bytes, and text that is not checked.
    Bytes,
    /// 32-bit varint. `Field::SIGNED` tells `int32` and open enums from `uint32`.
    V32,
    V64,
    Bool,
    F32,
    F64,
    /// Zigzag.
    Z32,
    Z64,
    /// Closed enum: values that are not in the list become unknown fields.
    Enum,
    /// Message with a length.
    Msg,
    /// Message between two group tags.
    Group,
    // The rest are only used in hot entries.
    EndGroup,
    Strs,
    BytesList,
    Msgs,
    Groups,
    Scalars,
    /// Everything that does not fit an entry. `Entry::index` finds the field.
    Wide,
}
impl Kind {
    /// Bytes of one value.
    #[inline(always)]
    pub const fn width(self) -> usize {
        match self {
            Kind::Bool => 1,
            Kind::V32 | Kind::F32 | Kind::Z32 | Kind::Enum => 4,
            Kind::V64 | Kind::F64 | Kind::Z64 => 8,
            Kind::Str | Kind::Bytes => size_of::<Str>(),
            _ => size_of::<*mut Node>(),
        }
    }
    pub const fn align(self) -> usize {
        match self {
            Kind::Bool => 1,
            Kind::V32 | Kind::F32 | Kind::Z32 | Kind::Enum => 4,
            Kind::V64 | Kind::F64 | Kind::Z64 => align_of::<u64>(),
            Kind::Str | Kind::Bytes => align_of::<Str>(),
            _ => align_of::<*mut Node>(),
        }
    }
    pub const fn wire_type(self) -> u32 {
        match self {
            Kind::F64 => 1,
            Kind::Str | Kind::Bytes | Kind::Msg => 2,
            Kind::Group => 3,
            Kind::F32 => 5,
            _ => 0,
        }
    }
    pub const fn is_scalar(self) -> bool {
        !matches!(self, Kind::Str | Kind::Bytes | Kind::Msg | Kind::Group)
    }
}

/// Values of a closed enum.
#[derive(Debug)]
pub struct EnumValues {
    low: u64,
    /// Values outside 0..64, sorted.
    rest: &'static [i32],
}
impl EnumValues {
    /// `low` has bit i set for each value i below 64. `rest` is sorted.
    pub const fn new(low: u64, rest: &'static [i32]) -> Self {
        EnumValues { low, rest }
    }
    #[inline(always)]
    pub fn contains(&self, v: i32) -> bool {
        if v as u32 <= 63 {
            self.low >> v & 1 != 0
        } else {
            self.rest.binary_search(&v).is_ok()
        }
    }
}

/// What the kind of a field leads to.
#[derive(Clone, Copy)]
pub union Link {
    none: (),
    /// Not a reference: a table at run time refers to others before they exist.
    table: *const Table,
    values: &'static EnumValues,
}

/// A tag as it is on the wire: up to five bytes from the low end, and their
/// number in the top byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tag(u64);
impl Tag {
    pub const fn new(number: u32, wire_type: u32) -> Tag {
        let mut v = (number as u64) << 3 | wire_type as u64;
        let (mut bits, mut n) = (0, 0);
        while v > 127 {
            bits |= (v & 127 | 128) << (8 * n);
            v >>= 7;
            n += 1;
        }
        Tag(bits | v << (8 * n) | (n + 1) << 56)
    }
    #[inline(always)]
    pub const fn bits(self) -> u64 {
        self.0 & 0xff_ffff_ffff
    }
    #[inline(always)]
    #[expect(clippy::len_without_is_empty, reason = "a tag has at least one byte")]
    pub const fn len(self) -> usize {
        (self.0 >> 56) as usize
    }
}

/// One field. See the [module](self) for the order of fields.
#[derive(Clone, Copy)]
#[repr(align(64))]
pub struct Field {
    /// Other members of the oneof, among the first 63 fields.
    pub others: u64,
    /// The same for later presence words: word (from 0, after the node) and bits.
    pub others_wide: &'static [(u16, u64)],
    pub link: Link,
    /// The tag that the encoder writes.
    pub tag: Tag,
    pub number: u32,
    pub offset: u32,
    /// The kind of the value, or of the elements.
    pub kind: Kind,
    pub flags: u16,
}
// SAFETY: a union has no automatic impls. All its members are shared statics.
unsafe impl Sync for Field {}
// SAFETY: as above.
unsafe impl Send for Field {}

impl Field {
    pub const REPEATED: u16 = 1;
    /// Written packed. Both forms are read.
    pub const PACKED: u16 = 2;
    /// No presence in the schema: a zero is not written.
    pub const IMPLICIT: u16 = 4;
    /// A map. The child table is that of its entries, with a key (1) and a value
    /// (2). Entries are stored as in [`map`](super::map), and as messages of this
    /// type only while the parser reads an unusual one. In the table, a value whose message type has required fields is
    /// itself [`Field::REQUIRED`]: without it the entry holds an empty message.
    pub const MAP: u16 = 8;
    /// The message type has more than 63 fields.
    pub const WIDE_CHILD: u16 = 16;
    pub const SIGNED: u16 = 32;
    pub const REQUIRED: u16 = 64;

    pub const fn new(number: u32, kind: Kind, offset: usize) -> Field {
        assert!(offset <= u32::MAX as usize && number != 0 && number < 1 << 29);
        Field {
            others: 0,
            others_wide: &[],
            link: Link { none: () },
            tag: Tag::new(number, kind.wire_type()),
            number,
            offset: offset as u32,
            kind,
            flags: 0,
        }
    }
    pub const fn with(mut self, flags: u16) -> Field {
        self.flags |= flags;
        if self.flags & Self::PACKED != 0 {
            assert!(self.kind.is_scalar() && self.flags & Self::REPEATED != 0);
            self.tag = Tag::new(self.number, 2);
        }
        self
    }
    /// The type of a [`Kind::Msg`] or [`Kind::Group`] field.
    pub const fn message(self, table: &'static Table) -> Field {
        self.message_at(table)
    }
    /// The same for a table that may not exist yet. It has to be there, and stay
    /// there, from the first use of the field on.
    pub const fn message_at(mut self, table: *const Table) -> Field {
        assert!(matches!(self.kind, Kind::Msg | Kind::Group));
        self.link = Link { table };
        self
    }
    /// The values of a [`Kind::Enum`] field.
    pub const fn values(mut self, values: &'static EnumValues) -> Field {
        assert!(matches!(self.kind, Kind::Enum));
        self.link = Link { values };
        self
    }
    /// Member of a oneof. `others` are the bits of the other members.
    pub const fn oneof(mut self, others: u64, others_wide: &'static [(u16, u64)]) -> Field {
        self.others = others;
        self.others_wide = others_wide;
        self
    }

    #[inline(always)]
    pub const fn is(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
    /// # Safety
    /// The kind is `Msg` or `Group`.
    #[inline(always)]
    pub unsafe fn table(&self) -> &'static Table {
        debug_assert!(matches!(self.kind, Kind::Msg | Kind::Group));
        // SAFETY: such a field was built with `message`.
        unsafe { &*self.link.table }
    }
    /// # Safety
    /// The kind is `Enum`.
    #[inline(always)]
    pub unsafe fn enum_values(&self) -> &'static EnumValues {
        debug_assert!(self.kind == Kind::Enum);
        // SAFETY: such a field was built with `values`.
        unsafe { self.link.values }
    }
    pub const fn is_oneof(&self) -> bool {
        self.others != 0 || !self.others_wide.is_empty()
    }

    /// The hot entry of this field at `index`, or an empty one.
    const fn entry(&self, index: usize) -> Entry {
        if self.tag.len() > 2 || index > u16::MAX as usize {
            return Entry(0);
        }
        let tag = self.tag.bits() as u16;
        let wide = Entry::new(tag, 0, Kind::Wide as u8, 0, index as u16);
        if index >= 63 || self.offset > u16::MAX as u32 || !self.others_wide.is_empty() {
            return wide;
        }
        let kind = if self.is(Self::WIDE_CHILD) || self.is(Self::MAP) {
            return wide;
        } else if self.is(Self::REPEATED) {
            match self.kind {
                Kind::Str => Kind::Strs,
                Kind::Bytes => Kind::BytesList,
                Kind::Msg => Kind::Msgs,
                Kind::Group => Kind::Groups,
                Kind::Enum => return wide,
                _ => Kind::Scalars,
            }
        } else {
            self.kind
        };
        let more = if self.others != 0 {
            assert!(!self.is(Self::IMPLICIT), "a member of a oneof has presence");
            Entry::ONEOF
        } else if self.is(Self::IMPLICIT) && self.kind.is_scalar() && !self.is(Self::REPEATED) {
            if matches!(self.kind, Kind::Enum) {
                return wide;
            }
            Entry::IMPLICIT
        } else {
            0
        };
        let signed = if self.is(Self::SIGNED) {
            Entry::SIGNED
        } else {
            0
        };
        Entry::new(
            tag,
            self.offset as u16,
            kind as u8 + more,
            index as u8 | signed,
            0,
        )
    }
}

/// `bit:8 | kind:8 | offset:16 | index:16 | tag:16`. The bit comes first because
/// shifts on x86 use only the low six bits of a register. Above them is
/// [`SIGNED`](Entry::SIGNED).
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Entry(u64);
impl Entry {
    /// Added to the kind of a oneof member.
    pub const ONEOF: u8 = 32;
    /// Added to the kind of a number that is not written if it is zero.
    pub const IMPLICIT: u8 = 20;
    /// The field has [`Field::SIGNED`].
    const SIGNED: u8 = 128;
    const fn new(tag: u16, offset: u16, kind: u8, bit: u8, extra: u16) -> Entry {
        let low = bit as u64 | (kind as u64) << 8 | (offset as u64) << 16;
        Entry(low | (extra as u64) << 32 | (tag as u64) << 48)
    }
    #[inline(always)]
    pub fn tag(self) -> u16 {
        (self.0 >> 48) as u16
    }
    #[inline(always)]
    pub fn offset(self) -> usize {
        (self.0 >> 16) as u16 as usize
    }
    /// The kind, below 64.
    #[inline(always)]
    pub fn handler(self) -> usize {
        (self.0 >> 8) as u8 as usize
    }
    #[inline(always)]
    pub fn bit(self) -> u32 {
        self.0 as u32 & 63
    }
    #[inline(always)]
    pub fn is_signed(self) -> bool {
        self.0 as u8 & Self::SIGNED != 0
    }
    /// Index of the field for [`Kind::Wide`].
    #[inline(always)]
    pub fn index(self) -> usize {
        (self.0 >> 32) as u16 as usize
    }
}

/// Writes the fields of `m`, without a tag or length, at `p`. See
/// [`encode`](super::encode) for the contract.
pub type EncodeFn =
    unsafe fn(m: *const Node, t: &'static Table, p: *mut u8, w: &mut Out, depth: usize) -> *mut u8;

pub struct Table {
    /// Those of 128 and more are empty.
    first: [Entry; 32],
    second: &'static [Entry],
    mul: u32,
    shift: u32,
    /// Required fields among the first 63.
    required: u64,
    /// Equal to `required`, unless there are later required fields. Then it has
    /// a bit that no presence word can match.
    want: u64,
    /// Bytes of a node, a multiple of eight.
    pub size: u32,
    /// Presence words after the node.
    pub words: u32,
    /// The number that closes this type as a group, if it is one somewhere.
    pub group: u32,
    /// The type has the wire format of a MessageSet, and no fields.
    pub message_set: bool,
    pub fields: &'static [Field],
    required_wide: &'static [u64],
    pub encode: EncodeFn,
    /// The constants of that name. From memory they need no register, see
    /// [`varint8`](super::parse::scan::varint8).
    pub tops: u64,
    pub lows: u64,
    pub hints: Hints,
}

/// The parts of a [`Table`].
pub struct Layout {
    /// Size of the data struct. It starts with the node and `words` words.
    pub size: usize,
    pub words: usize,
    pub fields: &'static [Field],
    /// From [`second_level`].
    pub second: &'static [Entry],
    pub mul: u32,
    pub shift: u32,
    pub group: u32,
    /// Required fields after the first 63, by presence word.
    pub required_wide: &'static [u64],
    /// A generated function, or [`encode::by_table`](super::encode::by_table).
    pub encode: EncodeFn,
    pub message_set: bool,
}
impl Layout {
    pub const EMPTY: Layout = Layout {
        size: size_of::<Node>(),
        words: 0,
        fields: &[],
        second: &[Entry(0); 2],
        mul: 0,
        shift: 31,
        group: 0,
        required_wide: &[],
        encode: super::encode::by_table,
        message_set: false,
    };
}

/// Number of presence words after the node, for that many fields.
pub const fn presence_words(fields: usize) -> usize {
    fields.saturating_sub(63).div_ceil(64)
}

impl Table {
    /// # Safety
    /// Everything that reads or writes a message trusts its table. Each field has
    /// an offset where its kind fits, inside of `size` bytes and apart from the
    /// others, unless they are in one oneof. Links to messages and enum values are
    /// there for the kinds that need them, and live as long as the table.
    /// `encode` writes messages of this layout.
    pub const unsafe fn new(layout: Layout) -> Table {
        let Layout {
            size,
            words,
            fields,
            second,
            mul,
            shift,
            group,
            required_wide,
            encode,
            message_set,
        } = layout;
        assert!(words == presence_words(fields.len()));
        assert!(
            size_of::<Node>() + words * 8 <= UNSET,
            "a message has too many fields"
        );
        assert!(!message_set || fields.is_empty());
        assert!(size >= size_of::<Node>() + words * 8 && size <= 1 << 30);
        assert!(
            second.len() == 1 << (32 - shift),
            "`second` does not fit the hash"
        );
        let mut first = [Entry(0); 32];
        let (mut required, mut later) = (0u64, false);
        let mut i = 0;
        while i < fields.len() {
            let f = &fields[i];
            assert!(
                i == 0 || fields[i - 1].number < f.number,
                "fields are not sorted"
            );
            if f.is(Field::REQUIRED) {
                if i < 63 {
                    required |= 1 << i;
                } else {
                    later = true;
                }
            }
            if f.tag.len() == 1 {
                first[f.number as usize] = f.entry(i);
            }
            i += 1;
        }
        // In a MessageSet the same tag could end an item.
        let hot = group != 0 && !message_set;
        if hot && Tag::new(group, 4).len() == 1 && group_entry_free(fields, group) {
            first[group as usize] = end_group(group);
        }
        Table {
            first,
            second,
            mul,
            shift,
            required,
            want: if later { !required } else { required },
            size: size.next_multiple_of(8) as u32,
            words: words as u32,
            group,
            fields,
            required_wide,
            encode,
            message_set,
            tops: super::parse::scan::TOPS,
            lows: super::parse::scan::LOWS,
            hints: Hints::new(),
        }
    }

    /// Entry for a one-byte tag `b`. The caller compares the tag. It is 0 when `b`
    /// is the start of a longer tag.
    #[inline(always)]
    pub fn one_byte(&self, b: u8) -> Entry {
        self.first[(b >> 3) as usize]
    }
    /// Entry for a two-byte tag `w`. The caller compares the tag.
    #[inline(always)]
    pub fn two_byte(&self, w: u16) -> Entry {
        let i = (w as u32).wrapping_mul(self.mul) >> self.shift;
        // SAFETY: `new` checked the length against the shift.
        unsafe { *self.second.get_unchecked(i as usize) }
    }
    /// Index of the field with that number.
    pub fn find(&self, number: u32) -> Option<usize> {
        let i = (number as usize).wrapping_sub(1);
        if self.fields.get(i).is_some_and(|f| f.number == number) {
            return Some(i);
        }
        self.fields.binary_search_by_key(&number, |f| f.number).ok()
    }
    /// False when `has` lacks a required field, or when it cannot tell.
    #[inline(always)]
    pub fn surely_complete(&self, has: u64) -> bool {
        has & self.required == self.want
    }
    /// Whether all required fields are present in `m` itself.
    ///
    /// # Safety
    /// `m` is a node of this type.
    #[inline(always)]
    pub unsafe fn complete(&self, m: *const Node) -> bool {
        // SAFETY: by the contract.
        unsafe { self.surely_complete((*m).has) || self.complete_cold(m) }
    }
    #[cold]
    #[inline(never)]
    unsafe fn complete_cold(&self, m: *const Node) -> bool {
        // SAFETY: a node has as many words as its table says.
        unsafe {
            (*m).has & self.required == self.required
                && self
                    .required_wide
                    .iter()
                    .enumerate()
                    .all(|(i, &bits)| super::node::word(m, i).read() & bits == bits)
        }
    }
}

/// Whether no field has this number too. A valid schema never does that, but a
/// delimited field may refer to any type.
const fn group_entry_free(fields: &[Field], group: u32) -> bool {
    let mut i = 0;
    while i < fields.len() {
        if fields[i].number == group {
            return false;
        }
        i += 1;
    }
    true
}
const fn end_group(number: u32) -> Entry {
    Entry::new(
        Tag::new(number, 4).bits() as u16,
        0,
        Kind::EndGroup as u8,
        0,
        0,
    )
}

#[inline(always)]
const fn slot(tag: u16, mul: u32, shift: u32) -> usize {
    ((tag as u32).wrapping_mul(mul) >> shift) as usize
}

/// The table for two-byte tags. `N` is `1 << (32 - shift)`. A field whose place
/// is taken has no entry. It still works, only more slowly.
pub const fn second_level<const N: usize>(
    fields: &[Field],
    group: u32,
    mul: u32,
    shift: u32,
) -> [Entry; N] {
    let mut entries = [Entry(0); N];
    fill_second(fields, group, mul, shift, &mut entries);
    entries
}
pub(super) const fn fill_second(
    fields: &[Field],
    group: u32,
    mul: u32,
    shift: u32,
    entries: &mut [Entry],
) {
    let mut i = 0;
    while i < fields.len() {
        if fields[i].tag.len() == 2 {
            let at = slot(fields[i].tag.bits() as u16, mul, shift);
            if entries[at].0 == 0 {
                entries[at] = fields[i].entry(i);
            }
        }
        i += 1;
    }
    if group != 0 && Tag::new(group, 4).len() == 2 {
        let at = slot(Tag::new(group, 4).bits() as u16, mul, shift);
        if entries[at].0 == 0 {
            entries[at] = end_group(group);
        }
    }
}
impl Entry {
    pub(super) const EMPTY: Entry = Entry(0);
}

/// A multiplier and a shift that give few or no collisions for the two-byte
/// tags of `fields`. For generators and [`super::spec`].
pub fn choose_hash(fields: &[Field], group: u32) -> (u32, u32) {
    let mut tags: Vec<u16> = fields
        .iter()
        .filter(|f| f.tag.len() == 2)
        .map(|f| f.tag.bits() as u16)
        .collect();
    if group != 0 && Tag::new(group, 4).len() == 2 {
        tags.push(Tag::new(group, 4).bits() as u16);
    }
    let mut log = tags.len().next_power_of_two().ilog2().max(1);
    let mut state = 0x9e37_79b9_u32;
    let mut best = (usize::MAX, 1, 32 - log);
    loop {
        let mut taken = vec![false; 1 << log];
        for _ in 0..1000 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let (mul, shift) = (state | 1, 32 - log);
            taken.fill(false);
            let lost = tags
                .iter()
                .filter(|&&t| std::mem::replace(&mut taken[slot(t, mul, shift)], true));
            // One that is no better than the best is not worth finishing.
            let lost = lost.take(best.0).count();
            if lost < best.0 {
                best = (lost, mul, shift);
            }
            if lost == 0 {
                return (mul, shift);
            }
        }
        // At most four places per field. After that a few slow fields are fine.
        if 1 << log >= tags.len() * 4 {
            return (best.1, best.2);
        }
        log += 1;
    }
}

/// The value and the list headers have a fixed form on every target.
const _: () = assert!(size_of::<List>() == size_of::<Str>() && size_of::<Field>() == 64);
