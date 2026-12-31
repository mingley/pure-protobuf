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
}

pub const TARGET: Target = match env!("CARGO_PKG_NAME").as_bytes() {
    b"v4_parity_google" => Target::Google,
    b"v4_parity_rust_out" => Target::RustOut,
    b"v4_parity_native" => Target::Native,
    _ => panic!("name the target of this crate"),
};
