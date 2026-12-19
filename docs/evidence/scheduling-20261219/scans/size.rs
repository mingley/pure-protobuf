use std::mem::{size_of, size_of_val};
fn main() {
    let bytes = pbrs::RepeatedView::<pbrs::ProtoBytes>::from_slice(&[]);
    let scalar = pbrs::RepeatedView::<u32>::from_slice(&[]);
    println!(
        "owner {} bytes view {} iterator {} scalar view {} iterator {}",
        size_of::<pbrs::__internal::runtime::OwnedMessageInner<()>>(),
        size_of_val(&bytes),
        size_of_val(&bytes.iter()),
        size_of_val(&scalar),
        size_of_val(&scalar.iter()),
    );
}
