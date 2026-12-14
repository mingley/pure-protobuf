#!/usr/bin/env bash
# Run inside a prepared PK-18 consumer. Test the Rust code printed in this guide.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -f probe/src/main.rs
mkdir -p probe/src/bin
example=probe/src/bin/fixed_slice.rs
test ! -e "$example"
trap 'rm -f "$example"' EXIT
awk '/^```rust$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$example"
cat >> "$example" <<'RS'
fn main() {
    use pbrs::DescriptorPool;
    use std::sync::Arc;
    let fds = std::fs::read("cases.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    for case in ["empty", "one", "words-1", "words", "double", "child-words", "mixed"] {
        let desc = pool.get_message("study.Samples").unwrap();
        let wire = std::fs::read(format!("{case}.bin")).unwrap();
        let value = DynamicMessage::parse_with_pool(desc, Some(pool.clone()), &wire).unwrap();
        let n = wire.len();
        let mut storage = vec![0xa5; n + 1];
        if n > 0 {
            assert!(write_if_fits(&value, &mut storage[..n - 1]).unwrap().is_none());
            assert!(storage.iter().all(|&b| b == 0xa5));
        }
        assert_eq!(write_if_fits(&value, &mut storage[..n]).unwrap(), Some(wire.as_slice()));
        storage.fill(0xa5);
        assert_eq!(write_if_fits(&value, &mut storage).unwrap(), Some(wire.as_slice()));
        assert_eq!(storage[n], 0xa5);
    }
}
RS
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --manifest-path probe/Cargo.toml --bin fixed_slice
