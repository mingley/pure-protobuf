// Single-threaded, outside all timing runs. Count WireOut payload slices,
// excluding allocator-internal moves and individual byte writes.
use pbrs::copy_counts::{copy_counts, reset_copy_counts};
use pbrs::{DescriptorPool, DynamicMessage, Serialize};
use std::{fs, sync::Arc};

fn main() {
    let fds = fs::read("cases.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    let desc = pool.get_message("study.Samples").unwrap();
    let mut paths: Vec<_> = fs::read_dir(".")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "bin"))
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 52);
    println!("case,operation,wire_bytes,emit_calls,emit_bytes");
    for path in paths {
        let wire = fs::read(&path).unwrap();
        let value =
            DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &wire).unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap();
        for operation in ["fresh", "reuse"] {
            let mut out = Vec::with_capacity(wire.len());
            reset_copy_counts();
            if operation == "fresh" {
                out = value.serialize().unwrap();
            } else {
                value.encode(&mut out).unwrap();
            }
            let counts = copy_counts();
            assert_eq!(out, wire);
            println!(
                "{name},{operation},{},{},{}",
                wire.len(),
                counts.emit_calls,
                counts.emit_bytes
            );
        }
    }
}
