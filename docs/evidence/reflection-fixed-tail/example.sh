#!/usr/bin/env bash
# Run in a prepared PK-18 consumer, using the code in the guide.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -e probe/src/main.rs
mkdir -p probe/src/bin
example=probe/src/bin/append_words.rs
test ! -e "$example"
trap 'rm -f "$example"' EXIT
awk '/^```rust$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$example"
cat >> "$example" <<'RS'
fn main() {
    use pbrs::{DescriptorPool, Serialize};
    let fds = std::fs::read("cases.fds").unwrap();
    let pool = DescriptorPool::from_file_descriptor_set(&fds).unwrap();
    let mut message = DynamicMessage::new(pool.get_message("study.Samples").unwrap());
    let words: Vec<_> = (0..9).collect();
    assert!(append_words(&mut message, 2, &words[..8]));
    for number in [1, 3, 7, 42] {
        assert!(!append_words(&mut message, number, &words));
    }
    assert!(append_words(&mut message, 2, &words[8..]));
    let wire = std::fs::read("words-9.bin").unwrap();
    assert_eq!(message.serialized_len(), 38);
    assert_eq!(message.serialize().unwrap(), wire);
    let mut buffer = [0; 38];
    message.encode(&mut buffer.as_mut_slice()).unwrap();
    assert_eq!(&buffer[..], &wire);
}
RS
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --manifest-path probe/Cargo.toml --bin append_words
