// Use the Rust matcher and test body from the pinned Google release.
extern crate pbrs as protobuf;

use rust_out_shared::{unittest_proto3_rust_proto, unittest_rust_proto};

#[path = "../../vendor/google/rust/gtest_matchers_impl.rs"]
mod protobuf_gtest_matchers;

include!("../../vendor/google/rust-tests/shared/gtest_matchers_test.rs");
