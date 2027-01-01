//! Random schemas and input through every engine, compared with reflection.
//! See `src/kernel/tests/fuzz.rs`.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| protobuf::kernel::tests::fuzz::parse(data));
