//! Google's shared suites and the cases in `v4_parity/cases`, one module each.
#![allow(unused, clippy::all)]

mod protos {
    pub use v4_parity::*;
    pub mod protobuf_gtest_matchers {
        include!("../../../vendor/google/rust/gtest_matchers_impl.rs");
    }
}

#[path = "../../target.rs"]
mod target;

include!(concat!(env!("OUT_DIR"), "/suites.rs"));
