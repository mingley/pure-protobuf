# Request-scoped Rust kernel decode versus direct C upb

The pbrs 0.2.4 Rust kernel took **178.30 ns** of process CPU to create,
decode and drop a six-field scalar message. Direct C upb v35.1 took
**92.92 ns**. Across eight adjacent pairs the median pbrs/upb CPU ratio
was **1.931**, ranging from 1.802 to 2.081. C upb won every pair. A
1.5× pbrs speed target requires a ratio at or below 0.667, or about
62 ns per decode at the observed C median.

The [presence-buffer experiment](presence-reuse/README.md) identifies each of the four allocations in a fresh six-field message and reports the cost of reusing the six-byte buffer across requests.

The [field lookup comparison](dense-prefix/README.md) uses a 68-field schema
and the same public parse, read and drop operation in Rust, C/upb and C++.
It includes repeated occurrences of a late field, oneof replacement, sparse
controls and allocation counts.

| Request lifecycle | Median ns/decode | Range ns/decode |
| --- | ---: | ---: |
| Unmodified official Rust binding on the pure-Rust pbrs MiniTable kernel | 178.30 | 173.24–187.18 |
| Direct C upb on the same generated mini-descriptor | 92.92 | 83.81–99.26 |

[Raw CPU samples](samples.csv) · [Summary checks](summary.py) · [Kernel design](../../decisions/upb-kernel.md)

## Work performed

Both implementations used the same 23 bytes of `cases.Scalars`. The
fields were `id=7`, `seq=3`, `ok=true`, `status=STATUS_OK`,
`ts=1700000000` and `lat=1.5`. Protoc 35.1 produced the fixture from
the survey schema. The C table was built from `$+P)P/P.P+P P`, the
literal extracted from the checked-in Rust binding for this message.
Both tables were initialized once before timing.
[Schema](../../../proto/codec_cases.proto) · [Official generated binding](../../../tonic-bench/checked_v4/codec_cases.u.pb.rs)

The Rust loop calls the unmodified official binding's public
`Scalars::parse` with pbrs providing its runtime. This constructs the
owned Rust message and arena, reaches `src/runtime/decode.rs` through
`merge_from_bytes`, checks required fields, and drops the result before
the next iteration. The private inner parser is reached through its
production entry point. The C loop calls `upb_Arena_New`,
`upb_Message_New`, `upb_Decode` with `kUpb_DecodeOption_CheckRequired`,
and `upb_Arena_Free` for every request. Rust calls the C loop once per
sample. Its timed iterations execute entirely in C. Both loops make
the result observable to their compiler and check decode success. The
allocation counts and allocation strategies of the implementations may
differ. [Rust loop](probe.rs) · [C loop](peer.c)

Before and after timing, both kernels checked every typed field,
re-encoded the exact input bytes, and rejected a truncated fixed64
control. The run used one process on logical CPU 4 of a shared AMD
EPYC 9V74 host with Linux 6.18.64. Each kernel warmed up for 20,000
decodes. Each sample measured 600,000 complete decodes using
`CLOCK_PROCESS_CPUTIME_ID`. The first implementation alternated across
eight pairs. Timed work totaled 1.302 seconds of CPU. The CPU cgroup
recorded zero additional throttling events.

The pbrs package's embedded revision was
`9b3b3377510308e7a9838d18788765a36aaaaf6b`. The proof used its default
features, Rust 1.100.0, the default Cargo release profile and the saved
consumer lockfile. The C peer linked the existing release C archive
from upstream `protobuf 4.35.1-release`; its C objects identify GCC
14.2.0. This sample covers runtime-built MiniTables and the normal
request-scoped lifecycle. Parser-only costs, alternate C builds, arena
reuse, allocations, other message shapes, the native pbrs generator,
Prost, transport behavior and cross-host rankings require separate
measurements.

## Replay locally

The [arena changes](first-message/README.md) repeat the direct C comparison
for messages with multiple owners. The [C++ comparison](cpp/README.md)
times six typed reads as part of the request and records both the release
candidate and the linked Rust arena.

From the repository root, inspect the saved results with Python 3.10 or
newer. The replay consumes a frozen pbrs crate archive, the upstream C
archive and its matching registry headers. It compiles the two small
loop bodies, verifies fixture/source identities and tests both kernels
before collecting a sample. Use an idle allowed CPU on Linux.

```sh
evidence="$PWD/docs/evidence/kernel-upb-lifecycle-20261207"
python3 "$evidence/summary.py" "$evidence/samples.csv"
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
cargo +1.100.0 build --locked --release --manifest-path tonic-bench/Cargo.toml -p protobuf@4.35.1-release
carchive=$(find "$CARGO_TARGET_DIR/release/build" -name liblibupb.a -print -quit)
crate=/path/to/pbrs-0.2.4.crate
cpu=$(python3 -c 'import os; print(max(os.sched_getaffinity(0)))')
bash "$evidence/replay.sh" "$PWD" "$crate" "$carchive" "$work/source" "$cpu"
```

Use `verify` in place of the CPU number to run the semantic checks alone.
For a custom registry layout, set `UPB_HEADERS` to the `libupb` directory
inside upstream `protobuf-4.35.1-release`. The captured SHA-256 values
are listed below. Locally rebuilt native binaries can have different hashes.

| Artifact | SHA-256 |
| --- | --- |
| Frozen pbrs 0.2.4 package | `d48cac237f805fc5a0e54e161683b225c39805491d75c22fdfc083f5073cf5ba` |
| Official release C archive | `428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d` |
| Measured executable | `feb95c5e41a613f5b1998bc880f00373c5bac5887d9f7cc9c2f40d9ed5830255` |
| Protoc fixture | `0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6` |

[Construction, decoding and allocation breakdown](stages/README.md) compares
the frozen package and later kernel source with the same C upb archive.
