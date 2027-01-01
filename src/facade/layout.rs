//! Static tables from the `message_layout!` calls that
//! `pbrs::codegen::prepare_rust_out` adds to generated code.
//!
//! Tables refer to each other by address only, so messages can contain each
//! other, also across crates. What a field has to know about its message type
//! is in [`AssociatedMiniTable::IS`], which depends on nothing else.
//!
//! [`AssociatedMiniTable::IS`]: super::AssociatedMiniTable::IS

use crate::kernel::encode::by_table;
pub use crate::kernel::encode::{field, last, space};
use crate::kernel::node::List;
pub use crate::kernel::node::{Node, has};
pub use crate::kernel::output::Out;
pub use crate::kernel::table::{
    EncodeFn, Entry, EnumValues, Field, Kind, Table, presence_words, second_level,
};

/// The type has more fields than fit in the first presence word.
pub const WIDE: u16 = 1;
/// The type has required fields.
pub const INCOMPLETE_WHEN_EMPTY: u16 = 2;
/// The type is the entry of a map.
pub const MAP_ENTRY: u16 = 4;

/// Bits for [`Field::with`]. The names are those in generated code.
pub mod flag {
    use super::Field;
    pub const REPEATED: u16 = Field::REPEATED;
    pub const PACKED: u16 = Field::PACKED;
    pub const IMPLICIT: u16 = Field::IMPLICIT;
    pub const SIGNED: u16 = Field::SIGNED;
    pub const REQUIRED: u16 = Field::REQUIRED;
    /// The value of a map entry. `link` replaces it.
    pub const ENTRY_VALUE: u16 = 1 << 15;
}

/// Connects a field to the table of its message type, which has the
/// properties `is`.
pub const fn link(mut field: Field, is: u16, table: *const Table) -> Field {
    if field.is(flag::ENTRY_VALUE) {
        field.flags &= !flag::ENTRY_VALUE;
        // An entry without a value stands for an empty message.
        if is & INCOMPLETE_WHEN_EMPTY != 0 {
            field.flags |= Field::REQUIRED;
        }
    }
    if is & WIDE != 0 {
        field.flags |= Field::WIDE_CHILD;
    }
    if is & MAP_ENTRY != 0 {
        field.flags |= Field::MAP;
    }
    field.message_at(table)
}

/// Bytes that a field takes, and their alignment.
const fn shape(field: &Field) -> (usize, usize) {
    if field.is(Field::REPEATED) {
        (size_of::<List>(), align_of::<List>())
    } else {
        (field.kind.width(), field.kind.align())
    }
}

/// The first member of the oneof that field `i` is in, or `i`.
const fn first_member(field: &Field, i: usize) -> usize {
    let first = if field.others != 0 {
        field.others.trailing_zeros() as usize
    } else if let [(word, bits), ..] = *field.others_wide {
        63 + word as usize * 64 + bits.trailing_zeros() as usize
    } else {
        i
    };
    if first < i { first } else { i }
}

/// Gives each field its offset. The members of a oneof share their place.
pub const fn arrange<const N: usize>(mut fields: [Field; N]) -> [Field; N] {
    // Size and alignment of each place, at the index of its first field.
    let mut places = [(0, 1); N];
    let mut i = 0;
    while i < N {
        let (size, align) = shape(&fields[i]);
        let place = &mut places[first_member(&fields[i], i)];
        if size > place.0 {
            place.0 = size;
        }
        if align > place.1 {
            place.1 = align;
        }
        place.0 = place.0.next_multiple_of(place.1);
        i += 1;
    }
    let mut end = size_of::<Node>() + presence_words(N) * 8;
    // From large to small, so that there are no holes. Strings and lists come
    // first, which keeps their two halves in one cache line.
    let mut pass = 0;
    while pass < 8 {
        let align = 8 >> (pass / 2);
        let pairs = pass % 2 == 0;
        let mut i = 0;
        while i < N {
            let (size, own) = places[i];
            if size != 0 && own == align && (size % 16 == 0) == pairs {
                fields[i].offset = end as u32;
                end += size;
            }
            i += 1;
        }
        pass += 1;
    }
    let mut i = 0;
    while i < N {
        fields[i].offset = fields[first_member(&fields[i], i)].offset;
        i += 1;
    }
    fields
}

/// Bytes of a message with these fields.
const fn size(fields: &[Field]) -> usize {
    let mut end = size_of::<Node>() + presence_words(fields.len()) * 8;
    let mut i = 0;
    while i < fields.len() {
        let last = fields[i].offset as usize + shape(&fields[i]).0;
        if last > end {
            end = last;
        }
        i += 1;
    }
    end.next_multiple_of(8)
}

/// Required fields by presence word. `N` is `presence_words(fields.len())`.
pub const fn required_words<const N: usize>(fields: &[Field]) -> [u64; N] {
    let mut words = [0; N];
    let mut i = 63;
    while i < fields.len() {
        if fields[i].is(Field::REQUIRED) {
            words[(i - 63) / 64] |= 1 << ((i - 63) % 64);
        }
        i += 1;
    }
    words
}

/// # Safety
/// As for [`Table::new`]. `fields` are from [`arrange`].
pub const unsafe fn table(
    fields: &'static [Field],
    second: &'static [Entry],
    required_wide: &'static [u64],
    mul: u32,
    shift: u32,
    encode: EncodeFn,
) -> Table {
    // SAFETY: `arrange` gave the fields their places. The rest is in the contract.
    unsafe {
        Table::new(crate::kernel::table::Layout {
            size: size(fields),
            words: presence_words(fields.len()),
            fields,
            second,
            mul,
            shift,
            // Only makes groups a bit faster. protoc does not say it here.
            group: 0,
            required_wide,
            // Items of a MessageSet stay unknown fields, which reads and writes them.
            message_set: false,
            // To look for the few fields that are set is faster in a large type.
            encode: if fields.len() <= 128 {
                encode
            } else {
                by_table
            },
        })
    }
}

/// The items of `AssociatedMiniTable` for one message, inside its `impl`.
///
/// The encoder has a call for each field, which becomes the code for its kind,
/// since the field is a constant.
#[doc(hidden)]
#[macro_export]
macro_rules! __message_layout {
    (@link Enum ($child:ty) $field:expr) => {
        $field.values(<$child as $crate::runtime::AssociatedMiniTableEnum>::VALUES)
    };
    (@link $kind:ident ($child:ty) $field:expr) => {
        $crate::runtime::layout::link(
            $field,
            <$child as $crate::runtime::AssociatedMiniTable>::IS,
            <$child as $crate::runtime::AssociatedMiniTable>::TABLE,
        )
    };
    (@link $kind:ident () $field:expr) => { $field };
    ($name:ident { hash: $mul:literal >> $shift:literal, is: [$($is:ident)*] }
        $($number:literal = $kind:ident $(($child:ty))? [$($flag:ident)*]
            $(, oneof $low:literal [$($wide:tt)*])?;)*
    ) => {
        const IS: u16 = 0 $(| $crate::runtime::layout::$is)*;
        const FIELDS: &'static [$crate::runtime::layout::Field] = {
            use $crate::runtime::layout::{Field as __Field, Kind as __Kind, flag as __flag};
            &const { $crate::runtime::layout::arrange([$(
                $crate::__message_layout!(@link $kind ($($child)?)
                    __Field::new($number, __Kind::$kind, 0)
                        .with(0 $(| __flag::$flag)*)
                        $(.oneof($low, &[$($wide)*]))?
                )
            ),*]) }
        };
        const TABLE: *const $crate::runtime::layout::Table = {
            const FIELDS: &[$crate::runtime::layout::Field] =
                <$name as $crate::runtime::AssociatedMiniTable>::FIELDS;
            static SECOND: [$crate::runtime::layout::Entry; 1 << (32 - $shift)] =
                $crate::runtime::layout::second_level(FIELDS, 0, $mul, $shift);
            // Counted without `FIELDS`: Rust 1.85 reports a cycle when the type of
            // a static depends on a type that contains itself.
            const COUNT: usize = <[u32]>::len(&[$($number),*]);
            static REQUIRED: [u64; $crate::runtime::layout::presence_words(COUNT)] =
                $crate::runtime::layout::required_words(FIELDS);
            static TABLE: $crate::runtime::layout::Table =
                // SAFETY: the fields are those of this type, and so is `encode`.
                unsafe { $crate::runtime::layout::table(FIELDS, &SECOND, &REQUIRED, $mul, $shift, encode) };
            unsafe fn encode(
                m: *const $crate::runtime::layout::Node,
                _: &'static $crate::runtime::layout::Table,
                p: *mut u8,
                w: &mut $crate::runtime::layout::Out,
                depth: usize,
            ) -> *mut u8 {
                // SAFETY: by the contract of an encoder.
                unsafe {
                    const SPACE: usize = $crate::runtime::layout::space(FIELDS);
                    let p = w.need(p, SPACE);
                    let next = 0;
                    $(
                        let (index, next, p) = (next, next + 1, p);
                        let _: u32 = $number;
                        let p = if $crate::runtime::layout::has(m, index) {
                            $crate::runtime::layout::field(p, m, &FIELDS[index], w, SPACE, depth)
                        } else {
                            p
                        };
                    )*
                    let _: usize = next;
                    if w.failed() {
                        return p;
                    }
                    $crate::runtime::layout::last(p, m, w, depth)
                }
            }
            &raw const TABLE
        };
    };
}

/// The values of a closed enum, inside its `impl`: a bit for each one below 64,
/// and the others in order.
#[doc(hidden)]
#[macro_export]
macro_rules! __enum_values {
    ($low:literal [$($rest:literal),*]) => {
        const VALUES: &'static $crate::runtime::layout::EnumValues =
            &$crate::runtime::layout::EnumValues::new($low, &[$($rest),*]);
    };
}
pub use crate::{__enum_values as enum_values, __message_layout as message_layout};
