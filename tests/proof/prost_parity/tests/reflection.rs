use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use prost::Message;
use prost_reflect::{
    DescriptorPool as ProstPool, DynamicMessage as ProstMessage, Value as ProstValue,
};

#[test]
fn both_reflection_apis_edit_the_same_message_and_preserve_unknown_values() {
    let descriptors = include_bytes!(concat!(env!("OUT_DIR"), "/proof.fds")).as_slice();
    let native_pool = DescriptorPool::from_file_descriptor_set(descriptors).unwrap();
    let native_desc = native_pool.get_message("proof.Corpus").unwrap();
    let prost_pool = ProstPool::decode(descriptors).unwrap();
    let prost_desc = prost_pool.get_message_by_name("proof.Corpus").unwrap();

    // Known string "ada", explicitly present zero, and field 100 (unknown varint 7).
    let wire = [0x72, 3, b'a', b'd', b'a', 0xb0, 1, 0, 0xa0, 6, 7];
    let text = native_desc.field_by_name("text").unwrap().number;
    let present = native_desc.field_by_name("present").unwrap().number;
    let mut native = DynamicMessage::parse_with(native_desc.clone(), &wire).unwrap();
    assert_eq!(
        native.get_singular(text),
        Some(&Value::String("ada".into()))
    );
    assert_eq!(native.get_singular(present), Some(&Value::Int32(0)));
    native.set(text, Value::String("first edit".into()));

    let native_wire = native.serialize().unwrap();
    let mut peer = ProstMessage::decode(prost_desc, native_wire.as_slice()).unwrap();
    assert_eq!(
        peer.get_field_by_name("text").as_deref(),
        Some(&ProstValue::String("first edit".into()))
    );
    assert!(peer.has_field_by_name("present"));
    assert_eq!(
        peer.get_field_by_name("present").as_deref(),
        Some(&ProstValue::I32(0))
    );
    peer.clear_field_by_name("present");
    peer.try_set_field_by_name("text", ProstValue::String("second edit".into()))
        .unwrap();

    let returned = DynamicMessage::parse_with(native_desc, &peer.encode_to_vec()).unwrap();
    assert_eq!(
        returned.get_singular(text),
        Some(&Value::String("second edit".into()))
    );
    assert!(!returned.has(present));
    let mut unknown = Vec::new();
    returned.unknown_fields().encode(&mut unknown);
    assert_eq!(unknown, [0xa0, 6, 7]);
}
