//! Inspect the existing public table-wide flag for trusted generated descriptors.
use protobuf::runtime::build_mini_table;
use std::io::{self, BufRead};

fn main() {
    for line in io::stdin().lock().lines() {
        let descriptor = Box::leak(line.expect("read descriptor").into_boxed_str());
        // SAFETY: protoc produced the descriptor. Its fresh, unlinked table
        // belongs exclusively to this probe and is freed after inspection.
        let table = unsafe { Box::from_raw(build_mini_table(descriptor).0.cast_mut()) };
        let policy = if table.enforce_utf8 { "VERIFY" } else { "NONE" };
        println!("{policy}");
    }
}
