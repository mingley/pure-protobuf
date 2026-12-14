#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -e probe/src/main.rs
mkdir -p probe/src/bin
example=probe/src/bin/append_message.rs
test ! -e "$example"
trap 'rm -f "$example"' EXIT
awk '/^```rust$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$example"
cat >> "$example" <<'RS'
fn main() {
    use pbrs::DescriptorPool;
    let fds = std::fs::read("cases.fds").unwrap();
    let pool = DescriptorPool::from_file_descriptor_set(&fds).unwrap();
    let desc = pool.get_message("study.Samples").unwrap();
    let mut output = Vec::with_capacity(4096);
    let start = output.as_ptr();
    for name in ["words", "double"] {
        let wire = std::fs::read(format!("{name}.bin")).unwrap();
        let message = DynamicMessage::parse_with(desc.clone(), &wire).unwrap();
        output.clear();
        output.extend([1, 2, 3]);
        assert_eq!(append_message(&message, &mut output).unwrap(), wire);
        assert_eq!(&output[..3], [1, 2, 3]);
        assert_eq!(output.as_ptr(), start);
    }
}
RS
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --locked --offline --release --manifest-path probe/Cargo.toml --bin append_message
