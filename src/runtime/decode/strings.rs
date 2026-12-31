//! Collect repeated strings and bytes, including interleaved occurrences.
use super::{
    Arena, EMPTY_BYTES, FieldKind, MessagePtr, MiniField, ParseError, WIRE_LEN, consume_same_tag,
    read_string_bytes,
};
use crate::runtime::byte_run::{ArrayItems, ByteRun};
use std::collections::BTreeMap;
use std::ops::Range;

// A later tag can resume a repeated field. Keep the compact first run
// unchanged until then. Later spans refer only to this frame, which was
// checked to fit u32 before recording any offsets.
struct PendingBytes {
    index: usize,
    verify: bool,
    first: ByteRun,
    later: Vec<Range<u32>>,
}

impl PendingBytes {
    #[inline]
    fn push(&mut self, buf: &[u8], pos: &mut usize) -> Result<(), ParseError> {
        let value = read_string_bytes(buf, pos, self.verify)?;
        self.later.push((*pos - value.len()) as u32..*pos as u32);
        Ok(())
    }

    #[inline]
    fn append(&mut self, number: u32, buf: &[u8], pos: &mut usize) -> Result<(), ParseError> {
        loop {
            self.push(buf, pos)?;
            if !consume_same_tag(number, buf, pos) {
                return Ok(());
            }
        }
    }

    fn finish(self, buf: &[u8]) -> ByteRun {
        if self.later.is_empty() {
            return self.first;
        }
        if let Some(run) = self.first.gather_fixed(buf, &self.later) {
            return run;
        }
        let first = (0..self.first.len()).map(|i| self.first.get(i).expect("validated bytes"));
        let later = self
            .later
            .iter()
            .map(|span| &buf[span.start as usize..span.end as usize]);
        ByteRun::gathered(first.chain(later))
    }
}

// Most messages have at most one interleaved repeated byte field. Keep
// that run on the stack, with logarithmic lookup for arbitrary schemas.
#[derive(Default)]
pub(super) struct PendingRuns {
    first: Option<(u32, PendingBytes)>,
    rest: BTreeMap<u32, PendingBytes>,
}
impl PendingRuns {
    fn insert(&mut self, field: u32, run: PendingBytes) {
        if self.first.is_none() {
            self.first = Some((field, run));
        } else {
            self.rest.insert(field, run);
        }
    }
    pub(super) fn resume(
        &mut self,
        number: u32,
        buf: &[u8],
        pos: &mut usize,
    ) -> Result<bool, ParseError> {
        let Some(values) = self.get_mut(&number) else {
            return Ok(false);
        };
        values.append(number, buf, pos)?;
        // When two repeated fields interleave, keep both accumulators
        // borrowed. Each short key selects its destination in one pass.
        if self.rest.len() == 1 {
            let (first_number, first) = self.first.as_mut().expect("pending field");
            let (second_number, second) = self.rest.iter_mut().next().expect("one more field");
            let first_tag = (*first_number << 3) | WIRE_LEN;
            let second_tag = (*second_number << 3) | WIRE_LEN;
            while let Some(&tag @ 0..=127) = buf.get(*pos) {
                let values = if u32::from(tag) == first_tag {
                    &mut *first
                } else if u32::from(tag) == second_tag {
                    &mut *second
                } else {
                    break;
                };
                *pos += 1;
                values.push(buf, pos)?;
            }
            return Ok(true);
        }
        // Stay in the repeated-field loop while a short LEN tag selects
        // another pending run. Leave all other keys for the frame decoder.
        while let Some(&tag @ 0..=127) = buf.get(*pos) {
            if u32::from(tag & 7) != WIRE_LEN {
                break;
            }
            let next = u32::from(tag >> 3);
            let Some(values) = self.get_mut(&next) else {
                break;
            };
            *pos += 1;
            values.append(next, buf, pos)?;
        }
        Ok(true)
    }

    fn get_mut(&mut self, number: &u32) -> Option<&mut PendingBytes> {
        let (first, run) = self.first.as_mut()?;
        if *first == *number {
            Some(run)
        } else {
            self.rest.get_mut(number)
        }
    }
    pub(super) fn is_empty(&self) -> bool {
        self.first.is_none()
    }
    fn into_values(self) -> impl Iterator<Item = PendingBytes> {
        self.first
            .into_iter()
            .map(|(_, r)| r)
            .chain(self.rest.into_values())
    }
}

#[inline(never)]
pub(super) fn finish_bytes(
    ptr: MessagePtr<()>,
    table: &crate::runtime::MiniTable,
    arena: &Arena,
    pending: PendingRuns,
    buf: &[u8],
) {
    for values in pending.into_values() {
        let index = values.index;
        let raw = arena.alloc_array_storage(ArrayItems::parsed(values.finish(buf)));
        ptr.set_decoded_slot(index, &table.fields[index], FieldKind::Repeated(raw));
    }
}

// Match several complete empty values at a time. A partial block may
// still contain a valid prefix before an unrelated or malformed field.
fn empty_run(buf: &[u8], tag: u8) -> usize {
    const N: usize = crate::runtime::arena::BYTE_BLOCK;
    let pair = [tag, 0];
    let block = [pair; N];
    let full = buf
        .chunks_exact(N * 2)
        .take_while(|group| *group == block.as_flattened())
        .count()
        * N;
    full + buf[full * 2..]
        .chunks_exact(2)
        .take_while(|next| *next == pair)
        .count()
}

// The LEN prefix must match literally. An ASCII tag and one-byte
// length are UTF-8 boundaries, so adjacent payloads cannot complete an
// invalid string. Multi-byte lengths need individual validation because
// their high-bit bytes are not UTF-8 boundaries. Fall back on any error.
// Returns the header's length, the record's width and the number of records.
#[inline]
fn uniform_bytes(tag: u8, wire: &[u8], verify: bool) -> Option<(usize, usize, usize)> {
    let header = match wire {
        [t, len @ 0..=127, ..] if *t == tag => (2, usize::from(*len)),
        [t, lo @ 128..=255, hi @ 1..=127, ..] if *t == tag && !verify => {
            (3, usize::from(*lo & 127) | (usize::from(*hi) << 7))
        }
        _ => return None,
    };
    let (prefix, len) = header;
    let width = prefix + len;
    let n = if len == 0 {
        empty_run(wire, tag)
    } else if prefix == 2 {
        // Check four complete headers at a time. On the first short
        // or mixed block, resume one value at a time.
        let header = [tag, len as u8];
        let full = wire
            .chunks_exact(4 * width)
            .take_while(|block| (0..4).all(|i| block[i * width..][..2] == header))
            .count()
            * 4;
        full + wire[full * width..]
            .chunks_exact(width)
            .take_while(|chunk| chunk[..2] == header)
            .count()
    } else {
        wire.chunks_exact(width)
            .take_while(|chunk| chunk[..3] == wire[..3])
            .count()
    };
    let end = width * n;
    if n == 0 || wire.get(end) == Some(&tag) {
        return None;
    }
    let payload = &wire[prefix..end];
    if verify && len != 0 && simdutf8::basic::from_utf8(payload).is_err() {
        return None;
    }
    Some((prefix, width, n))
}

pub(super) fn decode_repeated_strings(
    ptr: MessagePtr<()>,
    field: (usize, &MiniField),
    verify: bool,
    buf: &[u8],
    pos: &mut usize,
    arena: &Arena,
    pending: Option<&mut PendingRuns>,
) -> Result<(), ParseError> {
    let (idx, field) = field;
    // SAFETY: the decoder owns the message and every live array during parsing.
    let existing = unsafe { ptr.get_array_at_index(idx as u32) };
    if existing.is_some() || buf.len() > u32::MAX as usize {
        let arr = existing.unwrap_or_else(|| arena.alloc_array());
        ptr.set_decoded_slot(idx, field, FieldKind::Repeated(arr));
        // SAFETY: string payloads do not recurse into the borrowed array.
        let mut items = unsafe { (*arr).items.borrow_mut() };
        return append_owned_strings(&mut items, arena, field.number, buf, pos, verify);
    }
    let mut run = ByteRun::EMPTY;
    let (result, any) = parse_byte_run(field.number, buf, pos, verify, &mut run);
    let run = any.then_some(run);
    // Verified records for one field are contiguous. Ordinary input
    // can resume the same run after a different field.
    let items = match (run, pending) {
        (Some(first), Some(pending))
            if result.is_ok() && *pos < buf.len() && field.oneof_group == 0 =>
        {
            pending.insert(
                field.number,
                PendingBytes {
                    index: idx,
                    first,
                    verify,
                    later: Vec::new(),
                },
            );
            return Ok(());
        }
        (Some(run), _) => ArrayItems::parsed(run),
        (None, _) => Vec::new().into(),
    };
    ptr.set_decoded_slot(
        idx,
        field,
        FieldKind::Repeated(arena.alloc_array_storage(items)),
    );
    result
}

// Decode one consecutive run. Publish only the successfully validated
// prefix on a malformed merge, even when the cursor advanced.
#[inline(never)]
pub(in crate::runtime) fn parse_byte_run(
    number: u32,
    buf: &[u8],
    pos: &mut usize,
    verify_utf8: bool,
    run: &mut ByteRun,
) -> (Result<(), ParseError>, bool) {
    let tag = (number << 3) | WIRE_LEN;
    if tag < 128 {
        let wire = &buf[*pos - 1..];
        if let Some((prefix, width, count)) = uniform_bytes(tag as u8, wire, verify_utf8) {
            let used = width * count;
            *pos += used - 1;
            ByteRun::fixed(&wire[..used], prefix, width, count).settle(run);
            return (Ok(()), true);
        }
    }
    // The first key has already been decoded and checked for overflow.
    // A nonzero key ends in a zero byte only if it was padded.
    let key_len = crate::wire::varint_len(u64::from(tag)) as usize;
    let start = *pos - key_len;
    let mut canonical = buf[*pos - 1] != 0;
    let mut previous = start;
    let mut cursor = *pos;
    let mut ranges = Vec::new();
    let mut small = [const { 0u8..0u8 }; 3];
    let mut n = 0;
    let result = loop {
        let payload = match read_string_bytes(buf, &mut cursor, verify_utf8) {
            Ok(value) => value,
            Err(error) => break Err(error),
        };
        // Each field has the same key. Both varints must be minimal.
        canonical &= cursor - previous - payload.len()
            == key_len + crate::wire::varint_len(payload.len() as u64) as usize;
        previous = cursor;
        let end = (cursor - start) as u32;
        let begin = end - payload.len() as u32;
        if n < small.len() && end <= u8::MAX as u32 {
            small[n] = begin as u8..end as u8;
            n += 1;
        } else {
            if ranges.is_empty() {
                ranges.extend(
                    small[..n]
                        .iter()
                        .map(|r| u32::from(r.start)..u32::from(r.end)),
                );
            }
            ranges.push(begin..end);
        }
        if !consume_same_tag(number, buf, &mut cursor) {
            break Ok(());
        }
    };
    *pos = cursor;
    let bytes = if ranges.is_empty() && n > 0 {
        Some(ByteRun::short(&buf[start..], small, n, canonical))
    } else {
        ByteRun::variable(
            &buf[start..],
            ranges,
            std::num::NonZeroU32::new(if canonical { number } else { 0 }),
        )
    };
    let any = bytes.is_some();
    if let Some(bytes) = bytes {
        bytes.settle(run);
    }
    (result, any)
}

// Merging into an existing array must keep its raw handle stable. These
// mutable slots own independent headers instead of offsets into this frame.
#[inline(never)]
fn append_owned_strings(
    items: &mut crate::runtime::list::Slots,
    arena: &Arena,
    number: u32,
    buf: &[u8],
    pos: &mut usize,
    verify_utf8: bool,
) -> Result<(), ParseError> {
    let tag = (number << 3) | WIRE_LEN;
    loop {
        let payload = read_string_bytes(buf, pos, verify_utf8)?;
        if payload.is_empty() {
            let more = if tag < 128 {
                empty_run(&buf[*pos..], tag as u8)
            } else {
                0
            };
            *pos += 2 * more;
            for _ in 0..=more {
                items.push(FieldKind::Bytes(&EMPTY_BYTES));
            }
        } else {
            items.push(FieldKind::Bytes(arena.alloc_bytes(payload.to_vec())));
        }
        if !consume_same_tag(number, buf, pos) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switched_runs_keep_validation_policy_and_completed_values() {
        // A third pending field selects the ordinary lookup loop. Both loops
        // must reject the same next value without publishing it.
        for numbers in [&[1, 2][..], &[2, 1], &[2, 3, 1]] {
            for suffix in [&[18, 1, 255][..], &[10, 2, 0], &[18, 128]] {
                let mut pending = PendingRuns::default();
                for &number in numbers {
                    pending.insert(
                        number,
                        PendingBytes {
                            index: number as usize - 1,
                            verify: number == 2,
                            first: ByteRun::fixed(&[(number as u8) * 8 + 2, 0], 2, 2, 1),
                            later: Vec::new(),
                        },
                    );
                }
                // Accept a padded length, an empty string and non-UTF8 bytes.
                let mut wire = vec![10, 0, 18, 0x81, 0, b'A', 18, 0, 10, 1, 255];
                wire.extend_from_slice(suffix);
                let mut pos = 1;
                assert!(pending.resume(1, &wire, &mut pos).is_err());
                let bytes = pending.get_mut(&1).unwrap();
                assert_eq!(bytes.later, [2..2, 10..11]);
                let strings = pending.get_mut(&2).unwrap();
                assert_eq!(strings.later, [5..6, 8..8]);
            }
        }
    }

    #[test]
    fn pending_runs_stop_at_unrelated_keys_and_validate_each_field() {
        for suffix in [&[8, 1][..], &[26, 0], &[0x8a, 0, 1, 42], &[0x80]] {
            let mut pending = PendingRuns::default();
            for (number, tag) in [(1, 10), (2, 18)] {
                pending.insert(
                    number,
                    PendingBytes {
                        index: number as usize - 1,
                        verify: number == 2,
                        first: ByteRun::fixed(&[tag, 0], 2, 2, 1),
                        later: Vec::new(),
                    },
                );
            }
            let mut buf = vec![10, 1, 255, 18, 1, 65, 10, 1, 254];
            let end = buf.len();
            buf.extend_from_slice(suffix);
            let mut pos = 1;
            assert!(pending.resume(1, &buf, &mut pos).unwrap());
            assert_eq!(pos, end);
            // This time the binary payload belongs to a UTF-8 field.
            pos = buf.len() + 1;
            buf.extend([18, 1, 255]);
            assert!(pending.resume(2, &buf, &mut pos).is_err());
            let mut runs = pending.into_values().map(|v| v.finish(&buf));
            assert_eq!(runs.next().unwrap().get(2), Some([254].as_slice()));
            assert_eq!(runs.next().unwrap().len(), 2);
        }
    }

    #[test]
    fn interleaved_records_rebuild_only_validated_headers_and_payloads() {
        for len in [0, 1, 17, 127, 128, 16_383] {
            let mut record = vec![10];
            crate::wire::encode_varint(&mut record, len as u64);
            let prefix = record.len();
            record.extend(std::iter::repeat_n(0xff, len));
            let mut pending = PendingBytes {
                index: 0,
                verify: false,
                first: ByteRun::fixed(&record, prefix, record.len(), 1),
                later: Vec::new(),
            };
            // A different field separates the first two values. Resume at
            // a padded tag and length, then stop at a malformed value.
            let mut input = vec![18, 1, 42, 0x8a, 0];
            let mut pos = input.len();
            let mut padded = record[1..prefix].to_vec();
            *padded.last_mut().unwrap() |= 128;
            input.extend(padded);
            input.push(0);
            input.extend(std::iter::repeat_n(0x80, len));
            input.extend([10, 2, 0]);
            assert!(pending.append(1, &input, &mut pos).is_err());
            let run = pending.finish(&input);
            let mut expected = record.clone();
            expected.extend_from_slice(&record[..prefix]);
            expected.extend(std::iter::repeat_n(0x80, len));
            assert_eq!(run.canonical(1), Some(expected.as_slice()));
            assert_eq!(run.canonical(2), None);
            assert_eq!(run.get(0), Some(&record[prefix..]));
            assert_eq!(run.get(1), Some(&expected[record.len() + prefix..]));
            assert_eq!(run.get(2), None);
        }
    }
}
