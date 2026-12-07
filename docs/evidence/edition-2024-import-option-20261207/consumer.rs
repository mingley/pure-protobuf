mod generated {
    include!("item.rs");
}

use generated::{FILE_DESCRIPTOR_SET, FileDescriptorSet, Item};
use pbrs::{Parse, Serialize};

fn main() {
    let mut item = Item::new();
    assert!(!item.has_quantity());
    assert!(item.serialize().unwrap().is_empty());
    item.set_quantity(0);
    assert!(item.has_quantity());
    let expected = [8, 0];
    assert_eq!(item.serialize().unwrap(), expected);
    let parsed = Item::parse(&expected).unwrap();
    assert!(parsed.has_quantity());
    assert_eq!(parsed.quantity(), 0);

    let descriptors = FileDescriptorSet::parse(FILE_DESCRIPTOR_SET).unwrap();
    let file = descriptors
        .file()
        .iter()
        .find(|file| file.name().as_bytes() == b"item.proto")
        .unwrap();
    assert_eq!(file.edition().0, 1001);
    assert!(file.dependency().is_empty());
    assert_eq!(file.option_dependency().len(), 1);
    assert_eq!(
        file.option_dependency().get(0).unwrap().as_bytes(),
        b"options.proto"
    );
    assert!(file.options().has_build_label());
    assert_eq!(file.options().build_label().as_bytes(), b"edition-gate");

    let pool = pbrs::DescriptorPool::from_file_descriptor_set(FILE_DESCRIPTOR_SET).unwrap();
    assert_eq!(pool.file_edition("item.proto"), Some(1001));
    assert!(pool.get_message("inventory.Item").is_some());
    assert!(pool.get_extension("label.build_label").is_some());
    assert_eq!(
        pool.file_for_extension("google.protobuf.FileOptions", 51001),
        Some("options.proto")
    );
}
