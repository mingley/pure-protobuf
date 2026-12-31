//! A whole verified frame of up to 26 bytes, stored in place.
//!
//! A processor can forward a pending store to a load only if that store
//! covers the whole load. Compilers copy an array of 26 bytes with two
//! overlapping wide loads, and short input arrives in even smaller pieces,
//! so parsing, opening or cloning a tiny message used to wait several times.
//! Here all copies use the same two halves of 16 bytes. An owner should keep
//! this value at a multiple of 16 bytes from its own start, because owners
//! are moved in blocks of that size as well.

const BYTES: usize = 26;

/// Little-endian words: the frame, its length, the position of an only
/// value and the index of an only field, or `u16::MAX`.
#[repr(transparent)]
#[derive(Debug)]
pub(super) struct Short([u64; 4]);

impl Clone for Short {
    #[inline(always)]
    fn clone(&self) -> Self {
        // SAFETY: both halves are readable through this borrow, and any
        // bytes are valid words.
        unsafe {
            let from = (&raw const self.0).cast::<[u8; 16]>();
            let mut copy = std::mem::MaybeUninit::<Self>::uninit();
            let to = copy.as_mut_ptr().cast::<[u8; 16]>();
            to.write(from.read());
            to.add(1).write(from.add(1).read());
            copy.assume_init()
        }
    }
}

impl Short {
    /// Returns `None` if the frame is too long.
    #[inline(always)]
    pub(super) fn new(bytes: &[u8], field: u16, start: u8) -> Option<Self> {
        let len = bytes.len();
        if len > BYTES {
            return None;
        }
        let meta = (len as u64) << 16 | u64::from(start) << 24 | u64::from(field) << 32;
        let mut words = [0, 0, 0, meta];
        let mut rest = bytes;
        let mut at = 0;
        while let Some((word, more)) = rest.split_first_chunk::<8>() {
            words[at] = u64::from_le_bytes(*word);
            rest = more;
            at += 1;
        }
        words[at] |= tail(rest);
        Some(Self(words.map(u64::to_le)))
    }

    #[inline(always)]
    fn meta(&self) -> u64 {
        u64::from_le(self.0[3])
    }

    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        usize::from((self.meta() >> 16) as u8)
    }

    /// Where the value of an only field starts.
    #[inline(always)]
    pub(super) fn start(&self) -> usize {
        usize::from((self.meta() >> 24) as u8)
    }

    #[inline(always)]
    pub(super) fn field(&self) -> u16 {
        (self.meta() >> 32) as u16
    }

    #[inline(always)]
    pub(super) fn bytes(&self) -> &[u8] {
        let len = self.len();
        debug_assert!(len <= BYTES);
        // SAFETY: the words have 32 initialized bytes, and the constructor
        // limits the length to fewer.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), len) }
    }
}

/// Up to 16 bytes as the low end of a block, read into registers. A longer
/// slice gives an undefined value.
#[inline(always)]
pub(super) fn block(bytes: &[u8]) -> u128 {
    match (bytes.first_chunk(), bytes.last_chunk()) {
        (Some(low), Some(high)) => {
            // As in `tail`, the two halves agree where they overlap.
            let high = u128::from(u64::from_le_bytes(*high));
            u128::from(u64::from_le_bytes(*low)) | high << ((8 * (bytes.len() - 8)) & 127)
        }
        _ => u128::from(tail(bytes)),
    }
}

/// Up to seven bytes as the low end of a word.
#[inline(always)]
fn tail(bytes: &[u8]) -> u64 {
    let n = bytes.len();
    if let (Some(low), Some(high)) = (bytes.first_chunk(), bytes.last_chunk()) {
        let high = u64::from(u32::from_le_bytes(*high));
        // The two halves agree where they overlap.
        return u64::from(u32::from_le_bytes(*low)) | high << (8 * (n - 4));
    }
    match *bytes {
        [] => 0,
        [a] => u64::from(a),
        [a, b] => u64::from(u16::from_le_bytes([a, b])),
        [a, b, c, ..] => u64::from(u16::from_le_bytes([a, b])) | u64::from(c) << 16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_frame_keeps_its_bytes_and_position() {
        let bytes: Vec<u8> = (100..200).collect();
        for n in 0..=BYTES {
            let wire: Box<[u8]> = bytes[..n].into();
            for (field, start) in [(u16::MAX, 0), (0, 2), (0x1234, 255)] {
                let short = Short::new(&wire, field, start).unwrap().clone();
                assert_eq!(short.bytes(), &*wire);
                assert_eq!(short.len(), n);
                assert_eq!((short.field(), short.start()), (field, usize::from(start)));
            }
        }
        assert!(Short::new(&bytes[..BYTES + 1], 0, 0).is_none());
    }
}
