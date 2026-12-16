// Public callers for setter, materialization and owner lifetime controls.
use pbrs::Repeated;
use pbrs::rt::{Bytes, Packed, PackedCodec, PackedFx64, PackedI64, PackedU32, ParseError, Wire};
use std::{cell::Cell, marker::PhantomData, sync::Arc};

struct Marker;
impl PackedCodec for Marker {
    type Elem = PhantomData<Cell<()>>;

    fn validate(_: &[u8]) -> Result<(), ParseError> {
        Ok(())
    }

    fn decode(data: &[u8], out: &mut Vec<Self::Elem>) -> Result<(), ParseError> {
        out.extend(data.iter().map(|_| PhantomData));
        Ok(())
    }

    fn encode(values: &[Self::Elem], out: &mut Vec<u8>) {
        out.extend(values.iter().map(|_| 1));
    }
}

fn main() {
    fn send<T: Send>() {}
    fn sync<T: Sync>() {}
    send::<Packed<Marker>>();
    send::<PackedU32>();
    sync::<PackedU32>();

    // A non-Sync element can still move between threads.
    let mut custom = Packed::<Marker>::new();
    custom.append_bytes(&[1, 1, 1]).unwrap();
    assert_eq!(custom.iter().count(), 3);
    let copy = custom.clone();
    custom.push(PhantomData);
    assert_eq!(copy.iter().count(), 3);
    assert_eq!(copy.packed_bytes().unwrap(), [1, 1, 1]);

    for n in 0..=16 {
        let values: Vec<u32> = (0..n).collect();
        let mut field = PackedU32::from_repeated(Repeated::from_vec(values.clone()));
        let mut copy = field.clone();
        let mut other = copy.clone();
        field.push(99);
        copy.reserve(1);
        copy.push(100);
        assert_eq!(field.iter().last(), Some(&99));
        assert_eq!(copy.iter().last(), Some(&100));
        assert!(other.iter().copied().eq(values));
        other.append_bytes(&[17]).unwrap();
        assert_eq!(other.iter().last(), Some(&17));
    }

    // Reuse the exact canonical payload until the clone detaches.
    let input: Arc<[u8]> = [1, 2, 3].into();
    let owner = Arc::downgrade(&input);
    let buffer = input.as_ptr();
    let mut packed = PackedU32::new();
    packed
        .append_wire(Wire::from_bytes(Bytes::from_owner(input)))
        .unwrap();
    assert!(packed.iter().copied().eq([1, 2, 3]));
    let mut copy = packed.clone();
    drop(packed);
    assert!(owner.upgrade().is_some());
    assert_eq!(copy.packed_bytes().unwrap().as_ptr(), buffer);
    copy.push(4);
    assert!(owner.upgrade().is_none());
    assert_eq!(copy.packed_bytes().unwrap(), [1, 2, 3, 4]);

    // Overlong one, then unsigned 2^32 narrowing to zero.
    let mut narrow = PackedU32::new();
    narrow
        .append_bytes(&[0x81, 0, 0x80, 0x80, 0x80, 0x80, 0x10])
        .unwrap();
    assert_eq!(narrow.packed_bytes().unwrap(), [1, 0]);
    assert!(narrow.iter().copied().eq([1, 0]));
    let mut changed = narrow.clone();
    assert_eq!(changed.packed_bytes().unwrap(), [1, 0]);
    changed.as_mut().set(1, 42);
    assert_eq!(changed.packed_bytes().unwrap(), [1, 42]);
    assert_eq!(narrow.packed_bytes().unwrap(), [1, 0]);

    let mut signed = PackedI64::new();
    signed.append_bytes(&[0x81, 0]).unwrap();
    assert_eq!(signed.packed_bytes().unwrap(), [1]);
    assert!(signed.iter().copied().eq([1]));
    let mut split = signed.clone();
    split.append_bytes(&[0x82, 0]).unwrap();
    assert_eq!(signed.packed_bytes().unwrap(), [1]);
    assert_eq!(split.packed_bytes().unwrap(), [1, 2]);

    let mut fixed = PackedFx64::new();
    fixed.append_fixed_run(&1u64.to_le_bytes()).unwrap();
    assert!(fixed.iter().copied().eq([1]));
    let mut fixed_copy = fixed.clone();
    fixed_copy.append_fixed_run(&2u64.to_le_bytes()).unwrap();
    assert_eq!(fixed.packed_bytes().unwrap(), 1u64.to_le_bytes());
    assert!(fixed_copy.iter().copied().eq([1, 2]));
    println!("Packed value controls passed");
}
