//! Random changes of messages, compared with plain Rust values.
//! See `src/kernel/tests/fuzz.rs`.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| protobuf::kernel::tests::fuzz::edit(data));
