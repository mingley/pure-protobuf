# Short ASCII strings in generated Rust messages

For a generated `cases.Rpc` containing only `path="/v1/items"`, the
inline ASCII check reduced median process CPU for parse-and-drop from
40.51 to 35.79 ns. All eight paired comparisons improved. Parsing and
reading every field and payload byte went from 47.73 to 44.37 ns, with
seven of eight pairs improving. This 11-byte message was the owned-decode
loss to upb in the [v0.2.2 codec survey](../../benchmarks/release-v0.2.2.md#owned-message-codecs).

The generated Rust parser stores strings of up to 23 bytes inline.
An ASCII payload is valid UTF-8, so the parser can copy it directly after
`is_ascii()` succeeds. A high bit in any byte takes the existing UTF-8
validation path. The [generated-message regression test](../../../tests/string_arm.rs)
checks every fitting offset of 12 valid and malformed fragments at lengths
1 through 24. It compares admission with Rust's UTF-8 validator and
verifies exact serialization for all admitted inputs.

## Paired process CPU

Ratios divide candidate by baseline CPU time. A ratio below 1 used less
CPU. Parentheses show the number of faster pairs out of eight.

| Generated message and populated field | Parse and drop | Parse, read all and drop |
| --- | ---: | ---: |
| pbrs, 9-byte ASCII path `/v1/items` | 0.880 (8) | 0.928 (7) |
| pbrs, 3-byte ASCII path | 0.941 (7) | 0.955 (6) |
| pbrs, 23-byte ASCII path | 0.935 (8) | 0.956 (7) |
| pbrs, 9-byte UTF-8 path ending in `é` | 1.014 (3) | 1.003 (3) |
| pbrs, 23-byte UTF-8 path starting with `é` | 0.983 (5) | 1.012 (1) |
| pbrs, 24-byte ASCII path | 0.997 (6) | 1.011 (2) |
| pbrs, scalar-only RPC | 1.005 (2) | 1.000 (4) |
| pbrs, mixed RPC with nested fields, tags and a map | 1.004 (4) | 0.979 (7) |
| Prost 0.14.4, `/v1/items` control | 1.021 (3) | 0.989 (5) |

The baseline was `682ea2bec2e55385d9644e2d1e643af07dfd82d3`. Both binaries
used the same proof source, locked dependencies, default generated storage,
thin LTO, one codegen unit, Rust 1.100.0 and protoc 35.1. Each process
decoded the same borrowed slice into an owned result and dropped it in the
timed loop. Both codecs checked logical round trips and a field checksum
before timing. The six path fixtures also checked exact serialized bytes.
The driver verified each fixture's length, wire fingerprint and checksum
across all its runs.

The 288 processes ran on CPU 4 of a shared AMD EPYC 9V74 Linux 6.18.64
host. Each row had four baseline-first and four candidate-first pairs.
The driver shuffled rows within each block. Each process warmed up for
10% of a sample, then took three samples of 250,000 decodes each
(25,000 for the mixed message). The table uses the median of the paired
ratios between process means. The cgroup recorded zero additional CPU
throttling events. The unchanged Prost control moved by up to 2.1% in
paired median. This run measures codec CPU on one host. The current
gap to upb and end-to-end gRPC performance require separate measurements.

## Reproduce

Read the saved [process samples](samples.csv.gz) from the repository root
with Python 3.10 or newer. The command prints all paired medians, counts
and ranges.

```sh
evidence="$PWD/docs/evidence/inline-string-cpu-20261207"
python3 "$evidence/screen.py" "$evidence/samples.csv.gz"
cargo test --locked -p pbrs --test string_arm checked_string_matches_utf8_at_inline_boundaries
```

To rerun the comparison locally, use Linux, Rust 1.100.0 and protoc 35.1.
Build the same [probe](../../../tests/proof/codec_benchmark/src/main.rs)
twice at the original revision, applying the [runtime change](inline-ascii.patch)
between builds. Choose an idle allowed CPU. The example uses the last CPU
in the process affinity mask.

```sh
evidence="$PWD/docs/evidence/inline-string-cpu-20261207"
work=$(mktemp -d)
git worktree add --detach "$work/source" 682ea2bec2e55385d9644e2d1e643af07dfd82d3
proof="$work/source/tests/proof/codec_benchmark"
git cat-file blob 58e65d9b26509883016409d555de846eb9cdb17a > "$proof/src/main.rs"
export CARGO_TARGET_DIR="$work/target"
build() {
  cargo +1.100.0 build --locked --release --manifest-path "$proof/Cargo.toml"
}
build
cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$work/base"
git -C "$work/source" apply "$evidence/inline-ascii.patch"
build
cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$work/candidate"
cpu=$(python3 -c 'import os; print(max(os.sched_getaffinity(0)))')
python3 "$evidence/screen.py" "$work/samples.csv" --binaries "$work" --cpu "$cpu"
```
