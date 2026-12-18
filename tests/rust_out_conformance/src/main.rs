#![expect(
    clippy::unused_io_amount,
    reason = "run the pinned Google driver unchanged"
)]

// Compile Google's original Rust testee with its generated message modules.
include!(concat!(env!("OUT_DIR"), "/modules.rs"));
#[cfg(not(feature = "registered-extensions"))]
include!("../../../third_party/protobuf/conformance/conformance_rust.rs");

// The registered variant installs the schema before entering the same driver.
// Neither the generated code nor the upstream testee is patched.
#[cfg(feature = "registered-extensions")]
mod upstream {
    use super::*;
    include!("../../../third_party/protobuf/conformance/conformance_rust.rs");

    pub(super) fn run() {
        main();
    }
}

#[cfg(feature = "registered-extensions")]
fn main() {
    extension_registry().install().unwrap();
    upstream::run();
}

#[cfg(test)]
mod extensions;
