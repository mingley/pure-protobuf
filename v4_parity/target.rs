/// What the cases run on. A case that compares against this constant marks a
/// difference that the README lists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// Google's generator and crate, on C upb.
    Google,
    /// Google's generator on a pbrs kernel.
    RustOut,
    /// Bindings from the pbrs generator.
    Native,
    /// Google's generator on the kernel with fixed offsets.
    Fixed,
}

pub const TARGET: Target = match env!("CARGO_PKG_NAME").as_bytes() {
    b"v4_parity_google" => Target::Google,
    b"v4_parity_rust_out" if cfg!(feature = "fixed-kernel") => Target::Fixed,
    b"v4_parity_rust_out" => Target::RustOut,
    b"v4_parity_native" => Target::Native,
    _ => panic!("name the target of this crate"),
};

/// `m` as bytes in the order of its fields. The kernel with fixed offsets writes
/// a message that did not change as it was read, in whatever order that was.
pub fn canonical<T: protobuf::Message + Default>(m: &T) -> Vec<u8> {
    if TARGET != Target::Fixed {
        return m.serialize().unwrap();
    }
    let mut copy = T::default();
    copy.merge_from(m);
    copy.serialize().unwrap()
}
