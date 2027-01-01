//! Packed lists of numbers to wire bytes.
//!
//! Values are written eight at a time. One OR over them says whether all take
//! one byte, or at most two: neither case has a branch for each value.
//!
//! # Safety
//!
//! As in [`encode`](super::encode): the values are initialized, and `p` is
//! inside the space of `w`.
use super::block::copy_exact;
use super::node::List;
use super::output::{Out, ROOM, put_tag, put_varint, put_varint_with, spread};
use super::table::{Field, Kind};

/// Values that are written after one look at the space.
const BLOCK: usize = 8;

/// Writes a list of varints that is not empty, with its tag and its length.
/// Starts with `ROOM` bytes of space and ends with `room`.
#[inline(never)]
pub(super) unsafe fn varints(
    p: *mut u8,
    f: &Field,
    list: *const List,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: the list has values of this kind.
    unsafe {
        let list = *list;
        // The slot comes after a tag, with or without open messages.
        let (p, start) = w.slot(put_tag(p, f.tag), depth);
        let p = match f.kind {
            Kind::Bool => write::<u8>(p, list, w, |v| v as u64),
            Kind::V32 if !f.is(Field::SIGNED) => write::<u32>(p, list, w, |v| v as u64),
            Kind::V32 | Kind::Enum => write::<i32>(p, list, w, |v| v as i64 as u64),
            Kind::Z32 => write::<i32>(p, list, w, |v| ((v << 1) ^ (v >> 31)) as u32 as u64),
            Kind::Z64 => write::<i64>(p, list, w, |v| ((v << 1) ^ (v >> 63)) as u64),
            _ => write::<u64>(p, list, w, |v| v),
        };
        let p = w.close(p, start, depth);
        w.need(p, room)
    }
}

#[inline(always)]
unsafe fn write<T: Copy>(p: *mut u8, list: List, w: &mut Out, wire: impl Fn(T) -> u64) -> *mut u8 {
    // SAFETY: by the contract. The CPU has what the second function needs.
    unsafe {
        let values = list.as_slice::<T>();
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        if values.len() >= 2 * BLOCK && has_fast_deposit() {
            return blocks_v3(p, values, w, wire);
        }
        blocks(p, values, w, wire, spread)
    }
}
#[inline(always)]
unsafe fn blocks<T: Copy>(
    mut p: *mut u8,
    values: &[T],
    w: &mut Out,
    wire: impl Fn(T) -> u64,
    spread: impl Fn(u64) -> u64 + Copy,
) -> *mut u8 {
    // SAFETY: `need` makes space for a whole block. Each store touches at most
    // ten bytes.
    unsafe {
        for block in values.chunks(BLOCK) {
            p = w.need(p, BLOCK * 10 + ROOM);
            let all = block.iter().fold(0, |all, &v| all | wire(v));
            if all >= 1 << 14 {
                for &v in block {
                    p = put_varint_with(p, wire(v), spread);
                }
            } else if all >= 1 << 7 {
                for &v in block {
                    let v = wire(v) as u16;
                    let two = v >= 128;
                    let bytes = v & 127 | (two as u16) << 7 | (v >> 7) << 8;
                    p.cast::<u16>().write_unaligned(bytes.to_le());
                    p = p.add(1 + two as usize);
                }
            } else if let Ok(block) = <&[T; BLOCK]>::try_from(block) {
                p.cast::<[u8; BLOCK]>().write(block.map(|v| wire(v) as u8));
                p = p.add(BLOCK);
            } else {
                for &v in block {
                    *p = wire(v) as u8;
                    p = p.add(1);
                }
            }
        }
        p
    }
}

/// The same with an instruction that spreads the bits of a number.
#[cfg(all(target_arch = "x86_64", not(miri)))]
#[target_feature(enable = "bmi1,bmi2,lzcnt,popcnt,avx,avx2")]
unsafe fn blocks_v3<T: Copy>(
    p: *mut u8,
    values: &[T],
    w: &mut Out,
    wire: impl Fn(T) -> u64,
) -> *mut u8 {
    #[inline(always)]
    fn deposit(v: u64) -> u64 {
        // SAFETY: only the function around it calls this.
        unsafe { std::arch::x86_64::_pdep_u64(v, 0x7f7f_7f7f_7f7f_7f7f) }
    }
    // SAFETY: by the contract.
    unsafe { blocks(p, values, w, wire, deposit) }
}
/// Whether that instruction is fast. Older AMD CPUs take a hundred cycles for it,
/// and have none of the features in the last line.
#[cfg(all(target_arch = "x86_64", not(miri)))]
#[inline(always)]
fn has_fast_deposit() -> bool {
    use std::arch::is_x86_feature_detected;
    is_x86_feature_detected!("bmi2")
        && is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("lzcnt")
        && (is_x86_feature_detected!("vaes") || is_x86_feature_detected!("avx512f"))
}

/// The same for values of four or eight bytes.
#[inline(never)]
pub(super) unsafe fn fixed(
    p: *mut u8,
    f: &Field,
    list: *const List,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: by the contract.
    unsafe {
        let (from, width) = ((*list).ptr, f.kind.width());
        let n = (*list).len as usize * width;
        let p = put_varint(put_tag(p, f.tag), n as u64);
        if cfg!(target_endian = "big") {
            let p = w.widen(p, n, depth);
            let p = w.need(p, n + room);
            for i in 0..n {
                // The last byte of a value comes first.
                *p.add(i) = *from.add(i ^ (width - 1));
            }
            return p.add(n);
        }
        if n < 128 {
            // A list may be shorter than what `copy` reads.
            let p = w.need(p, n + room);
            copy_exact(from, p, n);
            return p.add(n);
        }
        w.long(p, from, n, room, depth)
    }
}
