#!/usr/bin/env bash
# In the prepared consumer, compile the guide snippet and reuse the same vector.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -e probe/src/main.rs
# Include a singular MessageSet child so it can use the retained length.
sed '/repeated Set items = 1;/a\  optional Set single = 2;' \
    "$study/../reflection-child/child.proto" > single.proto
protoc single.proto --descriptor_set_out=single.fds
printf 'single { [nested.payload] { id: 42 } }\n' |
    protoc single.proto --encode=nested.Parent > single.wire
mkdir -p probe/src/bin
example=probe/src/bin/reuse.rs
test ! -e "$example"
trap 'rm -f "$example"' EXIT
awk '/^```rust$/{code=1; next} /^```$/{code=0} code' "$study/README.md" > "$example"
cat >> "$example" <<'RS'
fn main() {
    use pbrs::DescriptorPool;
    use std::sync::Arc;
    let mut buffer = vec![0xff];
    for (schema, name, path) in [
        ("cases.fds", "study.Samples", "payload-16384.bin"),
        ("cases.fds", "study.Samples", "nested.bin"),
        ("single.fds", "nested.Parent", "single.wire"),
    ] {
        let fds = std::fs::read(schema).unwrap();
        let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
        let desc = pool.get_message(name).unwrap();
        let wire = std::fs::read(path).unwrap();
        let value = DynamicMessage::parse_with_pool(desc, Some(pool), &wire).unwrap();
        if name == "nested.Parent" {
            let Some(pbrs::Value::Message(set)) = value.get_singular(2) else {
                panic!("expected a singular MessageSet");
            };
            assert!(set.has_extension(100));
        }
        assert_eq!(value.serialized_len(), wire.len());
        write_one(&value, &mut buffer).unwrap();
        assert_eq!(buffer, wire);
    }
}
RS
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --manifest-path probe/Cargo.toml --bin reuse
