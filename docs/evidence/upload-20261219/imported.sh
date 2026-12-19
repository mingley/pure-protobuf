#!/usr/bin/env bash
# Run from the repository root with protoc 35.1.
set -euo pipefail
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
mkdir "$out/host" "$out/import"
printf 'host\n1\nextension_policy.proto\n' > "$out/crate_mapping.txt"
opts=experimental-codegen=enabled,kernel=upb
protoc -Itests/rust_out_conformance/proto --rust_out="$out/host" \
    --rust_opt="$opts" extension_policy.proto
protoc -Itests/rust_out_conformance/proto --rust_out="$out/import" \
    --rust_opt="$opts,crate_mapping=$out/crate_mapping.txt" imported_extension.proto
rustc --edition=2024 scripts/prepare-rust-out.rs -o "$out/prepare"
"$out/prepare" "$out/host" "$out/import"

cargo build --locked -p pbrs --lib --no-default-features --features reflect,rust-out-extensions \
    --message-format=json-render-diagnostics > "$out/cargo.jsonl"
cat > "$out/consumer.rs" <<'RS'
#[path = "import/generated.rs"]
mod generated;
use protobuf::prelude::*;

fn main() {
    let root = &generated::__unstable::IMPORTED_EXTENSION_DESCRIPTOR_INFO;
    let mut registry = protobuf::RustOutUtf8Extensions::default();
    let pool = protobuf::DescriptorPool::from_rust_out(&[root]).unwrap();
    assert_eq!(registry.register_from_pool::<host::host::Child>(&pool), Ok(2));
    assert_eq!(registry.register_from_pool::<host::Host>(&pool), Ok(0));
    drop(pool);
    registry.install().unwrap();

    // The same field number is a verified string, bytes and an unknown
    // extension respectively. Registration is specific to a generated type.
    let mut wire = Vec::new();
    protobuf::rt::encode_len_field(&mut wire, 103, &[255]);
    assert!(host::host::Child::parse(&wire).is_err());
    assert_eq!(host::Host::parse(&wire).unwrap().serialize().unwrap(), wire);
    assert_eq!(second::host::Child::parse(&wire).unwrap().serialize().unwrap(), wire);
}
RS
python3 - "$out" <<'PY'
import json
from pathlib import Path
from subprocess import run
import sys

out = Path(sys.argv[1])
libs = [Path(name) for msg in map(json.loads, (out / "cargo.jsonl").read_text().splitlines())
        if msg["reason"] == "compiler-artifact" for name in msg["filenames"]
        if name.endswith((".rlib", ".so", ".dylib", ".dll"))]
pbrs, = [lib for lib in libs if lib.name == "libpbrs.rlib" or lib.name.startswith("libpbrs-")]
base = ["rustc", "--edition=2021", "--extern", f"protobuf={pbrs}",
        *sorted({f"-Ldependency={lib.parent}" for lib in libs})]
args = []
for name in ("host", "second"):
    rlib = out / f"lib{name}.rlib"
    run([*base, "--crate-name", name, "--crate-type", "rlib", out / "host/generated.rs",
         "-o", rlib], check=True)
    args.extend(["--extern", f"{name}={rlib}"])
run([*base, *args, out / "consumer.rs", "-o", out / "consumer"], check=True)
run([out / "consumer"], check=True)
PY
