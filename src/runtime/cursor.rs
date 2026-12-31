//! Read wire fields through a pointer that stays in a register.
//!
//! A position behind `&mut usize` is stored and reloaded for every field,
//! and each read repeats its bounds check. These loops test once per field
//! that [`WINDOW`] bytes are readable, which covers a two-byte tag and any
//! varint or fixed-width value. The last few fields of the whole input go
//! through the checked readers instead.

use std::marker::PhantomData;

/// Two tag bytes, and then ten bytes of varint or a word.
pub(super) const WINDOW: usize = 16;
const HIGH: u64 = 0x8080_8080_8080_8080;

/// The part of one input that belongs to one message.
///
/// `end` bounds the message. A field that starts inside a window may be read
/// past `end` before its size is known, but never past the whole input. A
/// reader has to compare its final position with `end`.
#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    start: *const u8,
    end: *const u8,
    readable: *const u8,
    _bytes: PhantomData<&'a [u8]>,
}

impl<'a> From<&'a [u8]> for Input<'a> {
    #[inline(always)]
    fn from(bytes: &'a [u8]) -> Self {
        let range = bytes.as_ptr_range();
        Self {
            start: range.start,
            end: range.end,
            readable: range.end,
            _bytes: PhantomData,
        }
    }
}

/// A position within an [`Input`].
#[derive(Clone, Copy)]
pub(super) struct Cursor<'a> {
    next: *const u8,
    _bytes: PhantomData<&'a [u8]>,
}

impl<'a> Input<'a> {
    #[inline(always)]
    pub(super) fn start(self) -> Cursor<'a> {
        Cursor {
            next: self.start,
            _bytes: PhantomData,
        }
    }

    #[inline(always)]
    pub(super) fn len(self) -> usize {
        self.end.addr() - self.start.addr()
    }

    #[inline(always)]
    pub(super) fn is_before_end(self, at: Cursor<'a>) -> bool {
        at.next < self.end
    }

    #[inline(always)]
    pub(super) fn is_end(self, at: Cursor<'a>) -> bool {
        at.next == self.end
    }

    /// The rest of the message. Nothing is left once a field ran past its
    /// end.
    #[inline(always)]
    pub(super) fn rest(self, at: Cursor<'a>) -> &'a [u8] {
        let left = self.end.addr().saturating_sub(at.next.addr());
        // SAFETY: the position is inside the whole input, and `left` bytes
        // of the message follow it.
        unsafe { std::slice::from_raw_parts(at.next, left) }
    }

    /// Whether [`WINDOW`] bytes are readable from here.
    #[inline(always)]
    pub(super) fn has_window(self, at: Cursor<'a>) -> bool {
        self.readable.addr() - at.next.addr() >= WINDOW
    }

    /// The same message from a later position on.
    #[inline(always)]
    pub(super) fn starting(self, at: Cursor<'a>) -> Self {
        Self {
            start: at.next,
            ..self
        }
    }

    /// Take `n` bytes of the message.
    #[inline(always)]
    pub(super) fn split(self, at: Cursor<'a>, n: usize) -> Option<(&'a [u8], Cursor<'a>)> {
        if n > self.end.addr().checked_sub(at.next.addr())? {
            return None;
        }
        // SAFETY: `n` more bytes are inside the message.
        unsafe { Some((std::slice::from_raw_parts(at.next, n), at.add(n))) }
    }

    /// Narrow a child message to a length-delimited payload. The child can
    /// still read ahead into whatever follows it.
    #[inline(always)]
    pub(super) fn child(self, at: Cursor<'a>, n: usize) -> Option<(Self, Cursor<'a>)> {
        let (_, after) = self.split(at, n)?;
        let child = Self {
            start: at.next,
            end: after.next,
            ..self
        };
        Some((child, after))
    }
}

impl<'a> Cursor<'a> {
    /// Move to the start of a suffix returned for this same input.
    #[inline(always)]
    pub(super) fn at(rest: &'a [u8]) -> Self {
        Self {
            next: rest.as_ptr(),
            _bytes: PhantomData,
        }
    }

    /// # Safety
    /// The result must stay within the input or one past its end.
    #[inline(always)]
    pub(super) unsafe fn add(self, n: usize) -> Self {
        Self {
            // SAFETY: guaranteed by the caller.
            next: unsafe { self.next.add(n) },
            _bytes: PhantomData,
        }
    }

    /// # Safety
    /// Eight bytes must be readable from here.
    #[inline(always)]
    pub(super) unsafe fn word(self) -> u64 {
        // SAFETY: guaranteed by the caller.
        u64::from_le_bytes(unsafe { self.next.cast::<[u8; 8]>().read() })
    }

    /// # Safety
    /// Sixteen bytes must be readable from here.
    #[inline(always)]
    pub(super) unsafe fn wide(self) -> u128 {
        // SAFETY: guaranteed by the caller.
        u128::from_le_bytes(unsafe { self.next.cast::<[u8; 16]>().read() })
    }

    /// # Safety
    /// One byte must be readable from here.
    #[inline(always)]
    pub(super) unsafe fn byte(self) -> u8 {
        // SAFETY: guaranteed by the caller.
        unsafe { self.next.read() }
    }

    /// # Safety
    /// Two bytes must be readable from here.
    #[inline(always)]
    pub(super) unsafe fn pair(self) -> u16 {
        // SAFETY: guaranteed by the caller.
        u16::from_le_bytes(unsafe { self.next.cast::<[u8; 2]>().read() })
    }

    #[inline(always)]
    pub(super) fn addr(self) -> usize {
        self.next.addr()
    }

    /// A minimal one- or two-byte tag and the position after it. Longer and
    /// padded tags return `None`. The field number may still be zero.
    ///
    /// # Safety
    /// A [`WINDOW`] must be readable from here. Ten bytes of it remain
    /// readable after the tag, and then some.
    #[inline(always)]
    pub(super) unsafe fn tag(self) -> Option<(u32, Self)> {
        // SAFETY: both bytes and both positions are inside the window.
        unsafe {
            let first = u32::from(self.next.read());
            if first < 128 {
                return Some((first, self.add(1)));
            }
            let second = u32::from(self.next.add(1).read());
            if second.wrapping_sub(1) >= 127 {
                return None;
            }
            Some((first + (second << 7) - 128, self.add(2)))
        }
    }
}

/// Width of a varint that ends within this word.
#[inline(always)]
pub(super) fn varint_width(word: u64) -> Option<usize> {
    let end = !word & HIGH;
    (end != 0).then(|| end.trailing_zeros() as usize / 8 + 1)
}

/// Value of a varint of the given width. Clear the bytes that follow it,
/// then close the gaps between 7-bit groups in three steps.
#[inline(always)]
pub(super) fn varint_value(word: u64, width: usize) -> u64 {
    debug_assert!((1..=8).contains(&width));
    let word = word & (u64::MAX >> (64 - 8 * width));
    let word = (word & 0x007f_007f_007f_007f) | ((word & 0x7f00_7f00_7f00_7f00) >> 1);
    let word = (word & 0x0000_3fff_0000_3fff) | ((word & 0x3fff_0000_3fff_0000) >> 2);
    (word & 0x0fff_ffff) | ((word & 0x0fff_ffff_0000_0000) >> 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_and_children_stay_inside_the_whole_input() {
        // An exact allocation lets Miri see any read past the end.
        let bytes: Box<[u8]> = (0..40).collect();
        let input = Input::from(&*bytes);
        let mut at = input.start();
        for i in 0..=40 {
            assert_eq!(input.rest(at), &bytes[i..]);
            assert_eq!(input.has_window(at), i <= 24);
            assert_eq!(input.is_end(at), i == 40);
            assert_eq!(input.is_before_end(at), i < 40);
            assert!(input.split(at, 41 - i).is_none());
            assert!(input.split(at, usize::MAX).is_none());
            if i < 40 {
                let (head, next) = input.split(at, 1).unwrap();
                assert_eq!(head, [i as u8]);
                at = next;
            }
        }
        let (_, at) = input.split(input.start(), 10).unwrap();
        let (child, after) = input.child(at, 5).unwrap();
        assert_eq!(child.rest(child.start()), &bytes[10..15]);
        assert_eq!(input.rest(after), &bytes[15..]);
        // The window reaches past the child, but its payload does not.
        assert!(child.has_window(child.start()));
        assert!(child.split(child.start(), 6).is_none());
        // SAFETY: the parent's bytes make this window readable.
        let word = unsafe { child.start().word() };
        assert_eq!(word.to_le_bytes(), bytes[10..18]);
        let past = unsafe { child.start().add(8) };
        assert!(!child.is_before_end(past) && !child.is_end(past));
        assert!(child.split(past, 0).is_none());
        assert!(input.child(at, 31).is_none());
    }

    #[test]
    fn short_tags_reject_padding_and_leave_long_tags_to_the_checked_reader() {
        for (wire, expected) in [
            (&[8][..], Some((8, 1))),
            (&[127], Some((127, 1))),
            (&[0x80, 1], Some((128, 2))),
            (&[0xff, 0x7f], Some((16383, 2))),
            (&[0x8a, 0], None),
            (&[0x8a, 0x80, 1], None),
        ] {
            let mut bytes = wire.to_vec();
            bytes.resize(WINDOW, 0);
            let start = Input::from(&*bytes).start();
            // SAFETY: the padded input holds one whole window.
            let tag = unsafe { start.tag() };
            assert_eq!(
                tag.map(|(tag, at)| (tag, at.addr() - start.addr())),
                expected
            );
        }
    }

    #[test]
    fn word_varints_match_the_general_reader() {
        for bits in 0..56u32 {
            let top = 1u64 << bits;
            for value in [top, top - 1, top ^ (0x55_5555_5555_5555 & (top - 1))] {
                let mut wire = Vec::new();
                crate::wire::encode_varint(&mut wire, value);
                let width = wire.len();
                for tail in [0, 0x55, 255] {
                    let mut word = [tail; 8];
                    word[..width].copy_from_slice(&wire);
                    let word = u64::from_le_bytes(word);
                    assert_eq!(varint_width(word), Some(width));
                    assert_eq!(varint_value(word, width), value);
                }
            }
        }
        assert_eq!(varint_width(u64::MAX), None);
    }
}
