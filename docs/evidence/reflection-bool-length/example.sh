#!/usr/bin/env bash
# Execute the guide in a prepared consumer. Generate expected bytes independently.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -f probe/src/main.rs
mkdir -p probe/src/bin
example=probe/src/bin/bool_limit.rs
test ! -e "$example"
work=$(mktemp -d)
trap 'rm -f "$example" "$work"/*.bin; rmdir "$work"' EXIT
awk '/^```rust$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$example"
cat >> "$example" <<'RS'

fn main() {
    use std::{env, fs, path::PathBuf};
    let fds = fs::read("cases.fds").unwrap();
    let pool = pbrs::DescriptorPool::from_file_descriptor_set(&fds).unwrap();
    let descriptor = pool.get_message("study.Samples").unwrap();
    for file in env::args_os().skip(1).map(PathBuf::from) {
        let stem = file.file_stem().unwrap().to_str().unwrap();
        let n = stem.parse::<usize>().unwrap();
        let flags: Vec<_> = (0..n).map(|i| i % 2 != 0).collect();
        let want = fs::read(&file).unwrap();
        let fits = |limit| encode_flags(descriptor.clone(), &flags, limit).unwrap();
        if !want.is_empty() {
            assert!(fits(want.len() - 1).is_none());
        }
        assert_eq!(fits(want.len()), Some(want));
    }
}
RS
for n in 0 1 7 8 9 16 17 127 128 129 256; do
    awk -v n="$n" 'BEGIN { for (i = 0; i < n; i++) print "flags:", i % 2 ? "true" : "false" }' |
        protoc --encode=study.Samples cases.proto > "$work/$n.bin"
done
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --offline --manifest-path probe/Cargo.toml --bin bool_limit -- "$work"/*.bin
