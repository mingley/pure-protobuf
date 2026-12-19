#![expect(
    clippy::unused_io_amount,
    reason = "include the pinned Google driver unchanged"
)]

// Compile Google's original Rust testee with its generated message modules.
include!(concat!(env!("OUT_DIR"), "/modules.rs"));
#[cfg(not(any(feature = "formats", feature = "embedded-extensions")))]
include!("../../../third_party/protobuf/conformance/conformance_rust.rs");

// The formats adapter reuses the upstream framing functions and binary
// handler. Stock and registration-only builds both run Google's main.
#[cfg(feature = "formats")]
mod formats;

#[cfg(any(feature = "formats", feature = "embedded-extensions"))]
#[allow(
    dead_code,
    reason = "the formats adapter uses the upstream framing and binary handler"
)]
mod upstream {
    use super::*;
    include!("../../../third_party/protobuf/conformance/conformance_rust.rs");

    // Match the six generated hosts accepted by the upstream binary handler.
    // Only the embedded schemas supply tag numbers and validation policy.
    #[cfg(feature = "embedded-extensions")]
    pub(super) fn register(registry: &mut protobuf::RustOutUtf8Extensions) {
        let pool = protobuf::DescriptorPool::from_rust_out(SCHEMA_FILES).unwrap();
        registry
            .register_from_pool::<TestAllTypesProto2>(&pool)
            .unwrap();
        registry
            .register_from_pool::<TestAllTypesProto3>(&pool)
            .unwrap();
        registry
            .register_from_pool::<EditionsTestAllTypesProto2>(&pool)
            .unwrap();
        registry
            .register_from_pool::<EditionsTestAllTypesProto3>(&pool)
            .unwrap();
        registry
            .register_from_pool::<TestAllTypesEdition2023>(&pool)
            .unwrap();
        registry
            .register_from_pool::<TestAllTypesEditionUnstable>(&pool)
            .unwrap();
    }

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

#[cfg(any(feature = "formats", feature = "embedded-extensions"))]
fn main() {
    #[cfg(feature = "embedded-extensions")]
    {
        let mut registry = protobuf::RustOutUtf8Extensions::default();
        upstream::register(&mut registry);
        registry.install().unwrap();
    }
    upstream::run();
}

#[cfg(test)]
mod extensions;
