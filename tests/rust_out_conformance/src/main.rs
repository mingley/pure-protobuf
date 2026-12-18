#![expect(
    clippy::unused_io_amount,
    reason = "include the pinned Google driver unchanged"
)]

// Compile Google's original Rust testee with its generated message modules.
include!(concat!(env!("OUT_DIR"), "/modules.rs"));
#[cfg(not(feature = "registered-extensions"))]
include!("../../../third_party/protobuf/conformance/conformance_rust.rs");

// The formats adapter reuses the upstream framing functions and binary
// handler. Stock and registration-only builds both run Google's main.
#[cfg(feature = "formats")]
mod formats;

#[cfg(feature = "registered-extensions")]
#[cfg_attr(
    feature = "formats",
    allow(
        dead_code,
        reason = "the formats adapter uses the upstream framing loop helpers and binary handler"
    )
)]
mod upstream {
    use super::*;
    include!("../../../third_party/protobuf/conformance/conformance_rust.rs");

    #[cfg(not(feature = "formats"))]
    pub(super) fn run() {
        main();
    }

    #[cfg(feature = "formats")]
    pub(super) fn run() {
        let pool = formats::pool();
        while let Some(req) = read_request_from_stdin() {
            let response = if req.requested_output_format() == WireFormat::Protobuf
                && req.protobuf_payload_opt().is_some()
            {
                do_test(&req)
            } else {
                formats::handle(&req, &pool)
            };
            write_response_to_stdout(&response);
        }
    }
}

#[cfg(feature = "registered-extensions")]
fn main() {
    extension_registry().install().unwrap();
    upstream::run();
}

#[cfg(test)]
mod extensions;
