//! Public storage and allocation contracts for repeated fields.
#![allow(
    unsafe_code,
    reason = "the test allocator forwards unchanged requests to System"
)]

use pbrs::Repeated;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::ops::DerefMut;
use std::rc::Rc;

thread_local! {
    // Const TLS initialization does not allocate. Other harness threads do not
    // contribute to the current measurement.
    static ALLOCATIONS: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

struct CountingAllocator;

fn record_allocation(ptr: *mut u8, size: usize) {
    if !ptr.is_null() {
        ALLOCATIONS
            .try_with(|count| {
                if let Some((calls, bytes)) = count.get() {
                    count.set(Some((calls.saturating_add(1), bytes.saturating_add(size))));
                }
            })
            .unwrap_or(());
    }
}

// SAFETY: every operation forwards the caller's pointer and layout unchanged to
// System. Recording accesses only const-initialized TLS and does not allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: GlobalAlloc's caller supplies a valid allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        record_allocation(ptr, layout.size());
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: GlobalAlloc's caller supplies a valid allocation layout.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        record_allocation(ptr, layout.size());
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller supplies the live System allocation and its layout.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller supplies the live allocation, layout, and valid size.
        let ptr = unsafe { System.realloc(ptr, layout, new_size) };
        record_allocation(ptr, new_size);
        ptr
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

struct Disarm;

impl Drop for Disarm {
    fn drop(&mut self) {
        ALLOCATIONS.try_with(|count| count.set(None)).unwrap_or(());
    }
}

fn measure<R>(action: impl FnOnce() -> R) -> (R, usize) {
    let (result, calls, _) = measure_storage(action);
    (result, calls)
}

// Count each successful request, including the full new size on reallocation.
fn measure_storage<R>(action: impl FnOnce() -> R) -> (R, usize, usize) {
    ALLOCATIONS.with(|count| count.set(Some((0, 0))));
    let guard = Disarm;
    let result = action();
    let (calls, bytes) = ALLOCATIONS.with(|count| count.get().unwrap_or((usize::MAX, usize::MAX)));
    drop(guard);
    (result, calls, bytes)
}

#[cfg(feature = "conformance")]
#[test]
fn borrowing_an_absent_list_creates_it_on_the_first_write() -> Result<(), Box<dyn std::error::Error>>
{
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::prelude::*;

    let mut msg = TestAllTypesProto3::new();
    let ((), calls) = measure(|| {
        let mut ids = msg.repeated_int32_mut();
        assert!(ids.is_empty());
        assert_eq!(ids.iter().len(), 0);
        ids.extend(core::iter::empty::<i32>());
        ids.clear();
        msg.set_repeated_int32(Repeated::<i32>::new());
        assert!(msg.repeated_int32().is_empty());
    });
    assert_eq!(calls, 0);
    assert_eq!(msg, TestAllTypesProto3::new());
    assert!(msg.serialize()?.is_empty());

    // Each way to write to an absent list.
    type Ids<'a> = pbrs::RepeatedMut<'a, i32>;
    let writes: [fn(Ids<'_>); 6] = [
        |mut ids| {
            ids.push(1);
            ids.push(2);
        },
        |mut ids| ids.extend([1, 2]),
        |mut ids| {
            let mut again = ids.as_mut();
            again.push(1);
            ids.push(2);
        },
        |ids| ids.into_mut().extend([1, 2]),
        |mut ids| ids.copy_from(Repeated::from_vec(vec![1, 2]).as_view()),
        |mut ids| {
            ids.extend([3, 2]);
            ids.set(0, 1);
        },
    ];
    for (i, write) in writes.into_iter().enumerate() {
        let mut msg = TestAllTypesProto3::new();
        write(msg.repeated_int32_mut());
        assert!(msg.repeated_int32().iter().eq([1, 2]), "write {i}");
        // The list exists now, so a second borrow must keep it.
        msg.repeated_int32_mut().push(3);
        assert!(msg.repeated_int32().iter().eq([1, 2, 3]), "write {i}");
        assert_eq!(TestAllTypesProto3::parse(&msg.serialize()?)?, msg);
    }
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn borrowing_an_absent_map_creates_it_on_the_first_write() -> Result<(), Box<dyn std::error::Error>>
{
    use pbrs::gencode::TestAllTypesEditionUnstable;
    use pbrs::prelude::*;

    let mut msg = TestAllTypesEditionUnstable::new();
    let ((), calls) = measure(|| {
        let mut map = msg.map_int32_int32_mut();
        assert!(map.is_empty());
        assert_eq!(map.get(1), None);
        assert!(!map.remove(1));
        map.clear();
        msg.set_map_int32_int32(pbrs::Map::<i32, i32>::new());
        assert!(msg.map_int32_int32().is_empty());
    });
    assert_eq!(calls, 0);
    assert!(msg.serialize()?.is_empty());

    type Pairs<'a> = pbrs::MapMut<'a, i32, i32>;
    let writes: [fn(Pairs<'_>); 4] = [
        |mut map| assert!(map.insert(1, 2)),
        |mut map| map.extend([(1, 2)]),
        |mut map| assert!(map.as_mut().insert(1, 2)),
        |map| assert!(map.into_mut().insert(1, 2)),
    ];
    for (i, write) in writes.into_iter().enumerate() {
        let mut msg = TestAllTypesEditionUnstable::new();
        write(msg.map_int32_int32_mut());
        assert_eq!(msg.map_int32_int32().get(1), Some(2), "write {i}");
        assert!(msg.map_int32_int32_mut().insert(3, 4));
        assert_eq!(msg.map_int32_int32().len(), 2, "write {i}");
        assert_eq!(TestAllTypesEditionUnstable::parse(&msg.serialize()?)?, msg);
    }
    Ok(())
}

#[test]
fn a_short_list_costs_one_allocation() {
    let (list, calls) = measure(|| {
        let mut list = Repeated::new();
        for value in 0..4 {
            list.push(black_box(value));
        }
        list
    });
    assert_eq!((list.len(), calls), (4, 1));
}

#[cfg(feature = "conformance")]
#[test]
fn generated_small_payloads_avoid_backing_allocations() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::{BytesValue, NestedMessage, StringValue};
    use pbrs::prelude::*;
    use pbrs::rt::encode_len_field;

    let inline = size_of::<bytes::Bytes>() + 2;
    let string_inline = if cfg!(target_pointer_width = "64") {
        30
    } else {
        26
    };
    for n in 1..=inline.max(string_inline) + 1 {
        let payload = vec![b'x'; n];
        let mut wire = Vec::new();
        encode_len_field(&mut wire, 1, &payload);
        let (bytes, calls) = measure(|| BytesValue::parse(black_box(&wire)));
        assert_eq!(calls, usize::from(n > inline), "bytes length {n}");
        assert_eq!(bytes?.value(), payload);
        let (text, calls) = measure(|| StringValue::parse(black_box(&wire)));
        assert_eq!(calls, usize::from(n > string_inline), "string length {n}");
        assert_eq!(text?.value().as_bytes(), payload);

        let mut child = Vec::new();
        encode_len_field(&mut child, 15, &payload); // TestAllTypesProto3.optional_bytes
        wire.clear();
        encode_len_field(&mut wire, 2, &child); // NestedMessage.corecursive
        let (parsed, calls) = measure(|| NestedMessage::parse(black_box(&wire)));
        assert_eq!(
            calls,
            1 + usize::from(child.len() > inline),
            "child length {n}"
        );
        let parsed = parsed?;
        assert_eq!(parsed.corecursive().optional_bytes(), payload);
        assert_eq!(parsed.serialize()?, wire);
    }
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn replacing_generated_children_preserves_presence_and_reuses_storage()
-> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::{NestedMessage, TestAllTypesProto3 as Message};
    use pbrs::prelude::*;

    let mut old = Message::new();
    old.optional_nested_message_mut().set_a(7);
    old.optional_int32_wrapper_mut().set_value(9);
    old.set_oneof_uint32(1);
    let wire = old.serialize()?;
    for touch in [false, true] {
        let mut msg = Message::parse_bytes(wire.clone().into())?;
        if touch {
            assert_eq!(msg.optional_nested_message().a(), 7);
            assert_eq!(msg.optional_int32_wrapper().value(), 9);
        }
        assert_eq!(msg.serialize()?, wire);
        let mut child = NestedMessage::new();
        child.set_a(128);
        let mut cold = old.optional_int32_wrapper().to_owned();
        cold.set_value(256);
        let (_, calls) = measure(|| {
            msg.set_optional_nested_message(child);
            msg.set_optional_int32_wrapper(cold);
        });
        assert_eq!(calls, 0, "replacement needs no new child boxes");
        msg.set_oneof_nested_message(NestedMessage::new());
        let updated = Message::parse(&msg.serialize()?)?;
        assert!(!updated.has_oneof_uint32());
        assert!(updated.has_oneof_nested_message());
        assert_eq!(updated.optional_nested_message().a(), 128);
        assert_eq!(updated.optional_int32_wrapper().value(), 256);

        let (_, calls) = measure(|| msg.set_optional_nested_message(NestedMessage::new()));
        assert_eq!(calls, 0);
        let cleared = Message::parse(&msg.serialize()?)?;
        assert!(cleared.has_optional_nested_message());
        assert_eq!(cleared.optional_nested_message().a(), 0);
    }
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn merging_implicit_scalars_does_not_allocate_wire_storage() {
    use pbrs::gencode::Timestamp;
    use pbrs::prelude::*;

    let mut dst = Timestamp::new();
    dst.set_seconds(1);
    dst.set_nanos(42);
    let mut src = Timestamp::new();
    src.set_seconds(300);
    let before = dst.serialized_len();
    let (_, calls) = measure(|| black_box(&mut dst).merge_from(black_box(&src).as_view()));
    assert_eq!((dst.seconds(), dst.nanos()), (300, 42));
    assert_eq!(dst.serialized_len(), before + 1);
    assert_eq!(calls, 0);
}

#[test]
fn empty_mutable_slices_do_not_allocate() {
    let (control, allocations) = measure(|| black_box(Vec::<u64>::with_capacity(37)));
    assert!(
        allocations > 0,
        "allocator positive control must observe a request"
    );
    drop(control);

    let mut values = Repeated::<u64>::new();
    let (len, allocations) = measure(|| black_box(values.as_mut_slice()).len());
    assert_eq!(len, 0);
    assert_eq!(allocations, 0, "fresh empty as_mut_slice must not allocate");
    let (len, allocations) = measure(|| black_box(values.deref_mut()).len());
    assert_eq!(len, 0);
    assert_eq!(allocations, 0, "empty DerefMut must not allocate");

    values.push(7);
    values.clear();
    let (len, allocations) = measure(|| black_box(values.as_mut_slice()).len());
    assert_eq!(len, 0);
    assert_eq!(
        allocations, 0,
        "cleared empty as_mut_slice must not allocate"
    );

    let mut zst = Repeated::<()>::new();
    let (len, allocations) = measure(|| black_box(zst.as_mut_slice()).len());
    assert_eq!((len, allocations), (0, 0));
    zst.push(());
    let (len, allocations) = measure(|| black_box(zst.as_mut_slice()).len());
    assert_eq!((len, allocations), (1, 0));

    #[repr(align(256))]
    struct Aligned;
    let mut aligned = Repeated::<Aligned>::new();
    let (alignment, allocations) = measure(|| {
        let slice = black_box(aligned.as_mut_slice());
        slice.as_ptr().align_offset(std::mem::align_of::<Aligned>())
    });
    assert_eq!((alignment, allocations), (0, 0));
}

#[test]
fn mutable_slices_preserve_buffers_and_reserved_capacity() {
    let mut original = Vec::with_capacity(23);
    original.extend([3_u64, 5, 7]);
    let ptr = original.as_ptr();
    let capacity = original.capacity();
    let mut values = Repeated::from_vec(original);
    let (_, allocations) = measure(|| {
        for value in black_box(values.as_mut_slice()) {
            *value += 1;
        }
    });
    assert_eq!(allocations, 0);
    assert_eq!(values.as_slice(), &[4, 6, 8]);
    let original = values.into_vec();
    assert_eq!(original.as_ptr(), ptr);
    assert_eq!(original.capacity(), capacity);

    let mut reserved = Repeated::<u64>::new();
    reserved.reserve(23);
    let (ptr, allocations) = measure(|| black_box(reserved.as_mut_slice()).as_ptr());
    assert_eq!(allocations, 0);
    assert!(reserved.is_empty());
    let (_, allocations) = measure(|| reserved.push(11));
    assert_eq!(
        allocations, 0,
        "empty slice must retain the reserved buffer"
    );
    assert_eq!(reserved.as_slice().as_ptr(), ptr);
    let original = reserved.into_vec();
    assert!(original.capacity() >= 23);
    assert_eq!(original.as_ptr(), ptr);
}

#[test]
fn aligned_values_are_mutated_cloned_and_dropped_once() {
    #[derive(Clone)]
    #[repr(align(128))]
    struct Element {
        value: u64,
        drops: Rc<Cell<usize>>,
    }

    impl Drop for Element {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }

    let drops = Rc::new(Cell::new(0));
    let mut values = Repeated::from_vec(vec![
        Element {
            value: 1,
            drops: Rc::clone(&drops),
        },
        Element {
            value: 2,
            drops: Rc::clone(&drops),
        },
    ]);
    let ptr = values.as_slice().as_ptr();
    let (_, allocations) = measure(|| {
        for value in values.as_mut_slice() {
            value.value += 10;
        }
    });
    assert_eq!(allocations, 0);
    assert_eq!(values.as_slice().as_ptr(), ptr);
    assert_eq!(ptr.align_offset(std::mem::align_of::<Element>()), 0);
    let cloned = values.clone();
    values.clear();
    assert_eq!(drops.get(), 2);
    assert_eq!(
        cloned.iter().map(|value| value.value).collect::<Vec<_>>(),
        [11, 12]
    );
    drop(cloned);
    assert_eq!(drops.get(), 4);
}

#[test]
fn copy_from_replaces_values_with_at_most_one_growth() {
    let source: Repeated<u64> = (0..256).collect();
    let mut dest = Repeated::from_vec(vec![8_u64, 9, 10]);
    let (_, allocations) = measure(|| dest.as_mut().copy_from(source.as_view()));
    assert!(allocations <= 1, "copy grew {allocations} times");
    assert_eq!(dest.as_slice(), source.as_slice());
    let (_, allocations) = measure(|| dest.as_mut().copy_from(source.as_view()));
    assert_eq!(allocations, 0);
    assert_eq!(dest.as_slice(), source.as_slice());
}

#[test]
fn exact_size_extend_grows_at_most_once_and_preserves_the_prefix() {
    let mut values = Repeated::from_vec(vec![2_u64, 3, 5]);
    let batch: Vec<_> = (10..266).collect();
    let (_, allocations) = measure(|| values.as_mut().extend(black_box(&batch).iter().copied()));
    assert_eq!(&values[..3], &[2, 3, 5]);
    assert_eq!(&values[3..], batch.as_slice());
    assert!(
        allocations <= 1,
        "appending a known batch requested {allocations} allocations"
    );
}

#[test]
fn extend_reuses_spare_capacity_and_accepts_unknown_lengths() {
    let mut values = Vec::with_capacity(32);
    values.push(7_i32);
    let mut field = pbrs::RepeatedMut::from_vec(&mut values);
    let (_, allocations) = measure(|| {
        field.extend(std::iter::empty::<i32>());
        field.extend(0..4);
        field.extend((4..10).filter(|v| v % 2 == 0));
    });
    assert_eq!(allocations, 0);
    assert_eq!(values, [7, 0, 1, 2, 3, 4, 6, 8]);
}

#[test]
fn packed_from_repeated_reuses_spare_capacity_after_encoding() {
    use pbrs::rt::PackedFx32;

    let mut input = Vec::with_capacity(4);
    input.extend([1, 2]);
    let mut field = PackedFx32::from_repeated(Repeated::from_vec(input));
    assert_eq!(
        field.packed_bytes(),
        Some([1, 0, 0, 0, 2, 0, 0, 0].as_slice())
    );

    let ((), requests) = measure(|| black_box(&mut field).push(3));
    assert_eq!(requests, 0);
    assert_eq!(
        field.packed_bytes(),
        Some([1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0].as_slice())
    );

    let (empty, requests) = measure(|| PackedFx32::from_repeated(black_box(Repeated::new())));
    assert_eq!(requests, 0);
    assert_eq!(empty.packed_bytes(), None);
}

#[cfg(pbrs_std)]
#[test]
fn wire_append_reuses_the_field_and_caller_storage_after_encoding() -> Result<(), pbrs::ParseError>
{
    use pbrs::rt::{Bytes, PackedI64, Wire};
    use std::sync::Arc;

    let mut input = Vec::with_capacity(8);
    input.push(7);
    let storage = input.as_ptr();
    let mut ids = PackedI64::from_repeated(Repeated::from_vec(input));
    assert_eq!(ids.packed_bytes(), Some([7].as_slice()));
    assert!(ids.append_wire(Wire::from_slice(&[0x80])).is_err());
    assert_eq!(ids.packed_bytes(), Some([7].as_slice()));

    // Count only the merge. The second value has a non-minimal encoding.
    let owner: Arc<[u8]> = [0x80, 1, 0x83, 0].into();
    let original = Arc::downgrade(&owner);
    let wire = Wire::from_bytes(Bytes::from_owner(owner));
    let (result, requests, bytes) = measure_storage(|| black_box(&mut ids).append_wire(wire));
    result?;
    assert!(original.upgrade().is_none());
    assert_eq!(ids.iter().as_slice().as_ptr(), storage);
    assert!(ids.iter().copied().eq([7, 128, 3]));
    assert_eq!(ids.packed_bytes(), Some([7, 0x80, 1, 3].as_slice()));
    assert_eq!((requests, bytes), (0, 0));

    let next = Wire::from_slice(&[4]);
    let (result, requests) = measure(|| black_box(&mut ids).append_wire(next));
    result?;
    assert_eq!(requests, 0);
    assert_eq!(ids.packed_bytes(), Some([7, 0x80, 1, 3, 4].as_slice()));
    Ok(())
}

#[cfg(pbrs_std)]
#[test]
fn slice_append_reuses_decoded_storage_after_encoding() -> Result<(), pbrs::ParseError> {
    use pbrs::rt::{PackedFx32, PackedU32};

    let mut fixed = PackedFx32::new();
    fixed.reserve(8);
    fixed.push(1);
    assert_eq!(fixed.packed_bytes(), Some([1, 0, 0, 0].as_slice()));
    let (result, requests) = measure(|| black_box(&mut fixed).append_bytes(&[2, 0, 0, 0]));
    result?;
    assert_eq!(requests, 0);
    assert_eq!(
        fixed.packed_bytes(),
        Some([1, 0, 0, 0, 2, 0, 0, 0].as_slice())
    );

    let mut ids = PackedU32::new();
    ids.reserve(8);
    ids.push(1);
    assert_eq!(ids.packed_bytes(), Some([1].as_slice()));
    assert!(ids.append_bytes(&[0x80]).is_err());
    assert_eq!(ids.packed_bytes(), Some([1].as_slice()));
    let (result, requests) = measure(|| black_box(&mut ids).append_bytes(&[0x80, 1]));
    result?;
    assert_eq!(requests, 0);
    assert_eq!(ids.packed_bytes(), Some([1, 0x80, 1].as_slice()));
    ids.as_mut().clear();
    let (result, requests) = measure(|| black_box(&mut ids).append_bytes(&[3]));
    result?;
    assert_eq!(requests, 0);
    assert_eq!(ids.packed_bytes(), Some([3].as_slice()));
    Ok(())
}

#[cfg(pbrs_std)]
#[test]
fn packed_split_growth_stays_bounded_at_four_and_five_values() -> Result<(), pbrs::ParseError> {
    use pbrs::rt::{PackedI64, Wire};

    // Equal byte counts can encode different numbers of values.
    let two = [7, 0x80, 1].as_slice();
    let three = [1, 2, 3].as_slice();
    for use_wire in [false, true] {
        for (first, second, expected) in [
            (two, two, &[7, 128, 7, 128][..]),
            (two, three, &[7, 128, 1, 2, 3]),
            (three, two, &[1, 2, 3, 7, 128]),
            (three, &[0x82, 0, 3], &[1, 2, 3, 2, 3]),
            (&[7], &[1, 2, 3, 4], &[7, 1, 2, 3, 4]),
            (&[7], &[1, 2, 0x83, 0], &[7, 1, 2, 3]),
        ] {
            let mut ids = PackedI64::new();
            ids.append_bytes(first)?;
            ids.append_bytes(&[])?;
            assert!(ids.append_wire(Wire::from_slice(&[0x80])).is_err());
            let (result, requests, bytes) = if use_wire {
                let wire = Wire::from_slice(second);
                measure_storage(|| ids.append_wire(wire))
            } else {
                measure_storage(|| ids.append_bytes(second))
            };
            result?;
            assert!(ids.iter().eq(expected));
            if expected.len() == 4 {
                assert!(
                    requests <= 1 && bytes <= 32,
                    "{requests} requests, {bytes} bytes"
                );
            } else {
                assert!(
                    requests <= 2 && bytes <= 96,
                    "{requests} requests, {bytes} bytes"
                );
            }
        }
    }
    Ok(())
}

#[cfg(pbrs_std)]
#[test]
fn packed_split_growth_with_a_known_count() -> Result<(), pbrs::ParseError> {
    use pbrs::rt::PackedI64;

    for count in [0, 5] {
        // Include field setup, the reservation and the first complete read.
        let (result, requests, bytes) = measure_storage(|| {
            let mut ids = PackedI64::new();
            ids.reserve(count);
            ids.append_bytes(&[7, 0x80, 1])?;
            ids.append_bytes(&[1, 2, 3])?;
            Ok::<_, pbrs::ParseError>(ids.iter().copied().eq([7, 128, 1, 2, 3]))
        });
        assert!(result?);
        eprintln!("reserved {count} slots: {requests} requests, {bytes} bytes");
        assert!(requests <= if count == 0 { 4 } else { 2 });
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_split_growth_respects_payload_boundaries() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::{Parse, Serialize};

    // Two field 76 payloads. The second starts with a non-minimal 2.
    let wire = [0xe2, 4, 3, 1, 2, 3, 0xe2, 4, 3, 0x82, 0, 3];
    for msg in [
        TestAllTypesProto3::parse(&wire)?,
        TestAllTypesProto3::parse_bytes(wire.to_vec().into())?,
    ] {
        assert!(msg.packed_int64().iter().eq([1, 2, 3, 2, 3]));
        assert_eq!(msg.serialize().unwrap(), [0xe2, 4, 5, 1, 2, 3, 2, 3]);
    }
    // The 1 in the next run cannot finish the truncated varint.
    let bad = [0xe2, 4, 3, 1, 2, 0x80, 0xe2, 4, 3, 1, 2, 3];
    assert!(TestAllTypesProto3::parse(&bad).is_err());
    assert!(TestAllTypesProto3::parse_bytes(bad.to_vec().into()).is_err());
    Ok(())
}

#[test]
fn edited_packed_uint32_publishes_one_encoding_across_readers() {
    use pbrs::rt::{Bytes, PackedU32, Wire};
    use std::sync::Barrier;

    for n in 14..=18 {
        // Start with an overlong 1. Appending 99 gives n bytes of canonical output.
        let mut payload = vec![0x81, 0];
        payload.extend([0x80, 1].repeat((n - 2) / 2));
        if n % 2 == 1 {
            payload.push(7);
        }
        let mut expected = vec![1];
        expected.extend_from_slice(&payload[2..]);
        let owner = Bytes::copy_from_slice(&payload);
        for input in [Wire::from_slice(&payload), Wire::from_bytes(owner.clone())] {
            let mut field = PackedU32::new();
            field.append_wire(input).unwrap();
            assert_eq!(field.packed_bytes().unwrap(), expected);
            let mut edited = field.clone();
            edited.push(99);
            let mut output = expected.clone();
            output.push(99);
            assert_eq!(output.len(), n);

            // Race publication after the edit, then read again after worker exit.
            let ready = Barrier::new(3);
            std::thread::scope(|scope| {
                for _ in 0..2 {
                    scope.spawn(|| {
                        ready.wait();
                        assert_eq!(edited.packed_bytes().unwrap(), output);
                    });
                }
                ready.wait();
                assert_eq!(edited.iter().last(), Some(&99));
            });
            let (cached, requests) = measure(|| black_box(&edited).packed_bytes().unwrap());
            assert_eq!(requests, 0);
            assert_eq!(cached, output);
            edited.append_bytes(&[0x82, 0]).unwrap();
            output.push(2);
            assert_eq!(edited.packed_bytes().unwrap(), output);
            assert_eq!(field.packed_bytes().unwrap(), expected);
            assert_eq!(owner.as_ref(), payload.as_slice());
        }
    }
}

#[test]
fn packed_uint32_reservation_matches_scalar_growth_across_edits() {
    use pbrs::rt::{PackedCodec, VarintU32, encode_varint};

    let compare = |values: &[u32], capacity, prefix| {
        let mut scalar = Vec::with_capacity(capacity);
        scalar.resize(prefix, 42);
        let mut out = Vec::with_capacity(capacity);
        out.resize(prefix, 42);
        let mut initial = 0;
        for (i, run) in [values, &[u32::MAX, 128, 0]].into_iter().enumerate() {
            let ((), ordinary, requested) = measure_storage(|| {
                for &v in run {
                    encode_varint(&mut scalar, u64::from(v));
                }
            });
            let ((), calls, bytes) =
                measure_storage(|| VarintU32::encode(black_box(run), &mut out));
            assert_eq!(out, scalar);
            assert_eq!(out.capacity(), scalar.capacity());
            assert!(calls <= ordinary && bytes <= requested);
            if i == 0 {
                initial = calls;
            }
        }
        initial
    };

    // Every combination of one- and two-byte counts followed by a short edit.
    for n in 0..=8 {
        for mask in 0..(1 << n) {
            let mut values: Vec<u32> = (0..n)
                .map(|i| if mask & (1 << i) == 0 { 127 } else { 128 })
                .collect();
            values.push(99);
            assert_eq!(compare(&values, 0, 0), 1, "{values:?}");
        }
    }
    for n in [0, 1, 2, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 4097] {
        for wide in [0, 127, 128, 16383, 16384, 1 << 21, 1 << 28, u32::MAX] {
            let values: Vec<_> = [wide, 0, 128, 16384, u32::MAX]
                .into_iter()
                .cycle()
                .take(n)
                .collect();
            for (capacity, prefix) in [(0, 0), (5, 0), (5, 4), (17, 0), (17, 1)] {
                compare(&values, capacity, prefix);
            }
        }
    }
}

#[test]
fn short_uint32_counts_allocate_once_at_the_fifth_value() {
    use pbrs::rt::{PackedCodec, VarintU32};
    for n in 4..=8 {
        for mask in 0..(1_u16 << n) {
            let mut payload = Vec::new();
            let mut original = Vec::new();
            for idx in 0..n {
                let value = if mask & (1 << idx) == 0 { 7 } else { 149 };
                original.push(value);
            }
            VarintU32::encode(&original, &mut payload);
            if payload.len() > 8 {
                continue;
            }
            let mut values = Vec::new();
            let (status, requests, bytes) =
                measure_storage(|| VarintU32::decode(black_box(&payload), &mut values));
            assert!(status.is_ok());
            assert_eq!(values, original);
            assert_eq!(requests, 1, "{payload:?}");
            assert_eq!(bytes, if n == 4 { 16 } else { 32 });
        }
    }
}

#[test]
fn packed_uint32_short_counts_grow_once_and_preserve_split_edits() {
    use pbrs::rt::{PackedCodec, VarintU32};
    // Four two-byte values alone only need four slots. A complete
    // fifth value takes the vector to eight slots even when overlong.
    let prefix = [0x80, 1, 0x81, 1, 0x82, 1, 0x83, 1];
    for (tail, extra) in [
        (&[][..], &[][..]),
        (&[4], &[4]),
        (&[0x84, 0], &[4]),
        (&[4, 5, 6, 7], &[4, 5, 6, 7]),
        (&[0x80], &[]),
    ] {
        let wire = [prefix.as_slice(), tail].concat();
        let mut out = Vec::new();
        let (status, requests, bytes) =
            measure_storage(|| VarintU32::decode(black_box(&wire), &mut out));
        assert_eq!(status.is_err(), tail == [0x80]);
        let mut expected = vec![128, 129, 130, 131];
        expected.extend_from_slice(extra);
        assert_eq!(out, expected);
        assert_eq!(requests, 1);
        assert!(bytes <= expected.len().next_power_of_two() * size_of::<u32>());
        VarintU32::decode(&prefix, &mut out).unwrap();
        out.push(99);
        expected.extend([128, 129, 130, 131, 99]);
        assert_eq!(out, expected);
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_uint32_generated_first_read_and_edit() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::{Parse, Serialize};

    // Field 77 ends with a non-minimal 4.
    let wire = [0xea, 4, 10, 0x80, 1, 0x81, 1, 0x82, 1, 0x83, 1, 0x84, 0];
    let owner = pbrs::rt::Bytes::copy_from_slice(&wire);
    for mut message in [
        TestAllTypesProto3::parse(&wire)?,
        TestAllTypesProto3::parse_bytes(owner.clone())?,
    ] {
        let (ok, calls) = measure(|| message.packed_uint32().iter().eq([128, 129, 130, 131, 4]));
        assert!(ok);
        assert_eq!(calls, 1);
        let ((), calls) = measure(|| message.packed_uint32_mut().push(7));
        assert_eq!(calls, 0);
        assert_eq!(
            message.serialize().unwrap(),
            [0xea, 4, 10, 0x80, 1, 0x81, 1, 0x82, 1, 0x83, 1, 4, 7]
        );
    }
    assert_eq!(owner.as_ref(), wire);
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_uint32_forwarding_keeps_canonical_bytes_until_an_edit() {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    // Field 77 includes a zero after a multibyte value and the largest uint32.
    let input = [0xea, 4, 10, 7, 0x80, 1, 0, 0xff, 0xff, 0xff, 0xff, 15, 1];
    let owner = Bytes::copy_from_slice(&input);
    for mut msg in [
        Message::parse(&input).unwrap(),
        Message::parse_bytes(owner.clone()).unwrap(),
    ] {
        let mut dst = Vec::with_capacity(input.len());
        for _ in 0..2 {
            dst.clear();
            let ((), requests) = measure(|| black_box(&msg).encode(&mut dst).unwrap());
            assert_eq!(dst, input);
            assert_eq!(requests, 0);
        }
        assert!(msg.packed_uint32().iter().eq([7, 128, 0, u32::MAX, 1]));
        assert_eq!(msg.serialize().unwrap(), input);
        msg.packed_uint32_mut().push(99);
        let mut expected = input.to_vec();
        expected[2] += 1;
        expected.push(99);
        assert_eq!(msg.serialize().unwrap(), expected);
    }
    assert_eq!(owner.as_ref(), input);
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_uint64_and_zigzag_forward_without_scratch_allocations() {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::{Parse, Serialize};

    let counters = [0, 127, 128, u64::MAX];
    let deltas32 = [i32::MIN, -1, 0, 1, i32::MAX];
    let deltas64 = [i64::MIN, -1, 0, 1, i64::MAX];
    let mut source = Message::new();
    source.set_packed_uint64(counters);
    source.set_packed_sint32(deltas32);
    source.set_packed_sint64(deltas64);
    let wire = source.serialize().unwrap();
    for msg in [
        Message::parse(&wire).unwrap(),
        Message::parse_bytes(wire.clone().into()).unwrap(),
    ] {
        let mut out = Vec::with_capacity(wire.len());
        let ((), calls) = measure(|| black_box(&msg).encode(&mut out).unwrap());
        assert_eq!(out, wire);
        assert_eq!(calls, 0);
        assert!(msg.packed_uint64().iter().eq(counters));
        assert!(msg.packed_sint32().iter().eq(deltas32));
        assert!(msg.packed_sint64().iter().eq(deltas64));
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_uint32_normalizes_before_forwarding_split_and_wide_values() {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    // 1 (overlong), 2^32 (minimal), u64::MAX, and 7.
    let mut input = vec![0xea, 4, 18, 0x81, 0, 0x80, 0x80, 0x80, 0x80, 16];
    input.extend([0xff; 9]);
    input.extend([1, 7]);
    let mut split = input.clone();
    split[2] = 7;
    split.splice(10..10, [0xea, 4, 11]);
    let expected = [0xea, 4, 8, 1, 0, 0xff, 0xff, 0xff, 0xff, 15, 7];
    for bytes in [input, split] {
        let shared = Bytes::copy_from_slice(&bytes);
        for msg in [
            Message::parse(&bytes).unwrap(),
            Message::parse_bytes(shared).unwrap(),
        ] {
            assert_eq!(msg.serialize().unwrap(), expected);
            assert!(msg.packed_uint32().iter().eq([1, 0, u32::MAX, 7]));
            assert_eq!(msg.serialize().unwrap(), expected);
        }
    }
    // Two payloads cannot complete each other's unfinished varints.
    assert!(Message::parse(&[0xea, 4, 1, 0x80, 0xea, 4, 1, 1]).is_err());
}

#[test]
fn packed_short_first_read_leaves_room_for_edits() {
    use pbrs::rt::{PackedCodec, VarintI32};

    let ids = [0, 1, 127, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    for count in 8..=15 {
        let mut out = Vec::new();
        let (status, calls, bytes) =
            measure_storage(|| VarintI32::decode(black_box(&ids[..count]), &mut out));
        status.unwrap();
        assert_eq!(
            out,
            ids[..count]
                .iter()
                .copied()
                .map(i32::from)
                .collect::<Vec<_>>()
        );
        assert_eq!(calls, 1, "{count} one-byte IDs requested {bytes} bytes");
        assert!(bytes <= count.next_power_of_two() * size_of::<i32>());
        if count > 8 {
            let ((), edits) = measure(|| out.push(99));
            assert_eq!(edits, 0);
        }
    }

    // Match scalar growth even across field splits and a final edit.
    // Reserving just nine slots could grow to 18 then 36, costing more.
    for (first, second) in [(8, 9), (9, 9), (15, 0)] {
        for capacity in [0, 5, 19] {
            let mut expected = Vec::with_capacity(capacity);
            let ((), pushes, push_bytes) = measure_storage(|| {
                for &id in ids[..first].iter().chain(&ids[..second]) {
                    expected.push(i32::from(id));
                }
                expected.push(99);
            });
            let mut out = Vec::with_capacity(capacity);
            let ((), calls, bytes) = measure_storage(|| {
                VarintI32::decode(black_box(&ids[..first]), &mut out).unwrap();
                VarintI32::decode(black_box(&ids[..second]), &mut out).unwrap();
                out.push(99);
            });
            assert_eq!(out, expected);
            assert!(calls <= pushes && bytes <= push_bytes);
        }
    }
}

#[test]
fn packed_short_read_checks_each_continuation_bit() {
    use pbrs::rt::{PackedCodec, VarintI32};

    for n in 7..=17 {
        for pos in 0..n {
            let mut wire = vec![1; n];
            wire[pos] = 0x80;
            let mut expected = vec![1; pos];
            if pos + 1 < n {
                expected.push(128);
                expected.resize(n - 1, 1);
            }
            let mut out = Vec::new();
            let status = VarintI32::decode(&wire, &mut out);
            assert_eq!(status.is_err(), pos + 1 == n);
            assert_eq!(out, expected);
        }
    }

    let mut out = Vec::new();
    let (status, calls) = measure(|| VarintI32::decode(black_box(&[0xff; 15]), &mut out));
    assert!(status.is_err() && out.is_empty());
    assert_eq!(calls, 0);
}

#[test]
fn packed_mixed_short_read_matches_scalar_growth_through_an_edit() {
    use pbrs::rt::{PackedCodec, VarintI32, decode_varint};

    // Cover every continuation pattern after eight complete one-byte IDs.
    for tail in 1..=7 {
        for mask in 0..(1 << tail) {
            let mut wire: Vec<u8> = (1..=8).collect();
            wire.extend((0..tail).map(|i| if mask & (1 << i) != 0 { 0x81 } else { 1 }));
            for capacity in [0, 5, 17] {
                let mut expected = Vec::with_capacity(capacity);
                let mut out = Vec::with_capacity(capacity);
                if capacity != 0 {
                    expected.push(-1);
                    out.push(-1);
                }
                let (scalar, pushes, push_bytes) = measure_storage(|| {
                    let mut pos = 0;
                    while pos < wire.len() {
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "protobuf int32 keeps the low 32 bits of longer varints"
                        )]
                        let value = decode_varint(&wire, &mut pos)? as i32;
                        expected.push(value);
                    }
                    Ok::<_, pbrs::ParseError>(())
                });
                let (status, calls, bytes) =
                    measure_storage(|| VarintI32::decode(black_box(&wire), &mut out));
                assert_eq!(status, scalar);
                assert_eq!(out, expected);
                assert!(calls <= pushes && bytes <= push_bytes);
                if capacity == 0 && status.is_ok() {
                    assert_eq!(calls, 1, "short run {wire:?} requested {bytes} bytes");
                    assert!(bytes <= 16 * size_of::<i32>());
                    let ((), edits) = measure(|| out.push(99));
                    assert_eq!(edits, 0);
                }
            }
        }
    }
}

#[test]
fn packed_int32_first_write_sizes_one_byte_values_once() {
    use pbrs::rt::{PackedCodec, PackedI32, VarintI32};

    for len in [9, 15, 16, 17, 31, 32, 65, 128, 513] {
        let ids: Vec<i32> = (0..len).map(|i| i % 128).collect();
        let expected: Vec<u8> = ids.iter().map(|&v| u8::try_from(v).unwrap()).collect();
        let mut out = Vec::new();
        let ((), calls, bytes) = measure_storage(|| VarintI32::encode(black_box(&ids), &mut out));
        assert_eq!(out, expected);
        assert_eq!(
            calls, 1,
            "encoding {len} one-byte IDs requested {bytes} bytes"
        );
        assert!(bytes <= ids.len().next_power_of_two());

        let mut field = PackedI32::new();
        field.append_bytes(&expected).unwrap();
        assert_eq!(field.packed_bytes(), Some(expected.as_slice()));
        let ((), calls) = measure(|| assert_eq!(field.packed_bytes(), Some(expected.as_slice())));
        assert_eq!(calls, 0);
        let mut clone = field.clone();
        clone.push(128);
        out.extend_from_slice(&[0x80, 1]);
        assert_eq!(clone.packed_bytes(), Some(out.as_slice()));
        assert_eq!(field.packed_bytes(), Some(expected.as_slice()));
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_int32_forwarding_allocates_only_the_output() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    let mut small = vec![0xda, 4, 16]; // packed_int32, 16 payload bytes
    small.extend(1..=16);
    let mut negative = vec![0xda, 4, 0xa0, 1]; // 160 payload bytes
    for _ in 0..16 {
        negative.extend_from_slice(&[0xff; 9]);
        negative.push(1); // -1
    }
    let mut short = vec![0xda, 4, 9];
    short.extend([127; 9]);
    let mut mixed = vec![0xda, 4, 10];
    mixed.extend(1..=8);
    mixed.extend([0x80, 1]); // 128
    let mut signed = vec![0xda, 4, 10];
    signed.extend([0xff; 9]);
    signed.push(1); // -1, with its canonical sign extension
    // The same storage backs open enum values, including unknown numbers.
    let enumeration = vec![0xc2, 5, 4, 1, 0x80, 1, 0]; // packed_nested_enum
    for input in [mixed, short, small, signed, negative, enumeration] {
        for message in [
            Message::parse(&input)?,
            Message::parse_bytes(Bytes::copy_from_slice(&input))?,
        ] {
            let (first, requests) = measure(|| black_box(&message).serialize());
            assert_eq!(first?, input);
            assert_eq!(requests, 1, "the first write only needs the output");
            let (second, requests) = measure(|| black_box(&message).serialize());
            let mut output = second?;
            assert_eq!(output, input);
            assert_eq!(requests, 1, "the second write only needs the output");

            // A caller can keep the output capacity once the bytes are consumed.
            output.clear();
            let (result, requests) = measure(|| black_box(&message).encode(&mut output));
            result?;
            assert_eq!(output, input);
            assert_eq!(requests, 0, "reuse the caller's output allocation");
        }
    }

    // An int32 -1 uses ten bytes. Include prefixes that place its
    // last byte on either side of a word boundary.
    for prefix in [8u8, 21, 22, 23] {
        let mut input = vec![0xda, 4, prefix + 10];
        input.extend(1..=prefix);
        input.extend([0xff; 9]);
        input.push(1);
        for msg in [
            Message::parse(&input)?,
            Message::parse_bytes(Bytes::copy_from_slice(&input))?,
        ] {
            let (first, requests) = measure(|| black_box(&msg).serialize());
            assert_eq!(first?, input);
            assert_eq!(requests, 1, "prefix {prefix} before -1");
            assert_eq!(msg.packed_int32().get(usize::from(prefix)), Some(-1));
            assert_eq!(msg.serialize()?, input);
        }
    }
    Ok(())
}

#[test]
fn coalesced_packed_runs_validate_each_input_and_clear_stale_output() -> Result<(), pbrs::ParseError>
{
    use pbrs::rt::PackedU64;

    let mut values = PackedU64::new();
    values.append_bytes(&[0x81, 0])?;
    assert_eq!(values.packed_bytes().unwrap(), [1]);
    let snapshot = values.clone();
    assert!(values.append_bytes(&[0x80]).is_err());
    assert_eq!(values.packed_bytes().unwrap(), [1]);
    let (merged, calls) = measure(|| values.append_bytes(black_box(&[2, 3])));
    merged?;
    assert_eq!(calls, 0);
    assert_eq!(values.packed_bytes().unwrap(), [1, 2, 3]);
    assert_eq!(snapshot.packed_bytes().unwrap(), [1]);
    assert!(values.iter().copied().eq([1, 2, 3]));
    Ok(())
}

#[test]
fn small_packed_runs_need_only_the_field_allocation() -> Result<(), pbrs::ParseError> {
    use pbrs::rt::{PackedFx32, PackedU64};

    // Short runs fit beside the caches in the field's own box.
    let inline = size_of::<pbrs::rt::Wire>() + 6;
    for n in 1..=inline + 4 {
        let input = vec![1; n];
        let mut values = PackedU64::new();
        let (parsed, calls) = measure(|| values.append_bytes(black_box(&input)));
        parsed?;
        assert_eq!(calls, 1 + usize::from(n > inline), "varint length {n}");
        assert_eq!(values.packed_bytes().unwrap(), input);
        if n % 4 == 0 {
            let mut fixed = PackedFx32::new();
            let (parsed, calls) = measure(|| fixed.append_fixed_run(black_box(&input)));
            parsed?;
            // On a little-endian target the values are also the wire bytes, so
            // they need only their own buffer.
            if cfg!(target_endian = "little") {
                assert_eq!(calls, 1, "fixed length {n}");
            }
            assert_eq!(fixed.fixed_run_bytes().unwrap(), input);
        }
    }
    Ok(())
}

#[cfg(pbrs_std)]
#[test]
fn packed_int32_borrows_only_the_private_window() {
    use pbrs::rt::{PackedI32, Wire};

    // Neither neighboring byte belongs to this run. A shorter run would
    // move into the field instead of borrowing.
    let mut bytes = vec![99, 7, 0x80, 1, 9];
    bytes.resize(61, 5);
    bytes.push(100);
    let frame = Wire::from_slice(&bytes);
    let expected = &frame.as_slice()[1..61];
    let mut ids = PackedI32::new();
    ids.append_wire(frame.window(1, 61)).unwrap();
    let (first, calls, bytes) = measure_storage(|| black_box(&ids).packed_bytes().unwrap());
    assert_eq!((calls, bytes), (0, 0));
    assert!(std::ptr::eq(first, expected));
    assert_eq!(first, expected);
    let (second, calls) = measure(|| black_box(&ids).packed_bytes().unwrap());
    assert_eq!(calls, 0);
    assert!(std::ptr::eq(first, second));
    let mut copy = ids.clone();
    copy.push(42);
    assert_eq!(copy.packed_bytes().unwrap(), [expected, &[42]].concat());
    assert!(ids.iter().copied().take(4).eq([7, 128, 9, 5]));
    assert_eq!(ids.packed_bytes().unwrap(), expected);
}

#[test]
fn packed_int32_normalizes_narrowed_values_before_forwarding() {
    use pbrs::rt::{Bytes, PackedI32, Wire};

    // Unsigned 0xffff_ffff is minimally encoded but int32 -1 needs ten bytes.
    let mut negative = vec![0xff; 9];
    negative.push(1);
    let mixed = [7, 0x81, 0, 0x80, 1, 0xff, 0xff, 0xff, 0xff, 0x0f, 0];
    let mut expected = vec![7, 1, 0x80, 1];
    expected.extend_from_slice(&negative);
    expected.push(0);
    for (wire, canonical) in [
        (&[0xff, 0xff, 0xff, 0xff, 0x0f][..], negative),
        (&[0x81, 0], vec![1]),
        (&mixed, expected),
    ] {
        for run in [
            Wire::from_slice(wire),
            Wire::from_bytes(Bytes::copy_from_slice(wire)),
        ] {
            let mut ids = PackedI32::new();
            ids.append_wire(run).unwrap();
            assert_eq!(ids.packed_bytes().unwrap(), canonical);
            // Normalization has already decoded the IDs. Reading them
            // afterwards should use those values, including narrowed -1.
            let (_, requests) = measure(|| black_box(&ids).iter().len());
            assert_eq!(requests, 0);
            assert!(ids.append_bytes(&[0x80]).is_err());
            assert_eq!(ids.packed_bytes().unwrap(), canonical);
        }
    }
}

#[test]
fn packed_int32_shared_run_edits_after_forwarding() {
    use pbrs::rt::{Bytes, PackedI32, Wire};

    for n in [15, 16, 17, 31, 32, 33] {
        let mut wire: Vec<u8> = (1..=n).collect();
        let mut ids = PackedI32::new();
        ids.append_wire(Wire::from_bytes(Bytes::copy_from_slice(&wire)))
            .unwrap();
        let (first, requests) = measure(|| ids.packed_bytes());
        assert_eq!(first.unwrap(), wire);
        if n <= 32 {
            assert_eq!(requests, 0);
        }
        assert!(ids.append_bytes(&[0x80]).is_err());
        assert_eq!(ids.packed_bytes().unwrap(), wire);
        let mut copy = ids.clone();
        copy.append_wire(Wire::from_slice(&[0x80, 1])).unwrap();
        assert!(ids.iter().copied().eq((1..=n).map(i32::from)));
        assert_eq!(ids.packed_bytes().unwrap(), wire);
        wire.extend([0x80, 1]);
        assert_eq!(copy.packed_bytes().unwrap(), wire);
    }
}

#[test]
fn packed_int32_reuses_a_shared_subrange_after_reading() {
    use pbrs::rt::{Bytes, PackedI32, Wire};

    // The surrounding frame bytes are outside the repeated field.
    let mut bytes = vec![99, 1, 0x80, 1];
    bytes.resize(61, 3);
    bytes.push(100);
    let frame = Bytes::from(bytes);
    let payload = &frame[1..61];
    let mut ids = PackedI32::new();
    ids.append_wire(Wire::from_bytes(frame.clone()).window(1, 61))
        .unwrap();
    let first = ids.packed_bytes().unwrap();
    assert!(std::ptr::eq(first, payload));
    assert!(ids.iter().copied().take(3).eq([1, 128, 3]));
    let (again, calls) = measure(|| black_box(&ids).packed_bytes().unwrap());
    assert_eq!(calls, 0);
    assert!(std::ptr::eq(again, payload));

    let mut copy = ids.clone();
    copy.push(4);
    assert_eq!(copy.packed_bytes().unwrap(), [payload, &[4]].concat());
    assert!(std::ptr::eq(ids.packed_bytes().unwrap(), payload));
    ids.clear();
    assert_eq!(ids.packed_bytes(), None);
    ids.push(5);
    assert_eq!(ids.packed_bytes().unwrap(), &[5]);
}

#[test]
fn packed_int32_readers_and_writers_agree_on_published_bytes() {
    use pbrs::rt::{Bytes, PackedI32, Wire};
    use std::sync::Barrier;

    let mut signed = vec![0xff; 9];
    signed.push(1);
    for (input, values, canonical) in [
        (vec![1; 15], vec![1; 15], vec![1; 15]),
        (vec![2; 16], vec![2; 16], vec![2; 16]),
        (vec![3; 17], vec![3; 17], vec![3; 17]),
        (vec![4; 32], vec![4; 32], vec![4; 32]),
        (vec![5; 33], vec![5; 33], vec![5; 33]),
        (vec![0x80, 1], vec![128], vec![0x80, 1]),
        (vec![0x81, 0], vec![1], vec![1]),
        (vec![0xff, 0xff, 0xff, 0xff, 15], vec![-1], signed),
    ] {
        check(Wire::from_slice(&input), &values, canonical.clone());
        check(Wire::from_bytes(Bytes::from(input)), &values, canonical);
    }

    fn check(input: Wire, values: &[i32], mut canonical: Vec<u8>) {
        let mut ids = PackedI32::new();
        ids.append_wire(input).unwrap();

        // A reader can populate the values between two requests for the
        // encoding. Both writers must agree regardless of who finishes first.
        let ready = Barrier::new(3);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                ready.wait();
                assert!(ids.iter().copied().eq(values.iter().copied()));
            });
            scope.spawn(|| {
                ready.wait();
                assert_eq!(ids.packed_bytes().unwrap(), canonical);
            });
            ready.wait();
            assert_eq!(ids.packed_bytes().unwrap(), canonical);
        });

        assert_eq!(ids.packed_bytes().unwrap(), canonical);
        ids.push(99);
        canonical.push(99);
        assert_eq!(ids.packed_bytes().unwrap(), canonical);
    }
}

#[test]
fn packed_int32_negative_values_allocate_one_payload() {
    use pbrs::rt::{PackedCodec, VarintI32, encode_varint};

    for len in [
        1, 2, 3, 7, 8, 9, 10, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 513,
    ] {
        let ids: Vec<_> = [i32::MIN, -1, -128, -16384]
            .into_iter()
            .cycle()
            .take(len)
            .collect();
        let mut expected = Vec::new();
        for &id in &ids {
            encode_varint(
                &mut expected,
                u64::from_ne_bytes(i64::from(id).to_ne_bytes()),
            );
        }
        let mut out = Vec::new();
        let ((), calls, bytes) = measure_storage(|| VarintI32::encode(black_box(&ids), &mut out));
        assert_eq!(out, expected);
        assert_eq!(
            calls, 1,
            "encoding {len} negative IDs requested {bytes} bytes"
        );
        assert_eq!(bytes, 10 * len);
    }
}

#[test]
fn packed_int32_first_wider_id_bounds_growth_through_an_append() {
    use pbrs::rt::{PackedCodec, VarintI32, encode_varint};

    for count in [7, 8, 9, 12, 14, 15, 16, 17, 31, 32, 33, 63, 64, 65] {
        for wide in [128, 16384, 1 << 21, i32::MAX, -1, i32::MIN] {
            let mut ids = vec![7; count];
            ids.push(wide);
            for capacity in [0, 5, 17] {
                let mut expected = Vec::with_capacity(capacity);
                let mut out = Vec::with_capacity(capacity);
                if capacity != 0 {
                    expected.push(42);
                    out.push(42);
                }
                let ((), scalar_calls, scalar_bytes) = measure_storage(|| {
                    for &value in &ids {
                        let bits = u64::from_ne_bytes(i64::from(value).to_ne_bytes());
                        encode_varint(&mut expected, bits);
                    }
                });
                let ((), calls, bytes) = measure_storage(|| VarintI32::encode(&ids, &mut out));
                assert_eq!(out, expected);
                assert!(calls <= scalar_calls && bytes <= scalar_bytes);
                if capacity == 0 && count >= 8 {
                    assert_eq!(
                        calls, 1,
                        "first wider ID {wide} after {count} requested {bytes} bytes"
                    );
                }

                // An exact fit for this field can cost more on the next append.
                let ((), more_calls, more_bytes) = measure_storage(|| {
                    encode_varint(&mut expected, u64::MAX);
                    encode_varint(&mut expected, 99);
                });
                let ((), edits, growth) =
                    measure_storage(|| VarintI32::encode(&[-1, 99], &mut out));
                assert_eq!(out, expected);
                assert!(calls + edits <= scalar_calls + more_calls);
                assert!(bytes + growth <= scalar_bytes + more_bytes);
            }
        }
    }
}

#[test]
fn packed_int32_writes_preserve_prefixes_and_sign_extension() {
    use pbrs::rt::{PackedCodec, VarintI32, encode_varint};

    for len in [0, 1, 2, 3, 7, 8, 9, 10, 15, 16, 17, 31, 32, 33, 63, 64, 65] {
        for at in 0..=len {
            let short = [127, 128, 16384, i32::MAX, -1, i32::MIN].map(|v| (7, v));
            for (fill, value) in short.into_iter().chain([(-1, 7), (i32::MIN, i32::MAX)]) {
                let mut ids = vec![fill; len];
                if at < len {
                    ids[at] = value;
                }
                // Compare to scalar appends, including a single short
                // value interrupting a run of negatives and vice versa.
                let mut expected = Vec::new();
                let ((), scalar_calls, scalar_bytes) = measure_storage(|| {
                    for &value in &ids {
                        let bits = u64::from_ne_bytes(i64::from(value).to_ne_bytes());
                        encode_varint(&mut expected, bits);
                    }
                });
                let mut fresh = Vec::new();
                let ((), calls, bytes) = measure_storage(|| VarintI32::encode(&ids, &mut fresh));
                assert_eq!(fresh, expected);
                assert!(
                    calls <= scalar_calls && bytes <= scalar_bytes,
                    "length {len}, fill {fill}, index {at}, value {value}, requested {calls}/{bytes} vs {scalar_calls}/{scalar_bytes}"
                );

                let mut out = Vec::with_capacity(3 + expected.len());
                out.extend_from_slice(&[3, 1, 4]);
                let ((), calls) = measure(|| VarintI32::encode(&ids, &mut out));
                assert_eq!(calls, 0);
                assert_eq!(out[..3], [3, 1, 4]);
                assert_eq!(out[3..], expected);
            }
        }
    }
}

#[test]
fn short_packed_flags_share_values_until_the_first_edit() -> Result<(), pbrs::ParseError> {
    use pbrs::rt::PackedBool;

    for pattern in 0u8..=255 {
        let bytes: [u8; 8] =
            core::array::from_fn(|i| if pattern & (1 << i) != 0 { 127 } else { 0 });
        for len in 1..=bytes.len() {
            let mut field = PackedBool::new();
            field.append_bytes(&bytes[..len])?;
            let (flags, calls) = measure(|| black_box(&field).iter());
            assert_eq!(calls, 0);
            let expected = bytes[..len].iter().map(|&b| b != 0);
            assert!(flags.copied().eq(expected.clone()));
            field.push(true);
            assert!(field.iter().copied().eq(expected.chain([true])));
        }
    }

    let mut field = PackedBool::new();
    field.append_bytes(&[0x80, 0, 0x80, 1])?;
    assert!(field.iter().copied().eq([false, true]));
    Ok(())
}

#[test]
fn mixed_packed_reads_allocate_the_decoded_run_once() -> Result<(), pbrs::ParseError> {
    use pbrs::rt::{PackedCodec, PackedU32, VarintU32};

    let mixed = [0, 128, 1 << 14, 1 << 21, u32::MAX, 1, 1 << 28, 3];
    for count in [8, 16, 24, 40, 64, 256, 2040, 2048, 2056, 4096] {
        let values = mixed.repeat(count / 8);
        let mut wire = Vec::new();
        VarintU32::encode(&values, &mut wire);
        let mut field = PackedU32::new();
        field.append_bytes(&wire)?;
        let (decoded, calls, bytes) = measure_storage(|| black_box(&field).as_view());
        assert_eq!(calls, 1);
        let slots = bytes / size_of::<u32>();
        assert!((count..=count.next_power_of_two()).contains(&slots));
        assert!(slots <= count + count.div_ceil(8));
        assert!(decoded.iter().eq(values));
    }
    Ok(())
}

#[test]
fn single_byte_packed_values_read_without_extra_storage() {
    use pbrs::rt::{
        Bools, Packed, PackedCodec, VarintI32, VarintI64, VarintU32, VarintU64, ZigZag32, ZigZag64,
    };

    fn check<C: PackedCodec>(expected: impl Fn(u8) -> C::Elem)
    where
        C::Elem: std::fmt::Debug,
    {
        for byte in 0..=u8::MAX {
            let input = [byte];
            let mut fresh = Vec::new();
            let mut reserved = Vec::with_capacity(4);
            let (first, allocations) = measure(|| C::decode(black_box(&input), &mut fresh));
            let (second, reused) = measure(|| C::decode(black_box(&input), &mut reserved));
            assert_eq!(reused, 0);
            if byte < 128 {
                assert!(allocations <= 1);
                first.unwrap();
                second.unwrap();
                assert_eq!(fresh, [expected(byte)]);
                assert_eq!(reserved, fresh);
                let mut values = Packed::<C>::new();
                values.append_bytes(&input).unwrap();
                let (view, calls) = measure(|| black_box(&values).iter());
                assert_eq!(calls, 0);
                assert!(view.copied().eq([expected(byte)]));
                values.push(expected(1));
                assert!(values.iter().copied().eq([expected(byte), expected(1)]));

                let (next, calls) = measure(|| C::decode(&[1], &mut fresh));
                next.unwrap();
                assert_eq!(calls, 0);
                assert_eq!(fresh, [expected(byte), expected(1)]);
            } else {
                assert!(first.is_err() && second.is_err());
                assert!(fresh.is_empty() && reserved.is_empty());
                assert_eq!(allocations, 0);
            }
        }
        // A truncated suffix cannot erase the complete first value.
        let mut output = Vec::new();
        assert!(C::decode(&[1, 0x80], &mut output).is_err());
        assert_eq!(output, [expected(1)]);
    }

    check::<Bools>(|byte| byte != 0);
    check::<VarintI32>(i32::from);
    check::<VarintI64>(i64::from);
    check::<VarintU32>(u32::from);
    check::<VarintU64>(u64::from);
    check::<ZigZag32>(|b| i32::from(b >> 1) ^ -i32::from(b & 1));
    check::<ZigZag64>(|b| i64::from(b >> 1) ^ -i64::from(b & 1));
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn split_varint_runs_reuse_the_field_after_the_first_payload() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::{Parse, Serialize};

    // Field 76, eight packed pairs. Empty runs should have no effect.
    let mut input = Vec::new();
    for n in (0..16_u8).step_by(2) {
        input.extend([0xe2, 4, 2, n, n + 1]);
    }
    let (parsed, parse_calls) = measure(|| TestAllTypesProto3::parse(black_box(&input)));
    let message = parsed?;
    // Count through the first read so deferring work cannot hide an allocation.
    let (correct, read_calls) = measure(|| message.packed_int64().iter().eq(0..16));
    assert!(correct);
    assert!(
        parse_calls + read_calls <= 6,
        "cold storage, wire, field and values: parse={parse_calls}, read={read_calls}"
    );
    let mut expected = vec![0xe2, 4, 16];
    expected.extend(0..16_u8);
    assert_eq!(message.serialize().unwrap(), expected);

    input.extend([0xe2, 4, 0]);
    let bytes = pbrs::rt::Bytes::copy_from_slice(&input);
    let handle = bytes.clone();
    let (shared, parse_calls) =
        measure(|| TestAllTypesProto3::parse_bytes(black_box(&handle).clone()));
    let shared = shared?;
    let (correct, read_calls) = measure(|| shared.packed_int64().iter().eq(0..16));
    assert!(correct);
    assert!(
        parse_calls + read_calls <= 5,
        "shared split field used {parse_calls} parse and {read_calls} read allocations"
    );
    assert_eq!(shared.serialize().unwrap(), expected);
    input.extend([0xe2, 4, 1, 0x80]);
    assert!(TestAllTypesProto3::parse(&input).is_err());
    assert!(TestAllTypesProto3::parse_bytes(input.into()).is_err());
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_first_read_and_two_edits_limit_growth() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    // Four or eight ten-byte IDs, optionally with a single byte at
    // either end. Count through the edits to catch deferred growth.
    for (wide, limit) in [(4, 2), (8, 3)] {
        for short in [0, 1] {
            let mut values = vec![-1; wide];
            values.extend(std::iter::repeat_n(7, short));
            for _ in 0..=short {
                let mut source = TestAllTypesProto3::new();
                source.set_packed_int64(values.iter().copied());
                let bytes = Bytes::from(source.serialize()?);
                assert_eq!(bytes.len(), 3 + 10 * wide + short);
                let mut msg = TestAllTypesProto3::parse_bytes(bytes)?;
                let (correct, requests) = measure(|| {
                    let correct = msg.packed_int64().iter().eq(values.iter().copied());
                    msg.packed_int64_mut().push(17);
                    msg.packed_int64_mut().push(-2);
                    correct
                });
                assert!(correct);
                assert!(requests <= limit, "{values:?} used {requests} allocations");
                let edited = TestAllTypesProto3::parse(&msg.serialize()?)?;
                let expected = values.iter().copied().chain([17, -2]);
                assert!(edited.packed_int64().iter().eq(expected));
                values.reverse();
            }
        }
    }
    Ok(())
}

#[test]
fn packed_wide_tail_keeps_room_for_an_edit_in_caller_storage() {
    use pbrs::rt::{PackedCodec, VarintI64};

    // With five slots, scalar pushes grow to ten and then twenty.
    // Appending seven IDs after four can grow to eleven, then 22 on edit.
    let mut ids = vec![-1, -2, i64::MIN, -3];
    ids.extend(1..=15);
    let mut wire = Vec::new();
    VarintI64::encode(&ids, &mut wire);

    for capacity in [5, 3, 4, 7, 16, 20] {
        for tail in 1..=15 {
            let end = 40 + tail;
            for truncated in [false, true] {
                let input = &mut wire[..end];
                let valid = 4 + tail - usize::from(truncated);
                if truncated {
                    input[end - 1] |= 0x80;
                }
                let mut expected = Vec::with_capacity(capacity);
                let ((), calls, bytes) = measure_storage(|| {
                    for &id in &ids[..valid] {
                        expected.push(id);
                    }
                });
                let mut out = Vec::with_capacity(capacity);
                let (status, reads, read_bytes) =
                    measure_storage(|| VarintI64::decode(black_box(input), &mut out));
                assert_eq!(status.is_err(), truncated);
                assert_eq!(out, expected);
                assert!(reads <= calls && read_bytes <= bytes);

                let ((), edits, edit_bytes) = measure_storage(|| out.push(99));
                let ((), more, more_bytes) = measure_storage(|| expected.push(99));
                assert_eq!(out, expected);
                assert!(
                    reads + edits <= calls + more && read_bytes + edit_bytes <= bytes + more_bytes,
                    "capacity={capacity}, tail={tail}, truncated={truncated}, read={read_bytes}, edit={edit_bytes}, scalar={}",
                    bytes + more_bytes
                );
                input[end - 1] &= 0x7f;
            }
        }
    }
}

fn mixed_varint_payload() -> Vec<u8> {
    // A ten-byte -1, an overlong 4 and a final 128 that straddles byte 16.
    let mut bytes = vec![0xff; 9];
    bytes.extend_from_slice(&[1, 2, 3, 0x84, 0, 5, 0x80, 1]);
    bytes
}

#[cfg(feature = "conformance")]
#[test]
fn packed_wide_mixed_tail_cannot_continue_in_another_field() {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::{Parse, Serialize};

    // Field 76 occurs twice. The second payload always contains just 1.
    let payload = mixed_varint_payload();
    for end in [15, 16, 17] {
        let mut wire = vec![0xe2, 4, end];
        wire.extend_from_slice(&payload[..usize::from(end)]);
        wire.extend_from_slice(&[0xe2, 4, 1, 1]);
        for parsed in [
            TestAllTypesProto3::parse(&wire),
            TestAllTypesProto3::parse_bytes(wire.clone().into()),
        ] {
            if end == 16 {
                assert!(parsed.is_err());
                continue;
            }
            let msg = parsed.unwrap();
            let expected: &[i64] = if end == 15 {
                &[-1, 2, 3, 4, 5, 1]
            } else {
                &[-1, 2, 3, 4, 5, 128, 1]
            };
            assert!(msg.packed_int64().iter().eq(expected.iter().copied()));
            // Shortening the overlong 4 makes room for the final 1.
            let mut canonical = vec![0xe2, 4, end];
            canonical.extend_from_slice(&payload[..12]);
            canonical.extend_from_slice(&[4, 5]);
            if end == 17 {
                canonical.extend_from_slice(&[0x80, 1]);
            }
            canonical.push(1);
            assert_eq!(msg.serialize().unwrap(), canonical);
        }
    }
}

#[test]
fn packed_wide_mixed_tail_stops_at_the_payload_boundary() {
    use pbrs::rt::{PackedCodec, VarintI64};

    let wire = mixed_varint_payload();
    let mut out = Vec::with_capacity(7);
    out.push(42);
    for end in [15, 16, 17] {
        out.truncate(1);
        let (status, calls) = measure(|| VarintI64::decode(black_box(&wire[..end]), &mut out));
        assert_eq!(calls, 0);
        assert_eq!(status.is_err(), end == 16);
        if end == 17 {
            assert_eq!(out, [42, -1, 2, 3, 4, 5, 128]);
        } else {
            assert_eq!(out, [42, -1, 2, 3, 4, 5]);
        }
        if end == 16 {
            // A new packed field starts a new value, even after a failed read.
            let (status, calls) = measure(|| VarintI64::decode(&wire[end..], &mut out));
            assert!(status.is_ok());
            assert_eq!(calls, 0);
            assert_eq!(out, [42, -1, 2, 3, 4, 5, 1]);
        }
    }
}

#[test]
fn packed_wide_first_read_grows_once_after_nine_valid_values() {
    use pbrs::rt::{PackedCodec, VarintI32};

    let mut wire = Vec::new();
    VarintI32::encode(&[-1; 16], &mut wire);
    assert_eq!(wire.len(), 160);
    for count in 9..=16 {
        let mut out = Vec::new();
        let (result, calls, bytes) =
            measure_storage(|| VarintI32::decode(black_box(&wire[..count * 10]), &mut out));
        result.unwrap();
        assert_eq!(out, vec![-1; count]);
        assert_eq!(calls, 1, "{count} negative IDs requested {bytes} bytes");
        assert!(bytes <= 16 * size_of::<i32>());
    }

    // With only eight wide values, the block of singles grows directly
    // from 8 to 24 slots. A speculative reservation could make that 32.
    // A 1 looks like a valid tenth byte, but the prior bytes must continue.
    for (wide, short, max_calls, max_slots) in [
        (8, 16, 3, 4 + 8 + 24),
        (9, 16, 2, 16 + 32),
        (15, 9, 2, 16 + 32), // 159 payload bytes
        (15, 10, 2, 16 + 32),
        (15, 11, 1, 32),
    ] {
        let mut mixed = wire[..wide * 10].to_vec();
        mixed.extend(std::iter::repeat_n(1, short));
        let mut out = Vec::new();
        let (result, calls, bytes) =
            measure_storage(|| VarintI32::decode(black_box(&mixed), &mut out));
        result.unwrap();
        assert_eq!(out[..wide], vec![-1; wide]);
        assert_eq!(out[wide..], vec![1; short]);
        assert!(
            calls <= max_calls && bytes <= max_slots * size_of::<i32>(),
            "{wide} wide, {short} short requested {bytes} bytes in {calls} calls"
        );
    }
}

#[test]
fn packed_wide_reservation_preserves_prefix_on_error() {
    use pbrs::rt::{PackedCodec, VarintI32};

    let ids = [i32::MIN; 16];
    let mut wire = Vec::new();
    VarintI32::encode(&ids, &mut wire);
    let check = |input: &[u8], valid: usize| {
        let mut out = Vec::new();
        let (status, calls, bytes) =
            measure_storage(|| VarintI32::decode(black_box(input), &mut out));
        assert!(status.is_err());
        assert_eq!(out, &ids[..valid]);
        // Early failure must not pay for later, unverified values.
        let max_slots = match valid {
            0 => 0,
            1..=4 => 4,
            5..=8 => 4 + 8,
            _ => 4 + 8 + 16,
        };
        assert!(
            bytes <= max_slots * size_of::<i32>(),
            "{valid} IDs requested {bytes} bytes in {calls} calls"
        );

        let mut supplied = Vec::with_capacity(1 + valid);
        supplied.push(42);
        let (status, calls) = measure(|| VarintI32::decode(black_box(input), &mut supplied));
        assert!(status.is_err());
        assert_eq!(calls, 0);
        assert_eq!(supplied[0], 42);
        assert_eq!(supplied[1..], ids[..valid]);
    };

    // Make a value continue past its tenth byte.
    for valid in 0..16 {
        wire[valid * 10 + 9] = 0x80;
        check(&wire, valid);
        wire[valid * 10 + 9] = 1;
    }
    for end in 151..160 {
        check(&wire[..end], 15);
    }
}

#[test]
fn packed_wide_growth_uses_only_the_valid_prefix() {
    use pbrs::rt::{PackedCodec, VarintI64};

    // The fifth push normally grows a four-slot vector. A continuation
    // mask alone cannot tell whether any of these ten-byte IDs is valid.
    let ids = [-1, -128, i64::MIN, -2, -3];
    let mut wire = Vec::new();
    VarintI64::encode(&ids, &mut wire);
    assert_eq!(wire.len(), 50);
    let check = |input: &[u8], valid: usize| {
        let mut out = Vec::new();
        let (status, calls, bytes) =
            measure_storage(|| VarintI64::decode(black_box(input), &mut out));
        assert!(status.is_err());
        assert_eq!(out, &ids[..valid]);
        let limit = usize::from(valid != 0);
        assert!(
            calls <= limit && bytes <= limit * 4 * size_of::<i64>(),
            "after {valid} valid IDs, requests={calls}, bytes={bytes}"
        );
    };

    for index in (0..ids.len()).rev() {
        let end = 10 * index + 9;
        wire[end] = 0x80;
        check(&wire, index);
        wire[end] = 1;
    }
    // Run out of bytes at every position inside the fifth ID.
    for len in 41..50 {
        check(&wire[..len], 4);
    }
}

#[test]
fn packed_wide_decode_preserves_caller_storage_on_overflow() {
    use pbrs::rt::{PackedCodec, VarintI64};

    let ids = [-1, -1, -1, -1, 7, 7, 7, 7, 7, 7, 7, 7];
    let mut encoded = Vec::new();
    VarintI64::encode(&ids, &mut encoded);
    let mut wire: [u8; 48] = encoded.try_into().expect("four wide and eight short IDs");

    let mut out = Vec::with_capacity(1 + ids.len());
    out.push(99);
    let (status, calls) = measure(|| VarintI64::decode(black_box(&wire), &mut out));
    assert!(status.is_ok());
    assert_eq!(out, [99, -1, -1, -1, -1, 7, 7, 7, 7, 7, 7, 7, 7]);
    assert_eq!(calls, 0);

    // A value that continues past its tenth byte is invalid.
    // Keep both the caller's value and the valid part of the incoming run.
    out.truncate(1);
    wire[29] = 0x80;
    let (status, calls) = measure(|| VarintI64::decode(black_box(&wire), &mut out));
    assert!(status.is_err());
    assert_eq!(out, [99, -1, -1]);
    assert_eq!(calls, 0);

    // On this same short input, reject an invalid first value before
    // allocating a new output buffer.
    wire[29] = 1;
    wire[9] = 0x80;
    let mut empty = Vec::new();
    let (status, calls, bytes) =
        measure_storage(|| VarintI64::decode(black_box(&wire), &mut empty));
    assert!(status.is_err());
    assert!(empty.is_empty());
    assert_eq!((calls, bytes), (0, 0));
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_wide_prefix_bounds_read_and_edit_storage() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::{Parse, Serialize};

    // The first two inputs share their length and first 20 bytes. A batch of
    // 16 singles can jump from 4 to 18 slots. Starting at 8 would cost 32
    // extra bytes without changing the request count. With eight pairs the
    // first read fills 11 slots, so a later push can hide a read regression.
    // Each row bounds cumulative slots through the read and the two edits.
    for (wide, tail, count, read_slots, edit_slots) in [
        (2, 7, 28, 4 + 18 + 36, 4 + 18 + 36),
        (4, 7, 8, 4 + 8 + 16, 4 + 8 + 16),
        (3, 128, 8, 4 + 11, 4 + 11 + 22),
    ] {
        let mut ids = vec![-1; wide];
        ids.extend(std::iter::repeat_n(tail, count));
        let mut source = TestAllTypesProto3::new();
        source.set_packed_int64(ids.iter().copied());
        let wire = source.serialize()?;

        for read_first in [false, true] {
            let mut msg = TestAllTypesProto3::parse(&wire)?;
            let (calls, bytes) = if read_first {
                let (matches, calls, bytes) =
                    measure_storage(|| msg.packed_int64().iter().eq(ids.iter().copied()));
                assert!(matches);
                assert!(
                    bytes <= read_slots * size_of::<i64>(),
                    "{wide} wide IDs requested {bytes} bytes on first read"
                );
                (calls, bytes)
            } else {
                (0, 0)
            };
            let ((), more_calls, more_bytes) = measure_storage(|| {
                msg.packed_int64_mut().push(17);
                msg.packed_int64_mut().push(-2);
            });
            let calls = calls + more_calls;
            let bytes = bytes + more_bytes;
            assert!(
                calls <= 3 && bytes <= edit_slots * size_of::<i64>(),
                "{wide} wide, read first {read_first}: {calls} calls, {bytes} bytes"
            );
            let edited = TestAllTypesProto3::parse(&msg.serialize()?)?;
            let expected = ids.iter().copied().chain([17, -2]);
            assert!(edited.packed_int64().iter().eq(expected));
        }
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn empty_packed_runs_need_no_storage() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    // Cold fields 75, 76 and 83. Include a non-minimal encoding of zero.
    let empty = [0xe2, 4, 0];
    for run in [&empty[..], &[0xda, 4, 0x80, 0], &[0x9a, 5, 0]] {
        for runs in [1, 8] {
            let input = Bytes::from(run.repeat(runs));
            let shared = input.clone();
            let (a, slice_calls) = measure(|| TestAllTypesProto3::parse(black_box(&input)));
            let (b, shared_calls) = measure(|| TestAllTypesProto3::parse_bytes(black_box(shared)));
            for message in [a?, b?] {
                assert_eq!(message, TestAllTypesProto3::default());
                assert!(message.serialize().unwrap().is_empty());
            }
            assert_eq!((slice_calls, shared_calls), (0, 0), "{runs} x {run:?}");
        }
    }
    let mut input = empty.repeat(8);
    let canonical = [0xe2, 4, 1, 7];
    input.extend(canonical);
    for message in [
        TestAllTypesProto3::parse(&input)?,
        TestAllTypesProto3::parse_bytes(Bytes::copy_from_slice(&input))?,
    ] {
        assert!(message.packed_int64().iter().eq([7]));
        assert_eq!(message.serialize().unwrap(), canonical);
    }
    *input.last_mut().unwrap() = 0x80;
    assert!(TestAllTypesProto3::parse(&input).is_err());
    assert!(TestAllTypesProto3::parse_bytes(input.into()).is_err());
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn empty_packed_runs_preserve_values_and_validate_lengths() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    let empty = [0xda, 4, 0, 0x9a, 5, 0x80, 0];
    let mut message = TestAllTypesProto3::new();
    message.set_packed_int32([7]);
    message.set_packed_sfixed32([23]);
    let before = message.serialize().unwrap();
    message.merge_bytes(&empty, 0)?;
    assert_eq!(message.serialize().unwrap(), before);

    // A populated sibling already owns the cold group. An empty run
    // before another tag must not copy the input to back an absent list.
    let mut sibling = TestAllTypesProto3::new();
    sibling.set_packed_sfixed32([1]);
    let (merged, requests) = measure(|| sibling.merge_bytes(&[0xda, 4, 0, 8, 3], 0));
    merged?;
    assert_eq!(requests, 0);
    assert!(sibling.packed_sfixed32().iter().eq([1]));
    assert_eq!(sibling.optional_int32(), 3);

    // Empty occurrences before and between runs must not hide later fields.
    let mut input = empty.to_vec();
    input.extend([0xda, 4, 1, 7]);
    input.extend(empty);
    input.extend([0xda, 4, 1, 9, 8, 3]);
    let borrowed = TestAllTypesProto3::parse(&input)?;
    let shared = TestAllTypesProto3::parse_bytes(Bytes::from(input))?;
    for message in [borrowed, shared] {
        assert!(message.packed_int32().iter().eq([7, 9]));
        assert_eq!(message.serialize().unwrap(), [8, 3, 0xda, 4, 2, 7, 9]);
    }

    for bad in [
        &[0xda, 4, 0x80][..], // truncated length
        &[0x9a, 5, 4, 1],     // truncated payload
        &[0x9a, 5, 1, 1],     // incomplete fixed-width value
    ] {
        let input = [empty.as_slice(), bad].concat();
        assert!(TestAllTypesProto3::parse(&input).is_err());
        assert!(TestAllTypesProto3::parse_bytes(input.into()).is_err());
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn small_packed_field_releases_large_shared_input() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};
    use std::sync::Arc;

    // Repeated writes of optional_int32 grow the input without retaining
    // other fields. Field 76 has a single packed value.
    let mut input = [8, 1].repeat(32_766);
    input.extend([0xe2, 4, 1, 7]);
    let owner: Arc<[u8]> = input.into();
    let original = Arc::downgrade(&owner);
    let mut message = TestAllTypesProto3::parse_bytes(Bytes::from_owner(owner))?;
    assert!(
        original.upgrade().is_none(),
        "packed field kept 64 KiB alive"
    );
    assert_eq!(message.optional_int32(), 1);
    assert!(message.packed_int64().iter().eq([7]));
    assert_eq!(message.serialize().unwrap(), [8, 1, 0xe2, 4, 1, 7]);
    message.packed_int64_mut().push(8);
    assert_eq!(message.serialize().unwrap(), [8, 1, 0xe2, 4, 2, 7, 8]);
    Ok(())
}

#[test]
fn detached_varint_run_skips_promoting_the_input() -> Result<(), pbrs::ParseError> {
    use pbrs::rt::{Bytes, PackedI64, Wire};

    // The first slice of uniquely owned Bytes can allocate a refcount.
    // The sparse run needs no reference to this frame, even temporarily.
    for (payload, expected) in [
        (&[7][..], Some(7_i64)),
        (&[0x81, 0], Some(1)),
        (&[0x80], None),
    ] {
        let mut data = [0; 1025];
        let end = 1 + payload.len();
        data[1..end].copy_from_slice(payload);
        let mut root = Some(Wire::from_bytes(Bytes::from(data.to_vec())));
        let mut ids = PackedI64::new();
        let (result, calls) = measure(|| ids.append_varint_run(&mut root, &data, 1, end));
        drop(root);
        if let Some(value) = expected {
            result?;
            assert_eq!(calls, 1, "only field storage for {payload:?}");
            assert!(ids.iter().copied().eq([value]));
        } else {
            assert!(result.is_err());
            assert!(ids.is_empty());
            assert_eq!(calls, 0);
        }
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn detaching_short_packed_runs_reuses_field_storage() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};
    use std::sync::Arc;

    // Grow the frame with scalar writes. No other field needs its backing.
    for (payload, values) in [
        (&[7][..], &[7][..]),
        (&[0xac, 2], &[300]),
        (&[7, 0], &[7, 0]),
        (&[0x81, 0], &[1]),
    ] {
        let mut wire = vec![0xda, 4, u8::try_from(payload.len())?];
        wire.extend_from_slice(payload);
        // Match owners so promoting a fresh Bytes buffer cannot hide a request.
        let small = Bytes::from_owner(Arc::<[u8]>::from(wire.as_slice()));
        let (expected, calls) = measure(|| Message::parse_bytes(small));
        let expected = expected?;
        wire.extend([8, 1].repeat(512));
        let backing: Arc<[u8]> = wire.into();
        let owner = Arc::downgrade(&backing);
        let input = Bytes::from_owner(backing);
        let (parsed, detached) = measure(|| Message::parse_bytes(input));
        let parsed = parsed?;
        assert!(owner.upgrade().is_none());
        assert_eq!(parsed.optional_int32(), 1);
        assert_eq!(detached, calls, "extra allocation for {payload:?}");

        let mut copy = parsed.clone();
        copy.packed_int32_mut().push(9);
        assert!(
            copy.packed_int32()
                .iter()
                .eq(values.iter().copied().chain([9]))
        );
        assert!(parsed.packed_int32().iter().eq(values.iter().copied()));
        let mut canonical = vec![8, 1];
        canonical.extend(expected.serialize()?);
        assert_eq!(parsed.serialize()?, canonical);
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn one_byte_packed_run_avoids_a_second_large_copy() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::{Parse, Serialize};

    // Field 75 precedes 64 KiB of packed sfixed32. The fixed run already
    // makes a private copy, so the ID must not copy the entire input too.
    let mut batch = Message::new();
    batch.set_packed_sfixed32(0..16_384);
    let mut input = vec![0xda, 4, 1, 7];
    input.extend(batch.serialize().unwrap());
    let (message, _, bytes) = measure_storage(|| Message::parse(black_box(&input)));
    let message = message?;
    assert!(bytes < input.len() + 4096, "requested {bytes} bytes");
    input.fill(0);
    let mut copy = message.clone();
    assert!(message.packed_int32().iter().eq([7]));
    assert!(message.packed_sfixed32().iter().eq(0..16_384));
    copy.packed_int32_mut().push(9);
    assert!(copy.packed_int32().iter().eq([7, 9]));
    assert!(message.packed_int32().iter().eq([7]));

    // A following bytes field can still need the full parent. Keep one
    // backing allocation even when the packed field comes first.
    let mut body = vec![0x7a, 0x80, 0x80, 4];
    body.resize(4 + 65_536, 3);
    let id = [0xda, 4, 1, 7];
    let first = [id.as_slice(), &body].concat();
    let last = [body.as_slice(), &id].concat();
    let (a, before) = measure(|| Message::parse(&first));
    let (b, after) = measure(|| Message::parse(&last));
    assert_eq!(a?.serialize().unwrap(), last);
    assert!(b?.packed_int32().iter().eq([7]));
    assert!(
        before <= after,
        "{before} requests with ID first vs {after} last"
    );
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn two_byte_packed_runs_before_a_large_sibling() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::{Parse, Serialize};

    let mut batch = Message::new();
    batch.set_packed_sfixed32(0..16_384);
    let fixed = batch.serialize().unwrap();
    for (run, expected) in [([0xac, 2], &[300_i32][..]), ([7, 0], &[7, 0])] {
        let mut input = vec![0xda, 4, 2, run[0], run[1]];
        input.extend_from_slice(&fixed);
        let (parsed, _, bytes) = measure_storage(|| Message::parse(black_box(&input)));
        let parsed = parsed?;
        assert!(bytes < input.len() + 4096, "requested {bytes} bytes");
        input.fill(0);
        assert!(parsed.packed_int32().iter().eq(expected.iter().copied()));
        assert!(parsed.packed_sfixed32().iter().eq(0..16_384));
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn final_packed_field_leaves_caller_wire_reusable() {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::{Bytes, Wire};

    // Field 76 at EOF. A complete field can still be inside a truncated
    // group. The caller may need the input again after either result.
    for (data, until, expected) in [
        (&[0xe2, 4, 1, 7][..], None, Some(&[7_i64][..])),
        (&[0xe2, 4, 0], None, Some(&[])),
        (&[0xe2, 4, 0, 0xe2, 4, 1, 7], None, Some(&[7_i64][..])),
        (&[0xe2, 4, 1, 0x80], None, None),
        (&[0xe2, 4, 1, 7], Some(5), None),
    ] {
        let input = Bytes::copy_from_slice(data);
        let mut slot = Some(Wire::from_bytes(input.clone()));
        for _ in 0..2 {
            let mut message = TestAllTypesProto3::default();
            let mut pos = 0;
            let result = message.merge_inner(&input, &mut slot, &mut pos, 0, true, until);
            match expected {
                Some(ids) => {
                    result.unwrap();
                    assert!(message.packed_int64().iter().eq(ids.iter().copied()));
                }
                None => assert!(result.is_err()),
            }
            let retained = slot.as_ref().expect("caller still owns its wire");
            assert_eq!(retained.as_slice().as_ptr(), input.as_ptr());
            assert_eq!(retained.as_slice(), data);
        }
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn small_packed_runs_outlive_their_input() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    // Check a single byte and an overlong final 1 on field 76. The input
    // may disappear before a clone or the original decodes its values.
    for len in [1_u8, 2, 4, 15, 16, 17] {
        let mut input = vec![0xe2, 4, len];
        let count = if len == 1 {
            input.push(1);
            1
        } else {
            input.extend(std::iter::repeat_n(1, usize::from(len - 2)));
            input.extend([0x81, 0]);
            len - 1
        };
        let owner = Bytes::copy_from_slice(&input);
        let shared = owner.clone();
        let (a, slice) = measure(|| TestAllTypesProto3::parse(black_box(&input)));
        let (b, share) = measure(|| TestAllTypesProto3::parse_bytes(black_box(shared)));
        input.fill(0);
        drop(input);
        drop(owner);
        eprintln!("{len} bytes: {slice} slice and {share} shared requests during parse");
        assert!(share <= 2);
        assert!(slice <= 3);
        let mut canonical = vec![0xe2, 4, count];
        let expected_sum = i64::from(count);
        let count = usize::from(count);
        canonical.extend(std::iter::repeat_n(1, count));
        for original in [a?, b?] {
            let mut edited = original.clone();
            edited.packed_int64_mut().push(7);
            assert!(
                edited
                    .packed_int64()
                    .iter()
                    .eq(std::iter::repeat_n(1, count).chain([7]))
            );
            assert_eq!(original.serialize()?, canonical);
            assert!(
                original
                    .packed_int64()
                    .iter()
                    .eq(std::iter::repeat_n(1, count))
            );
            let (sum, calls) = measure(|| original.packed_int64().iter().sum::<i64>());
            assert_eq!((sum, calls), (expected_sum, 0));
        }
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_int32_mut_releases_shared_input_before_cloning() -> Result<(), Box<dyn std::error::Error>>
{
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};
    use std::sync::Arc;

    // Field 75 contains an overlong 1 and enough zeros to share its input.
    // Reading or serializing it first already prepares the values needed
    // by the mutable view.
    let zeros = [0; 60];
    for state in ["unread", "read", "serialized"] {
        let input: Arc<[u8]> = [&[0xda, 4, 62, 0x81, 0], &zeros[..]].concat().into();
        let owner = Arc::downgrade(&input);
        let mut original = TestAllTypesProto3::parse_bytes(Bytes::from_owner(input))?;
        let canonical = [&[0xda, 4, 61, 1], &zeros[..]].concat();
        match state {
            "read" => assert!(original.packed_int32().iter().sum::<i32>() == 1),
            "serialized" => assert_eq!(original.serialize()?, canonical),
            _ => {}
        }
        let unread = state == "unread";
        let lazy_copy = unread.then(|| original.clone());
        let ((), calls) = measure(|| {
            let _ = black_box(&mut original).packed_int32_mut();
        });
        assert_eq!(calls, usize::from(unread));
        // A prior lazy clone still needs the input. A clone made after
        // obtaining the mutable view is independent of it.
        assert_eq!(owner.upgrade().is_some(), unread);
        let mut copy = original.clone();
        drop(lazy_copy);
        assert!(owner.upgrade().is_none());
        assert_eq!(original.serialize()?, canonical);
        drop(original);
        let (sum, calls) = measure(|| black_box(&copy).packed_int32().iter().sum::<i32>());
        assert_eq!((sum, calls), (1, 0));
        assert_eq!(copy.serialize()?, canonical);
        assert_eq!(copy.serialize()?, canonical);
        let snapshot = copy.clone();
        copy.packed_int32_mut().push(7);
        assert_eq!(
            copy.serialize()?,
            [&[0xda, 4, 62, 1], &zeros[..], &[7]].concat()
        );
        assert_eq!(snapshot.serialize()?, canonical);
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_clones_keep_read_state_across_edits() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};
    use std::sync::Arc;

    // Field 76 contains an overlong 1 and enough zeros to share its input.
    // A clone can keep the wire owner until the field is edited, even after
    // decoding the original.
    let zeros = [0; 60];
    for read_first in [false, true] {
        let input: Arc<[u8]> = [&[0xe2, 4, 62, 0x81, 0], &zeros[..]].concat().into();
        let owner = Arc::downgrade(&input);
        let original = TestAllTypesProto3::parse_bytes(Bytes::from_owner(input))?;
        if read_first {
            assert!(original.packed_int64().iter().sum::<i64>() == 1);
        }
        let mut copy = original.clone();
        if !read_first {
            assert!(original.packed_int64().iter().sum::<i64>() == 1);
        }
        drop(original);
        assert!(owner.upgrade().is_some());
        let (sum, calls) = measure(|| black_box(&copy).packed_int64().iter().sum::<i64>());
        assert_eq!(sum, 1);
        assert!(calls <= usize::from(!read_first));
        assert_eq!(copy.serialize()?, [&[0xe2, 4, 61, 1], &zeros[..]].concat());

        assert!(owner.upgrade().is_some());
        copy.packed_int64_mut().set(0, 128);
        assert!(owner.upgrade().is_none());
        assert_eq!(
            copy.serialize()?,
            [&[0xe2, 4, 62, 0x80, 1], &zeros[..]].concat()
        );
        let mut edited = copy.clone();
        edited.packed_int64_mut().push(7);
        assert_eq!(
            edited.serialize()?,
            [&[0xe2, 4, 63, 0x80, 1], &zeros[..], &[7]].concat()
        );
        assert_eq!(
            copy.serialize()?,
            [&[0xe2, 4, 62, 0x80, 1], &zeros[..]].concat()
        );
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn packed_varint_parse_reuses_an_existing_shared_input() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{Parse, Serialize};

    // Field 76 contains one packed run. Both callers already have the bytes.
    let mut encoded = vec![0xe2, 4, 16];
    encoded.extend(0..16_u8);
    let input = Bytes::from(encoded);
    let shared = input.clone();
    let (plain, slice_calls) = measure(|| TestAllTypesProto3::parse(black_box(&input)));
    let (parsed, shared_calls) =
        measure(|| TestAllTypesProto3::parse_bytes(black_box(&shared).clone()));
    let (plain, parsed) = (plain?, parsed?);
    eprintln!("allocation requests for parse={slice_calls}, parse_bytes={shared_calls}");
    assert!(shared_calls <= slice_calls);
    // Cold fields and packed storage fit in two allocations. A copy of the
    // entire input would need another. Reading the values is a separate cost.
    assert!(shared_calls <= 2);
    let expected = plain.serialize()?;
    assert_eq!(expected, input);
    drop(input);
    drop(shared);
    // These 16 one-byte values fit in one bulk decode into a fresh vector.
    let (correct, read_calls) = measure(|| parsed.packed_int64().iter().eq(0..16));
    assert!(correct);
    assert!(
        shared_calls + read_calls <= 3,
        "shared field used {shared_calls} parse and {read_calls} read allocations"
    );
    assert_eq!(parsed.serialize()?, expected);
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn large_shared_fixed_runs_release_the_input_on_edit() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::{Bytes, SHARED_SEND_THRESHOLD};
    use pbrs::{Parse, Serialize};
    use std::sync::Arc;

    let limit = SHARED_SEND_THRESHOLD;
    for (len, pad, share) in [
        (limit - 4, 0, false),
        (limit, 0, true),
        (2 * limit, 0, true),
        (limit, 3 * limit, false),
    ] {
        let mut expected = Message::new();
        let words = u32::try_from(len / 4)?;
        expected.set_packed_fixed32(0..words);
        let mut frame = expected.serialize()?;
        // Repeated writes to one scalar grow the root without retaining it.
        if pad != 0 {
            frame.extend([8, 1].repeat(pad / 2));
            expected.set_optional_int32(1);
        }
        let backing: Arc<[u8]> = frame.into();
        let owner = Arc::downgrade(&backing);
        let input = Bytes::from_owner(backing);
        let (parsed, _, bytes) = measure_storage(|| Message::parse_bytes(input));
        let parsed = parsed?;
        if share {
            assert!(bytes < len, "copied {len} bytes on shared input");
        }
        assert_eq!(owner.upgrade().is_some(), share);
        let mut copy = parsed.clone();
        drop(parsed);
        assert_eq!(copy.serialize()?, expected.serialize()?);
        assert!(copy.packed_fixed32().iter().eq(0..words));
        assert_eq!(owner.upgrade().is_some(), share);
        copy.packed_fixed32_mut().set(0, u32::MAX);
        assert!(owner.upgrade().is_none());
        expected.packed_fixed32_mut().set(0, u32::MAX);
        assert_eq!(copy.serialize()?, expected.serialize()?);
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn shared_fixed_runs_validate_and_release_on_merge() -> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3 as Message;
    use pbrs::rt::{Bytes, SHARED_SEND_THRESHOLD, encode_varint};
    use pbrs::{Parse, Serialize};
    use std::sync::Arc;

    // fixed32, fixed64, sfixed32, sfixed64, float and double.
    for field in 81..=86 {
        let run = |len: usize| {
            let mut buf = Vec::new();
            encode_varint(&mut buf, field * 8 + 2);
            encode_varint(&mut buf, len as u64);
            buf.resize(buf.len() + len, 0x36);
            buf
        };
        let mut data = run(SHARED_SEND_THRESHOLD);
        let invalid = run(SHARED_SEND_THRESHOLD + 1);
        assert!(Message::parse_bytes(Bytes::copy_from_slice(&invalid)).is_err());
        let mut bad_suffix = data.clone();
        bad_suffix.extend(invalid);
        assert!(Message::parse_bytes(Bytes::from(bad_suffix)).is_err());

        let backing: Arc<[u8]> = data.clone().into();
        let owner = Arc::downgrade(&backing);
        let parsed = Message::parse_bytes(Bytes::from_owner(backing))?;
        assert!(owner.upgrade().is_some());
        assert_eq!(parsed.serialize()?, data);
        drop(parsed);
        assert!(owner.upgrade().is_none());

        data.extend(run(8));
        let expected = Message::parse(&data)?.serialize()?;
        let backing: Arc<[u8]> = data.into();
        let owner = Arc::downgrade(&backing);
        let merged = Message::parse_bytes(Bytes::from_owner(backing))?;
        assert!(owner.upgrade().is_none());
        assert_eq!(merged.serialize()?, expected);
    }
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn split_fixed_runs_merge_without_copying_every_payload() -> Result<(), pbrs::ParseError> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::{Parse, Serialize};

    // Field 81, eight runs of 32 fixed32 values. Only the first run needs
    // an owned payload. Later runs can decode directly from the input.
    let mut wire = Vec::new();
    for start in (0..256_u32).step_by(32) {
        wire.extend_from_slice(&[0x8a, 5, 128, 1]);
        wire.extend((start..start + 32).flat_map(u32::to_le_bytes));
    }
    let (parsed, requests) = measure(|| TestAllTypesProto3::parse(black_box(&wire)));
    let message = parsed?;
    assert!(
        requests <= 5,
        "field, first payload and three vector sizes: {requests}"
    );
    assert!(message.packed_fixed32().iter().eq(0..256));

    let mut expected = vec![0x8a, 5, 128, 8];
    expected.extend((0..256_u32).flat_map(u32::to_le_bytes));
    let mut out = Vec::with_capacity(expected.len());
    let (len, size_allocations) = measure(|| black_box(&message).serialized_len());
    assert_eq!(len, expected.len());
    let (result, write_allocations) = measure(|| black_box(&message).encode(&mut out));
    assert!(result.is_ok());
    assert_eq!(out, expected);
    if cfg!(target_endian = "little") {
        assert_eq!((size_allocations, write_allocations), (0, 0));
    }

    wire.extend_from_slice(&[0x8a, 5, 1, 0]);
    assert!(TestAllTypesProto3::parse(&wire).is_err());
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn packed_setter_reuses_capacity_across_length_change() -> Result<(), pbrs::SerializeError> {
    use pbrs::Serialize;
    use pbrs::gencode::TestAllTypesProto3;

    let mut message = TestAllTypesProto3::new();
    message.set_packed_fixed32([42]);
    assert_eq!(message.serialize()?, [0x8a, 5, 4, 42, 0, 0, 0]);

    let mut batch = Vec::with_capacity(32);
    batch.extend(0..31_u32);
    message.set_packed_fixed32(black_box(batch));
    let mut before = vec![0x8a, 5, 124];
    before.extend((0..31_u32).flat_map(u32::to_le_bytes));
    assert_eq!(message.serialized_len(), before.len());
    assert_eq!(message.serialize()?, before);

    // Appending fits the moved vector, but 128 payload bytes need a two-byte length.
    let ((), requests) = measure(|| black_box(&mut message).packed_fixed32_mut().push(31));
    assert_eq!(requests, 0);
    let mut after = vec![0x8a, 5, 0x80, 1];
    after.extend((0..32_u32).flat_map(u32::to_le_bytes));
    assert_eq!(message.serialized_len(), after.len());
    assert_eq!(message.serialize()?, after);
    Ok(())
}

#[test]
fn extending_packed_values_preserves_input_and_invalidates_cached_bytes() {
    let mut fresh = pbrs::rt::PackedI64::new();
    fresh.as_mut().extend([1, 127]);
    assert_eq!(fresh.packed_bytes(), Some([1, 127].as_slice()));

    let mut parsed = pbrs::rt::PackedI64::new();
    assert!(parsed.append_bytes(&[1, 127]).is_ok());
    for values in [&mut fresh, &mut parsed] {
        values.as_mut().extend([128, 300]);
        assert_eq!(
            values.packed_bytes(),
            Some([1, 127, 128, 1, 172, 2].as_slice())
        );
        assert_eq!(
            values.iter().copied().collect::<Vec<_>>(),
            [1, 127, 128, 300]
        );
    }
}

#[test]
fn encoding_edited_packed_ids_skips_intermediate_buffer_growth() {
    let mut ids = pbrs::rt::PackedI64::new();
    for value in [0, 128, -1, i64::MAX, i64::MIN] {
        ids.as_mut().extend([value; 64]);
        let (reference, baseline) = measure(|| {
            let mut bytes = Vec::new();
            for &id in ids.iter() {
                pbrs::rt::encode_varint(&mut bytes, u64::from_ne_bytes(id.to_ne_bytes()));
            }
            bytes
        });
        let (bytes, requests) = measure(|| black_box(&ids).packed_bytes());
        assert_eq!(bytes, Some(reference.as_slice()));
        assert!(requests < baseline, "{requests} requests vs {baseline}");
        let (again, requests) = measure(|| black_box(&ids).packed_bytes());
        assert_eq!(requests, 0);
        assert_eq!(bytes, again);
    }
}

#[cfg(feature = "conformance")]
#[test]
fn empty_packed_setters_leave_absent_storage_unallocated() -> Result<(), pbrs::SerializeError> {
    use pbrs::{Serialize, gencode::TestAllTypesProto3};

    let mut message = TestAllTypesProto3::new();
    message.set_optional_int32(7);
    assert_eq!(message.serialize()?, [8, 7]);
    let mut polled = false;
    let empty = std::iter::from_fn(|| {
        polled = true;
        None::<bool>
    });
    let ((), calls) = measure(|| {
        black_box(&mut message).set_packed_int32([0_i32; 0]);
        black_box(&mut message).set_packed_bool(empty);
    });
    assert!(polled);
    assert_eq!(calls, 0);
    assert_eq!(message.serialize()?, [8, 7]);

    // A zero lower bound also permits a nonempty iterator.
    let mut next = Some(5);
    message.set_packed_int32(std::iter::from_fn(|| next.take()));
    assert_eq!(message.serialize()?, [8, 7, 0xda, 4, 1, 5]);
    message.set_packed_bool([true]);
    let ((), calls) = measure(|| message.set_packed_int32([0_i32; 0]));
    assert_eq!(calls, 0);
    assert!(message.packed_int32().is_empty());
    assert_eq!(message.serialize()?, [8, 7, 0xba, 5, 1, 1]);
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn replacing_an_unread_packed_field_with_empty_needs_no_allocation() -> Result<(), pbrs::ParseError>
{
    use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3};

    // Field 75 contains 4,096 one-byte values. Field 81 must survive the discard.
    let mut wire = vec![0xda, 4, 0x80, 0x20];
    wire.extend([1; 4096]);
    let keep = [0x8a, 5, 4, 42, 0, 0, 0];
    wire.extend(keep);
    let mut message = TestAllTypesProto3::parse(&wire)?;
    let ((), requests) = measure(|| black_box(&mut message).set_packed_int32([0_i32; 0]));
    assert_eq!(requests, 0);
    let mut out = Vec::new();
    assert!(message.encode(&mut out).is_ok());
    assert_eq!(out, keep);

    message.packed_int32_mut().push(9);
    out.clear();
    assert!(message.encode(&mut out).is_ok());
    assert_eq!(out, [0xda, 4, 1, 9, 0x8a, 5, 4, 42, 0, 0, 0]);
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn unchanged_packed_fixed32_forwards_without_allocating() -> Result<(), pbrs::ParseError> {
    use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3};

    let mut wire = vec![0x8a, 5, 64]; // Field 81, sixteen fixed32 values.
    wire.extend((0..16).flat_map(u32::to_le_bytes));
    let mut message = TestAllTypesProto3::parse(&wire)?;
    let mut out = Vec::with_capacity(wire.len());
    let mut forward = |msg: &TestAllTypesProto3, expected: &[u8]| {
        out.clear();
        let ((len, result), requests) = measure(|| {
            let msg = black_box(msg);
            (msg.serialized_len(), msg.encode(&mut out))
        });
        assert!(result.is_ok());
        assert_eq!(requests, 0);
        assert_eq!(len, expected.len());
        assert_eq!(out, expected);
    };

    // The first forward must leave an unread wire payload lazy.
    forward(&message, &wire);
    message.packed_fixed32_mut().set(15, u32::MAX);
    wire.truncate(wire.len() - 4);
    wire.extend(u32::MAX.to_le_bytes());
    assert_eq!(message.serialized_len(), wire.len());
    // Allow a first write to populate a cache before measuring a repeat.
    assert!(message.serialize().is_ok_and(|bytes| bytes == wire));
    forward(&message, &wire);
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn packed_size_before_edit_refreshes_the_payload() -> Result<(), pbrs::SerializeError> {
    use pbrs::{Serialize, gencode::TestAllTypesProto3};

    let mut message = TestAllTypesProto3::new();
    message.set_packed_fixed32(0..4095);
    // Size the original message but do not write it. Pushing one more word
    // grows the length varint from two bytes to three at 16 KiB.
    assert_eq!(message.serialized_len(), 2 + 2 + 4095 * 4);
    message.packed_fixed32_mut().push(4095);

    let mut expected = vec![0x55, 0x8a, 5, 0x80, 0x80, 1]; // Prefix, field 81, length.
    expected.extend((0..4096).flat_map(u32::to_le_bytes));
    let mut out = Vec::with_capacity(expected.len());
    out.push(0x55);
    for edit in [false, true] {
        if edit {
            // A same-length edit must also invalidate the cached payload.
            message.packed_fixed32_mut().set(0, u32::MAX);
            expected[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
        }
        for repeat in [false, true] {
            out.truncate(1);
            let ((len, result), calls) = measure(|| {
                let msg = black_box(&message);
                (msg.serialized_len(), msg.encode(&mut out))
            });
            result?;
            assert_eq!(len + 1, expected.len());
            assert_eq!(out, expected);
            // Little-endian values already have their wire representation.
            // The portable encoder can cache a conversion on the first write.
            if repeat || cfg!(target_endian = "little") {
                assert_eq!(calls, 0);
            }
        }
    }
    Ok(())
}

#[cfg(feature = "conformance")]
#[test]
fn packed_fixed32_refill_reuses_storage_after_writing() {
    use pbrs::{Serialize, gencode::TestAllTypesProto3};

    let mut message = TestAllTypesProto3::new();
    message.set_packed_fixed32(0..256);
    let mut out = Vec::new();
    assert!(message.encode(&mut out).is_ok());

    // Alternate sizes so both the cached length and the old payload must change.
    for words in [16, 256] {
        let mut expected = vec![0x8a, 5]; // Packed fixed32, field 81.
        if words == 16 {
            expected.push(64);
        } else {
            expected.extend([0x80, 8]);
        }
        expected.extend((1..=words).flat_map(u32::to_le_bytes));

        let ((), requests) = measure(|| {
            let mut values = black_box(&mut message).packed_fixed32_mut();
            values.clear();
            values.extend(1..=words);
        });
        assert_eq!(requests, 0);

        // A write can populate the encoded cache. The next one should reuse it.
        for repeat in [false, true] {
            out.clear();
            let (result, requests) = measure(|| black_box(&message).encode(&mut out));
            assert!(result.is_ok());
            assert_eq!(out, expected);
            if repeat {
                assert_eq!(requests, 0);
            }
        }
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn one_byte_values_stay_shareable_after_detaching() {
    use pbrs::rt::{Bytes, LazyBytes, Wire};

    let input = Bytes::from_owner(vec![0, 0x80, 0xff]);
    let wire = Wire::from_bytes(input.clone());
    let mut slot = Some(wire.clone());
    let ((direct, mapped), calls) = measure(|| {
        let direct = LazyBytes::from_parse_span(&mut slot, &input, 1, 2);
        let mapped = LazyBytes::from_wire_span(&wire, 1, 2);
        (direct.as_shared(), mapped.shared_bytes())
    });
    assert_eq!(calls, 0);
    assert_eq!(&direct[..], &[0x80]);
    assert_eq!(mapped.as_ref(), Some(&direct));
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn one_byte_values_need_no_more_storage_requests_than_empty_values()
-> Result<(), Box<dyn std::error::Error>> {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::{Bytes, encode_len_field};
    use pbrs::{Parse, Serialize};

    let parse = |width| {
        let mut input = Vec::new();
        for byte in 0..=u8::MAX {
            encode_len_field(&mut input, 45, &[byte][..width]);
        }
        let input = Bytes::from_owner(input);
        let (message, calls, bytes) =
            measure_storage(|| TestAllTypesProto3::parse_bytes(input.clone()));
        (message, calls, bytes, input)
    };
    let (empty, calls, bytes, _) = parse(0);
    assert_eq!(empty?.repeated_bytes().len(), 256);
    let (decoded, next_calls, next_bytes, wire) = parse(1);
    let decoded = decoded?;
    assert_eq!(decoded.serialize()?, wire);
    assert!(
        next_calls <= calls && next_bytes <= bytes,
        "empty values used {calls} requests / {bytes} bytes, one-byte values used \
         {next_calls} requests / {next_bytes} bytes"
    );
    Ok(())
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn repeated_runs_ignore_unrelated_payload_size() {
    use pbrs::gencode::{FieldMask, ListValue, TestAllTypesProto3};
    use pbrs::rt::{Bytes, encode_len_field};
    use pbrs::{Parse, Serialize};

    fn check<M: Parse + Serialize>(field: u32, sibling: u32, items: &[&[u8]], counts: &[usize]) {
        let mut other = Vec::new();
        encode_len_field(&mut other, sibling, &[7; 4096]);
        for shared in [false, true] {
            let parse = |wire: Vec<u8>| {
                let wire = Bytes::from_owner(wire);
                let (message, calls, bytes) = measure_storage(|| {
                    if shared {
                        M::parse_bytes(wire.clone())
                    } else {
                        M::parse(&wire)
                    }
                });
                (message.unwrap().serialize().unwrap(), calls, bytes)
            };
            // Same message in both orders. Moving the large field behind
            // the run must not inflate its initial reservation.
            for &n in counts {
                let mut run = Vec::new();
                for i in 0..n {
                    encode_len_field(&mut run, field, items[i % items.len()]);
                }
                let (before, calls, bytes) = parse([other.as_slice(), &run].concat());
                let (after, next_calls, next_bytes) = parse([run.as_slice(), &other].concat());
                assert_eq!(before, after);
                assert!(
                    next_bytes <= bytes && next_calls <= calls,
                    "field {field}, shared={shared}, n={n}: \
                         {calls} calls / {bytes} bytes -> {next_calls} calls / {next_bytes} bytes"
                );
            }
        }
    }

    let counts = &[1, 2, 4, 32];
    for items in [[b"a".as_slice(); 4], [b"", b"abc", b"a", &[b'a'; 128]]] {
        check::<FieldMask>(1, 2, &items, counts); // paths, then an unknown field
        check::<TestAllTypesProto3>(44, 15, &items, counts); // repeated_string, optional_bytes
        check::<TestAllTypesProto3>(45, 15, &items, counts); // repeated_bytes, optional_bytes
    }
    // ListValue.values and TestAllTypesProto3.repeated_nested_message.
    // A 127-byte string makes a child with a two-byte length.
    let mut long = Vec::new();
    encode_len_field(&mut long, 3, &[b'a'; 127]);
    let short = &[1, 2, 3];
    for item in [b"".as_slice(), b"\x20\x01"] {
        check::<ListValue>(1, 2, &[item, &long, item], short);
        check::<ListValue>(1, 2, &[item], short);
    }
    check::<TestAllTypesProto3>(48, 15, &[b"\x08\x01", b"\x08\x02", b""], short);
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn repeated_child_growth_ignores_large_sibling_size() {
    use pbrs::gencode::{NestedMessage, TestAllTypesProto3};
    use pbrs::rt::{Bytes, encode_len_field};
    use pbrs::{ClearAndParse, Parse};

    let check = |extra: u8, wide: bool, size: usize| {
        let mut data = Vec::new();
        for v in 1..=3 {
            encode_len_field(&mut data, 48, &[8, v]);
        }
        let mut fourth = vec![8, 4];
        if wide {
            // An unknown field takes the child length to 128.
            encode_len_field(&mut fourth, 7, &[0; 124]);
        }
        encode_len_field(&mut data, 48, &fourth);
        encode_len_field(&mut data, 15, &vec![7; size]);
        for v in 5..=4 + extra {
            encode_len_field(&mut data, 48, &[8, v]);
        }
        let input = Bytes::from_owner(data);
        let (m, calls, bytes) = measure_storage(|| TestAllTypesProto3::parse_bytes(input.clone()));
        let mut m = m.unwrap();
        assert_eq!(m.optional_bytes().len(), size);
        assert!(
            m.repeated_nested_message()
                .iter()
                .map(|kid| kid.a())
                .eq(1..=i32::from(4 + extra))
        );
        let (_, append_calls) =
            measure(|| m.repeated_nested_message_mut().push(NestedMessage::new()));
        let (result, merge_calls) = measure(|| m.merge_from_bytes(b"\x82\x03\x02\x08\x67"));
        result.unwrap();
        if extra <= 8 {
            assert_eq!((append_calls, merge_calls), (0, 0));
        }
        let kids = m.repeated_nested_message();
        assert_eq!(kids.len(), usize::from(extra) + 6);
        assert_eq!(kids.get(kids.len() - 1).unwrap().a(), 103);
        (calls, bytes)
    };
    for wide in [false, true] {
        for extra in [0, 1, 4, 8, 16] {
            assert_eq!(
                check(extra, wide, 4096),
                check(extra, wide, 65536),
                "4 + {extra} children, wide={wide}"
            );
        }
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn repeated_child_refill_preserves_siblings_and_merged_prefix() {
    use pbrs::gencode::{NestedMessage, TestAllTypesProto3};
    use pbrs::rt::{Bytes, encode_len_field};
    use pbrs::{ClearAndParse, Parse, Serialize};

    fn refill(m: &mut TestAllTypesProto3) -> (usize, usize) {
        let mut child = NestedMessage::new();
        child.set_a(101);
        let (_, calls, bytes) = measure_storage(|| m.repeated_nested_message_mut().push(child));
        let (result, merge_calls) = measure(|| m.merge_from_bytes(b"\x82\x03\x02\x08\x67"));
        result.unwrap();
        assert_eq!(merge_calls, 0);
        (calls, bytes)
    }

    let fresh = refill(&mut TestAllTypesProto3::new());
    let mut sibling = Vec::new();
    encode_len_field(&mut sibling, 15, &[7; 4096]);
    for (extra, wide) in [(0, false), (10, false), (16, false), (16, true)] {
        let mut input = Vec::new();
        for i in 1..=5 + extra {
            let mut child = vec![8, i];
            if wide && i == 5 {
                encode_len_field(&mut child, 7, &[0; 124]);
                assert_eq!(child.len(), 128);
            }
            encode_len_field(&mut input, 48, &child);
            if i == 5 {
                input.extend_from_slice(&sibling);
            }
        }
        let input = Bytes::from_owner(input);
        for reuse in [true, false] {
            let mut m = TestAllTypesProto3::parse_bytes(input.clone()).unwrap();
            assert!(
                m.repeated_nested_message()
                    .iter()
                    .map(|v| v.a())
                    .eq(1..=5 + i32::from(extra))
            );
            assert_eq!(m.serialized_len(), input.len());
            if reuse {
                m.repeated_nested_message_mut().clear();
            } else {
                m.set_repeated_nested_message([] as [NestedMessage; 0]);
            }
            assert_eq!(m.serialize().unwrap(), sibling);
            // A replacement should have the same first insert cost as a fresh list.
            assert_eq!(refill(&mut m), if reuse { (0, 0) } else { fresh });
            // The next merge completes 105 before the truncated final child.
            assert!(
                m.merge_from_bytes(b"\x82\x03\x02\x08\x69\x82\x03\x80")
                    .is_err()
            );
            assert!(
                m.repeated_nested_message()
                    .iter()
                    .map(|v| v.a())
                    .eq([101, 103, 105])
            );
            assert_eq!(m.optional_bytes(), &[7; 4096]);
        }
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn repeated_child_merge_keeps_completed_children_on_error() {
    use pbrs::gencode::TestAllTypesProto3;
    use pbrs::rt::Bytes;
    use pbrs::{ClearAndParse, Parse};

    for shared in [false, true] {
        // The speculative length check for the fourth child must not
        // reject a truncated field before merging its three predecessors.
        let mut list = pbrs::gencode::ListValue::new();
        let mut truncated = b"\x0a\x00\x0a\x00\x0a\x00\x0a\x80\x01".to_vec();
        truncated.extend_from_slice(&[0; 32]);
        let result = if shared {
            list.merge_from_bytes_shared(Bytes::from_owner(truncated))
        } else {
            list.merge_from_bytes(&truncated)
        };
        assert!(result.is_err());
        assert_eq!(list.values().len(), 3);

        let mut m = TestAllTypesProto3::parse(b"\x82\x03\x02\x08\x01").unwrap();
        // First a non-minimal length, then a non-minimal tag for field 48.
        // The last child's outer length is valid, but its varint is missing.
        let input = b"\x82\x03\x02\x08\x02\x82\x03\x80\x00\x82\x83\x00\x02\x08\x03\x82\x03\x01\x08";
        let result = if shared {
            m.merge_from_bytes_shared(Bytes::from_static(input))
        } else {
            m.merge_from_bytes(input)
        };
        assert!(result.is_err());
        let values: Vec<_> = m.repeated_nested_message().iter().map(|k| k.a()).collect();
        assert_eq!(values, [1, 2, 0, 3]);
        m.repeated_nested_message_mut()
            .push(pbrs::gencode::NestedMessage::new());
        assert_eq!(m.repeated_nested_message().len(), 5);
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn repeated_string_reservation_is_only_a_hint() {
    use pbrs::gencode::FieldMask;
    use pbrs::{Parse, Serialize};

    // Equal-sized adjacent entries still get one initial reservation.
    let wire = [0x0a, 1, b'a'].repeat(256);
    let (_, few) = measure(|| FieldMask::parse(&wire[..12]).unwrap());
    for n in [32, 33, 256] {
        let (many, calls) = measure(|| FieldMask::parse(&wire[..3 * n]).unwrap());
        assert_eq!(many.paths().len(), n);
        assert!(
            calls <= few,
            "{calls} allocations for {n} paths vs {few} for four"
        );
    }

    // A non-minimal tag misses the reservation check but still adds a path.
    let parsed = FieldMask::parse(b"\x0a\x01a\x8a\x00\x01b").unwrap();
    assert_eq!(parsed.serialize().unwrap(), b"\x0a\x01a\x0a\x01b");
    assert!(FieldMask::parse(b"\x0a\x01a\x0a\x04b").is_err());
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn repeated_length_lookahead_preserves_merge_order_and_errors() {
    use pbrs::gencode::FieldMask;
    use pbrs::rt::{Bytes, encode_len_field};
    use pbrs::{ClearAndParse, Parse, Serialize};

    let mut run = Vec::new();
    for n in [0, 1, 127, 128, 16_383, 16_384, 0] {
        encode_len_field(&mut run, 1, &vec![b'z'; n]);
    }
    let mut expected = b"\x0a\x01p".to_vec();
    expected.extend_from_slice(&run);
    // Non-minimal length for "x", followed by another canonical item.
    run.extend_from_slice(b"\x0a\x81\x00x\x0a\x01y");
    expected.extend_from_slice(b"\x0a\x01x\x0a\x01y");
    for shared in [false, true] {
        let mut paths = FieldMask::parse(b"\x0a\x01p").unwrap();
        if shared {
            paths
                .merge_from_bytes_shared(Bytes::copy_from_slice(&run))
                .unwrap();
        } else {
            paths.merge_from_bytes(&run).unwrap();
        }
        assert_eq!(paths.serialize().unwrap(), expected);
    }

    // Lookahead can stop early. The caller must still see the first bad item.
    for bad in [
        b"\x0a\x80".as_slice(),
        b"\x0a\x03a",
        b"\x0a\x01\xff",
        b"\x0a\x80\x01a",
    ] {
        let mut paths = FieldMask::new();
        let input = [b"\x0a\x01a\x0a\x01b".as_slice(), bad].concat();
        assert!(paths.merge_from_bytes(&input).is_err());
        assert_eq!(paths.serialize().unwrap(), b"\x0a\x01a\x0a\x01b");
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn long_string_runs_retain_the_valid_merge_prefix() {
    use pbrs::gencode::FieldMask;
    use pbrs::rt::{Bytes, Wire};
    use pbrs::{Parse, Serialize};

    let seed = b"\x0a\x01s";
    for n in [63, 64, 65] {
        let valid = b"\x0a\x03\xe6\x9d\xb1".repeat(n);
        for shared in [false, true] {
            for i in 0..n {
                let mut input = valid.clone();
                input[5 * i + 4] = 0xff;
                let mut paths = FieldMask::parse(seed).unwrap();
                let mut parent = shared.then(|| Wire::from_bytes(Bytes::copy_from_slice(&input)));
                let mut pos = 0;
                assert!(
                    paths
                        .merge_inner(&input, &mut parent, &mut pos, 0, true, None)
                        .is_err()
                );
                assert_eq!(pos, 5 * (i + 1));
                drop(parent);
                assert_eq!(
                    paths.serialize().unwrap(),
                    [seed.as_slice(), &valid[..5 * i]].concat()
                );
            }
        }
    }
}

#[cfg(all(feature = "conformance", pbrs_std))]
#[test]
fn long_string_runs_respect_wire_boundaries() {
    use pbrs::gencode::{FieldMask, TestAllTypesProto2, TestAllTypesProto3};
    use pbrs::rt::{Bytes, encode_len_field};
    use pbrs::{ClearAndParse, Parse, Serialize};

    let mut input = Vec::new();
    for n in [0, 1, 23, 24, 25, 26, 127].into_iter().cycle().take(65) {
        encode_len_field(&mut input, 1, &vec![b'a'; n]);
    }
    for bad in [
        b"\x0a\x01\xc2\x0a\x01\x80".as_slice(), // a split character
        b"\x0a\x80",                            // missing final length byte
        b"\x0a\x02x",                           // incomplete payload
        b"\x0a\xff\xff\xff\xff\xff\xff\xff\xff\xff\x02",
    ] {
        let bytes = [input.as_slice(), bad].concat();
        for shared in [false, true] {
            let mut msg = FieldMask::new();
            let result = if shared {
                msg.merge_from_bytes_shared(Bytes::copy_from_slice(&bytes))
            } else {
                msg.merge_from_bytes(&bytes)
            };
            assert!(result.is_err());
            assert_eq!(msg.serialize().unwrap(), input);
        }
    }

    // A long length or overlong length must fall back to the regular span
    // reader. An overlong tag ends lookahead, then starts another run.
    let mut long = Vec::new();
    encode_len_field(&mut long, 1, &[b'x'; 257]);
    // The first length is outside the checked range. A two-byte varint
    // there still permits one check across these 64 complete strings.
    let mut first_long = long.clone();
    first_long.extend_from_slice(&b"\x0a\x01x".repeat(63));
    for parsed in [
        FieldMask::parse(&first_long),
        FieldMask::parse_bytes(Bytes::copy_from_slice(&first_long)),
    ] {
        assert_eq!(parsed.unwrap().serialize().unwrap(), first_long);
    }

    for (middle, canonical) in [
        (long.as_slice(), long.as_slice()),
        (b"\x0a\x81\x00b", b"\x0a\x01b".as_slice()),
        (b"\x8a\x00\x01b", b"\x0a\x01b"),
    ] {
        let bytes = [input.as_slice(), middle, &input].concat();
        let parsed = FieldMask::parse_bytes(Bytes::from(bytes)).unwrap();
        assert_eq!(
            parsed.serialize().unwrap(),
            [input.as_slice(), canonical, &input].concat()
        );
    }

    // An unrelated field stays outside both runs and survives serialization.
    let bytes = [input.as_slice(), b"\x10\x01", &input].concat();
    assert_eq!(
        FieldMask::parse(&bytes).unwrap().serialize().unwrap(),
        [input.as_slice(), &input, b"\x10\x01"].concat()
    );

    // A two-byte tag starts with a continuation byte. Keep it out of
    // batched validation, including for strings with validation disabled.
    let wide = b"\xe2\x02\x01\xc2".repeat(65); // repeated string field 44
    assert!(TestAllTypesProto3::parse(&wide).is_err());
    assert_eq!(
        TestAllTypesProto2::parse(&wide)
            .unwrap()
            .serialize()
            .unwrap(),
        wide
    );
}

/// A field that no write has created yet prints as the empty list it is.
#[cfg(feature = "conformance")]
#[test]
fn absent_collections_print_as_empty_lists() {
    use pbrs::gencode::TestAllTypesProto3;
    let mut msg = TestAllTypesProto3::new();
    assert_eq!(format!("{:?}", msg.repeated_string_mut()), "[]");
    assert_eq!(format!("{:?}", msg.map_string_string_mut()), "[]");
    msg.repeated_string_mut().push("a");
    assert_ne!(format!("{:?}", msg.repeated_string_mut()), "[]");
}
