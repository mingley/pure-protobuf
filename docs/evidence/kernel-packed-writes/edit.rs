fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let output = std::path::Path::new(&args[2]);
    let input = std::fs::read(&args[1]).unwrap();
    let mut value = Batch::parse(&input).unwrap();
    let baseline = value.clone();
    value.signed32_mut().push(i32::MIN);
    value.signed64_mut().push(i64::MAX);
    value.floats_mut().push(f32::from_bits(0x7fa1_1234));
    value.doubles_mut().push(f64::from_bits(0x7ff0_0000_0000_0001));
    value.words_mut().set(3, 0x1234_5678);
    value.longs_mut().set(1, 0xabcd_ef12_3456_7890);
    assert_eq!(value.signed32().get(256), Some(i32::MIN));
    assert_eq!(value.signed64().get(256), Some(i64::MAX));
    assert_eq!(value.words().get(3), Some(0x1234_5678));
    assert_eq!(value.longs().get(1), Some(0xabcd_ef12_3456_7890));
    assert_eq!(baseline.serialize().unwrap(), input);
    let first = value.serialize().unwrap();
    assert_eq!(value.serialized_len(), first.len());
    std::fs::write(output.join("append"), first).unwrap();
    value.signed32_mut().set(0, i32::MAX);
    value.signed64_mut().set(0, i64::MIN);
    let clone = value.clone();
    drop(value);
    let second = clone.serialize().unwrap();
    assert_eq!(clone.serialized_len(), second.len());
    std::fs::write(output.join("replace"), second).unwrap();
}
