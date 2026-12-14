#!/usr/bin/env bash
# Run the guide against a prepared, locked consumer without modifying the crate.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -f probe/src/main.rs
mkdir -p probe/src/bin
example=probe/src/bin/reencode.rs
test ! -e "$example"
work=$(mktemp -d)
trap 'rm -f "$example" "$work"/{fields.proto,fields.fds,Packed,Expanded}; rmdir "$work"' EXIT
awk '/^```proto$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$work/fields.proto"
protoc -I "$work" --descriptor_set_out="$work/fields.fds" fields.proto
for name in Packed Expanded; do
    echo 'words: [0, 1, 2, 3, 4, 5, 6, 7, 4294967295]' |
        protoc -I "$work" --encode="example.$name" fields.proto > "$work/$name"
done
awk '/^```rust$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$example"
cat >> "$example" <<'RS'

fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{fs, path::PathBuf};
    let dir = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let pool = pbrs::DescriptorPool::from_file_descriptor_set(&fs::read(dir.join("fields.fds"))?)?;
    let packed = fs::read(dir.join("Packed"))?;
    let expanded = fs::read(dir.join("Expanded"))?;
    assert_eq!((packed.len(), expanded.len()), (39, 54));
    for (name, want) in [("example.Packed", &packed), ("example.Expanded", &expanded)] {
        let descriptor = pool.get_message(name).unwrap();
        for input in [&packed, &expanded] {
            assert_eq!(reencode(descriptor.clone(), input)?.as_slice(), want.as_slice());
        }
    }
    Ok(())
}
RS
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --offline --manifest-path probe/Cargo.toml --bin reencode -- "$work"
