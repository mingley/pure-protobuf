# Smaller read reservations saved bytes but raised plaintext p99

**Hold the change.** At 128 in flight, plaintext stream throughput rose
7.31% by paired median, but p99 rose in all four pairs. One-at-a-time
plaintext p99 rose in three. TLS varied. Recheck at a common offered
rate and a fixed p99 limit before selecting a buffer policy.

[The decoder replay](../README.md) explains why an incomplete frame
might fit in the existing allocation. We tried [this patch](spare.patch)
in a disposable server build, compared with the unchanged server at
[d8f0a51](https://github.com/mingley/pure-protobuf/commit/d8f0a519b3af1a8c4a562b32174e43b3f458f1cc).
Only the incomplete-read reserve changed. **The production server still
uses the original policy.** This comparison has no Tonic arm.

## Loopback streaming

Original → trial medians. Paired change is the median of four within-pair
rate ratios minus one. Independent medians can move in the opposite
direction. Counts and requested bytes come from a separate allocator pass.

| Transport and load | Calls/s | Paired change | Faster | p50 µs | p99 µs | CPU µs/call | Allocations/call | Bytes/call |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c pingpong | 45,110 → 44,662 | +3.56% | 3/4 | 19.2 → 19.0 | 54.0 → 64.5 | 10.192 → 10.130 | 1.000 → 1.000 | 126.0 → 59.0 |
| h2c saturated | 566,720 → 609,609 | +7.31% | 3/4 | 209.0 → 200.2 | 385.6 → 477.8 | 1.760 → 1.632 | 1.000 → 1.000 | 132.0 → 121.0 |
| tls pingpong | 38,198 → 39,598 | +4.51% | 2/4 | 20.6 → 20.9 | 73.3 → 73.7 | 11.937 → 11.845 | 3.000 → 3.000 | 283.0 → 217.0 |
| tls saturated | 540,753 → 556,629 | +2.50% | 3/4 | 225.4 → 224.3 | 451.5 → 416.1 | 1.836 → 1.796 | 1.250 → 1.250 | 271.0 → 260.0 |

On December 16, 2026 the pinned SX load generator completed **19,384,023
timed exchanges** without reported errors. The additional eight allocation
windows reported no errors. [All 40 rows](.) include the actual rates,
tail latency, server CPU, high-water memory and load generator CPU.
For instance see the first [original](time-1-base.jsonl) and
[trial](time-1-spare.jsonl) runs. The raw timing rows cover four
repetitions in AB, BA, BA, AB order. Original ran first for allocations.
No window showed cgroup throttling.

Linux x86-64, shared AMD EPYC 9V74, Rust 1.100.0 release, fat LTO,
one codegen unit, CPU 0 server, logical CPUs 1–3 for load, one second
of warmup and two measured seconds per window. Pingpong uses one thread
and one call in flight. Saturation uses four threads on 16 connections
with depth eight. CPU affinity does not guarantee isolated physical
cores. This short test uses the SX Small fixture and measures latency
at each build's achieved rate. It cannot qualify the full SX grid.

## Replay

From the repository root with Python 3.11 or newer.

```sh
d=docs/evidence/sx-frame-growth/reserve/live
python3 -B "$d/check.py" | diff -u "$d/table.md" -
```

To rebuild, set `SX_GRPC_DIR` to the [pinned SX checkout](../../../../../bench/sx/README.md#compare-the-rust-codecs)
and use the [server prerequisites](../../../../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-servers).
Use a free port 50051. [Binary hashes](pins.sha256) identify the
measured builds. The load generator and counter were reused from
earlier local SX tests.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=1
d=$PWD/docs/evidence/sx-frame-growth/reserve/live
tmp=$(mktemp -d)
export CARGO_TARGET_DIR="$tmp/target" GRPC_BENCH_ROOT="$tmp/run"
mkdir -p "$GRPC_BENCH_ROOT/bin"
(cd "$SX_GRPC_DIR" && sha256sum -c "$d/../../../../../bench/sx/fixtures.sha256")
cargo build --locked --release --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p loadgen
cp "$CARGO_TARGET_DIR/release/loadgen" "$GRPC_BENCH_ROOT/bin/"
cc -O2 -shared -fPIC -o "$GRPC_BENCH_ROOT/bin/alloc-count.so" "$SX_GRPC_DIR/call/alloc/count.c"
git worktree add --detach "$tmp/src" d8f0a51
(
    cd "$tmp/src"
    for role in base spare; do
        if [[ $role == spare ]]; then git apply "$d/spare.patch"; fi
        cargo build --locked --release --manifest-path bench/sx/server/Cargo.toml
        cp "$CARGO_TARGET_DIR/release/server-pbrs" "$GRPC_BENCH_ROOT/bin/$role"
    done
    git apply -R "$d/spare.patch"
)
git worktree remove "$tmp/src"
export CORES=1 IMPLS=pbrs CLIENTS=loadgen KINDS=stream LOADS="pingpong saturated" TRANSPORTS="h2c tls" CONNS=16 DEPTH=8 LOADGEN_THREADS=4 LOADGEN_CPUS=1-3 WARMUP=1 MEASURE=2 ALLOC_MEASURE=2
for spec in 'time 1 base spare' 'time 2 spare base' 'time 3 spare base' 'time 4 base spare' 'alloc 1 base spare'; do
    read -r pass rep first second <<< "$spec"
    for role in "$first" "$second"; do
        prefix="$GRPC_BENCH_ROOT/$pass-$rep-$role"
        test ! -e "$prefix.jsonl"
        cp "$GRPC_BENCH_ROOT/bin/$role" "$GRPC_BENCH_ROOT/bin/server-pbrs"
        cat /sys/fs/cgroup/cpu.stat > "$prefix.pre"
        PASSES="$pass" REPS="$rep" bash bench/sx/server/run.sh "$prefix.jsonl" > "$prefix.log" 2>&1 || { tail -12 "$prefix.log";exit 1; }
        cat /sys/fs/cgroup/cpu.stat > "$prefix.post"
        date -u;wc -l "$prefix.jsonl"
    done
done
python3 -B "$d/check.py" "$GRPC_BENCH_ROOT"
```
