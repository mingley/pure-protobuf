// Run from the measurement folder after generating child.fds.
use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use std::sync::Arc;

fn main() {
    let pool = Arc::new(
        DescriptorPool::from_file_descriptor_set(&std::fs::read("child.fds").unwrap()).unwrap(),
    );
    let parent = pool.get_message("nested.Parent").unwrap();
    let wire = [10, 0, 10, 8, 11, 16, 100, 26, 2, 8, 42, 12];
    let message = DynamicMessage::parse_with_pool(parent, Some(pool), &wire).unwrap();
    let children = message.get_repeated(1).unwrap();
    assert_eq!(children.len(), 2);
    let Value::Message(set) = &children[1] else {
        panic!("expected a MessageSet");
    };
    let Some(Value::Message(payload)) = set.get_extension(100) else {
        panic!("expected a registered extension");
    };
    assert_eq!(payload.get_singular(1), Some(&Value::Int32(42)));
    assert_eq!(message.serialized_len(), wire.len());
    assert_eq!(message.serialize().unwrap(), wire);
    let mut output = [0u8; 12];
    message.encode(&mut &mut output[..]).unwrap();
    assert_eq!(output, wire);
}
