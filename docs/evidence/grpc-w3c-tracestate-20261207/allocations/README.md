# W3C extraction allocation counts

The same external Rust caller invoked `W3CPropagator::extract` on an ordered,
prebuilt carrier. It verified the remote flag, trace and span identifiers,
sampling flag and normalized tracestate before counting heap requests.

| Single tracestate field | Baseline requests | Candidate requests | Baseline requested bytes | Candidate requested bytes |
| --- | ---: | ---: | ---: | ---: |
| Absent | 1 | 1 | 112 | 112 |
| 1 member | 6 | 5 | 312 | 324 |
| 3 members | 14 | 9 | 328 | 332 |
| 16 members | 68 | 37 | 1608 | 1548 |
| 32 members | 133 | 70 | 3336 | 3180 |

The new extractor made fewer heap requests on all four populated controls.
The one- and three-member cases requested 12 and 4 additional bytes
respectively. The ordered carrier allocates a vector of string references
when `get_all` finds a field. This cost is included. The absent case retained
its request count and size.

With three separate one-member fields, the baseline returned only `v0=x0`
(6 requests, 312 bytes) and the candidate returned `v0=x0,v1=x1,v2=x2`
(9 requests, 364 bytes). This case exercises the added behavior.

The [caller](meter.rs) constructs each fixture once, warms 64 invocations and
then counts system allocator requests from 256 and 512 extract-and-drop
iterations without concurrency. The 512 totals exactly doubled the 256 totals
in every case, and two independent launches produced identical raw output
for each revision. The tab-separated captures contain case, repetition count,
total requests, total requested bytes and verified returned state. The last
column is omitted when the returned state is empty.
[Baseline capture](before.tsv) · [Candidate capture](after.tsv)

Counts include allocation and reallocation, with the full new size charged
on each reallocation. This source-level screen captures the current-thread
context setup and the carrier together with extraction. It provides no wire,
latency, CPU, peak memory or allocation counts for a whole RPC.

## Identities and replay

The Linux x86-64 capture used Rust 1.100.0, `pbrs-grpc`'s `otel` feature and
OpenTelemetry Rust 0.31.0. The caller used `opt-level=3` and the native
libraries used the development profile. The baseline library at
`dc947413d2452968ac7ba366395cb272f5927753` had SHA-256
`fcea2236b8f8010c3e1a481638e7ee9894fc62ba5b6d4bc8f411f20e811eb3e8`.
The candidate library had SHA-256
`12e47e51a6339c44e14e7876fb464611f8563d59cfd4dcfc8ceb4282ddef7ae0`;
its `pbrs-grpc/src/otel/trace.rs` digest was
`b28b9d7ab1c6e28405ea3c322734a879c1c67b1863c7650820723bee07d158e9`.

To run the caller with Cargo, set `repo` to an absolute checkout path, `arm`
to `before` or `after`, and `fixture` to this evidence directory. Run once
per revision. Use the repository toolchain and protoc prerequisites. Allocation
sizes can differ by platform, toolchain and dependency profile.

```sh
work=$(mktemp -d)
mkdir "$work/src"
cp "$fixture/meter.rs" "$work/src/main.rs"
cp "$repo/Cargo.lock" "$work/Cargo.lock"
cat > "$work/Cargo.toml" <<EOF_TOML
[workspace]
[package]
name = "trace-state-meter"
version = "0.0.0"
edition = "2024"
[dependencies]
pbrs-grpc = { path = "$repo/pbrs-grpc", features = ["otel"] }
opentelemetry = { version = "=0.31.0", default-features = false, features = ["trace", "metrics"] }
[profile.dev]
debug = 0
incremental = false
[profile.dev.package.trace-state-meter]
opt-level = 3
EOF_TOML
cargo tree --manifest-path "$work/Cargo.toml" --depth 0 > /dev/null
cargo run --locked --quiet --manifest-path "$work/Cargo.toml" -- "$arm"
```
