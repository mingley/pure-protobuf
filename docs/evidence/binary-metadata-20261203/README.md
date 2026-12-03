# Binary metadata allocation cost

The release-mode probe calls the public `Metadata::set_bin` API on a populated
map 1,000 times with a preallocated input. The table gives allocator calls and
requested bytes per replacement on x86-64 Linux, Rust 1.100.0. The baseline is
`89e8a623`. The candidate transfers the encoded string into the HTTP header.
Both variants validate header bytes. Empty input provides a control.

| Input bytes | Baseline calls | Candidate calls | Baseline bytes | Candidate bytes |
|---:|---:|---:|---:|---:|
| 0 | 1 | 1 | 10 | 10 |
| 16 | 3 | 2 | 54 | 32 |
| 256 | 3 | 2 | 694 | 352 |
| 4096 | 3 | 2 | 10934 | 5472 |

The counted operation excludes payload construction and map setup. End-to-end
throughput, latency, CPU cost and the Tonic comparison need separate RPC runs.

From the candidate checkout, run the same probe against the two sources:

```sh
root=$(pwd)
work=$(mktemp -d)
git worktree add --detach "$work/base" 89e8a623
for src in "$work/base" "$root"; do
  mkdir -p "$work/probe/src"
  cp "$root/docs/evidence/binary-metadata-20261203/probe.rs" "$work/probe/src/main.rs"
  cp "$src/Cargo.lock" "$work/probe/Cargo.lock"
  cat > "$work/probe/Cargo.toml" <<MANIFEST
[package]
name = "binary-metadata-probe"
version = "0.1.0"
edition = "2024"
[dependencies]
pbrs-grpc = { path = "$src/pbrs-grpc" }
MANIFEST
  cargo +1.100.0 run --release --manifest-path "$work/probe/Cargo.toml"
done
git worktree remove "$work/base"
```

## Padded peer values

To reproduce the receive-side check, use the two-build procedure above with
baseline `a9d43879` and append `-- decode` to the Cargo command. Across
1,000 public `get_bin` calls on the same host, `AQ==` and `AQI=` went from
2,000 allocator calls to 1,000 each. The unpadded controls `AQ`, `AQI`
and `AQID` stayed at 1,000. The probe seeds the encoded text before counting.
The wire test `custom_metadata_joined_by_http_intermediary` covers padded
input through a native server.
