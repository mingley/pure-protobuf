#![expect(
    clippy::unused_io_amount,
    reason = "run the pinned Google driver unchanged"
)]

// Compile Google's original Rust testee with its generated message modules.
include!(concat!(env!("OUT_DIR"), "/modules.rs"));
include!("../../../third_party/protobuf/conformance/conformance_rust.rs");
