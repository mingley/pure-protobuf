fn main() {
    use pbrs::rt::{Bytes, PackedU32, Wire};
    use std::sync::Arc;

    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut expected = vec![7; n - 1];
    let input: Arc<[u8]> = expected.as_slice().into();
    let owner = Arc::downgrade(&input);
    let mut field = PackedU32::new();
    field
        .append_wire(Wire::from_bytes(Bytes::from_owner(input)))
        .unwrap();
    assert_eq!(field.packed_bytes().unwrap(), expected);
    let mut fields = vec![field.clone(); 1024];
    for copy in &mut fields {
        copy.push(42);
    }
    assert_eq!(field.packed_bytes().unwrap(), expected);
    drop(field);
    assert!(owner.upgrade().is_none());
    expected.push(42);
    let write = |values: &[PackedU32], bytes: &[u8]| {
        let ((), calls, size) = measure_storage(|| {
            for field in values {
                assert_eq!(black_box(field).packed_bytes().unwrap(), bytes);
            }
        });
        (calls, size)
    };
    let first = write(&fields, &expected);
    assert_eq!(write(&fields, &expected), (0, 0));
    for copy in &mut fields {
        copy.as_mut().set(0, 8);
    }
    expected[0] = 8;
    let second = write(&fields, &expected);
    assert_eq!(write(&fields, &expected), (0, 0));
    println!("{n} {} {} {} {}", first.0, first.1, second.0, second.1);
}
