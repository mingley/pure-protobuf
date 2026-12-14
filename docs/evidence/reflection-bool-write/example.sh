#!/usr/bin/env bash
# Execute the guide in a prepared consumer. Generate expected bytes independently.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -f probe/src/main.rs
mkdir -p probe/src/bin
example=probe/src/bin/bool_snapshot.rs
test ! -e "$example"
work=$(mktemp -d)
trap 'rm -f "$example" "$work"/*.bin; rmdir "$work"' EXIT
awk '/^```rust$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$example"
cat >> "$example" <<'RS'

fn main() {
    use prost::bytes::BufMut;
    use std::{env, fs, path::PathBuf};
    let fds = fs::read("cases.fds").unwrap();
    let pool = pbrs::DescriptorPool::from_file_descriptor_set(&fds).unwrap();
    let descriptor = pool.get_message("study.Samples").unwrap();
    for file in env::args_os().skip(1).map(PathBuf::from) {
        let stem = file.file_stem().unwrap().to_str().unwrap();
        let (n, pattern) = stem.split_once('-').unwrap();
        let flags: Vec<_> = (0..n.parse::<usize>().unwrap()).map(|i| match pattern {
            "false" => false,
            "true" => true,
            "alternating" => i % 2 == 0,
            _ => unreachable!(),
        }).collect();
        let want = fs::read(&file).unwrap();
        let mut out = vec![0xff; 259];
        write_flags(descriptor.clone(), &flags, &mut out).unwrap();
        assert_eq!(out, want);
        write_flags(descriptor.clone(), &[], &mut out).unwrap();
        assert!(out.is_empty());

        // Keep the protoc bytes as the reference. Add an unknown field and
        // insert a non-boolean before each of 17 flags, then test the clean input.
        let suffix = [0x50, 7];
        let last = if flags.len() == 17 { 17 } else { 0 };
        for skip in 0..=last {
            let mut message = DynamicMessage::parse_with(descriptor.clone(), &suffix).unwrap();
            for (i, &flag) in flags.iter().enumerate() {
                if flags.len() == 17 && i == skip {
                    message.push(5, Value::Int32(1));
                }
                message.push(5, Value::Bool(flag));
            }
            let expected = [want.as_slice(), &suffix].concat();
            assert_eq!(message.serialize().unwrap(), expected);
            assert_eq!(message.serialized_len(), expected.len());
            for split in 0..=expected.len() {
                let mut bytes = vec![0xff; expected.len()];
                let (a, b) = bytes.split_at_mut(split);
                message.encode(&mut a.chain_mut(b)).unwrap();
                assert_eq!(bytes, expected, "{stem}, skip {skip}, split {split}");
            }
        }
    }
}
RS
for n in 0 1 3 7 8 9 16 17 127 128 129 256; do
    for pattern in true false alternating; do
        awk -v n="$n" -v p="$pattern" 'BEGIN {
            for (i = 0; i < n; i++)
                print "flags:", p == "alternating" ? (i % 2 ? "false" : "true") : p
        }' | protoc --encode=study.Samples cases.proto > "$work/$n-$pattern.bin"
    done
done
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --offline --manifest-path probe/Cargo.toml --bin bool_snapshot -- "$work"/*.bin
