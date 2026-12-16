# Reproduce the first reply trial

The [trial patch](first.patch) tests whether the native server should yield
before sending a lone first reply on a one-slot channel. After checking
for an immediate refill, it skips that optional yield only if the first
batch still has one message. Any previous flush disables the shortcut.
The remaining catch-up logic is unchanged. A paced producer can therefore
have its first unproductive yield on the second reply. Eight-slot channels
and wire streams follow the original policy. No production code is patched
by these commands.

## Build in isolation

Start at the repository root on Linux x86-64 with Python 3.11+, a C compiler,
Rust 1.100.0, protoc 35.1, both Git commits and the locked crates cached.
Use a fresh output directory outside the repository. Choose available CPUs
for the host. The build uses one Cargo job and both servers share one target.

```bash
set -euo pipefail
d=docs/evidence/rx-10r
out=$(mktemp -d)
python3 -B "$d/test_screen.py"
taskset -c 3 bash "$d/build.sh" "$out/bin"
```

The server sources come from `eaf949585894c93a9e59e15edda4955ecea49b23`.
The unmodified binary serves both native baseline launches and Tonic.
The trial binary gets only the patch above. Both use the same
`rpc-bench/Cargo.lock`, release profile with opt-level 2, 16 codegen units
and `lto=false` in Cargo. These build settings reduce screening cost.
Repeat promising changes under the stock release profile before adoption.

Every arm uses the same native Prost client from the
[RX-10o stock build](../rx-10o/) at
`525860a3da24bd3d6e6dfd247827aec976c593e3` with its standard release
profile. To reuse that exact client, prefix the build command with
`RX10R_CLIENT=/path/to/stock`. The script verifies its SHA-256.
Without this setting it builds the client separately from the pinned
sources. Passing `--prepare` after a fresh output path checks patch
applicability and builds the socket probe without compiling Rust.

## Run on an idle host

```bash
taskset -c 0-3 python3 -B "$d/screen.py" "$out/bin" --output "$out/closed.gz"
taskset -c 0-3 python3 -B "$d/screen.py" "$out/bin" --writes --output "$out/writes.gz"
taskset -c 0-3 python3 -B "$d/screen.py" "$out/bin" --fixed --output "$out/fixed.gz"
python3 -B "$d/screen.py" --report "$out/closed.gz"
python3 -B "$d/screen.py" --report "$out/writes.gz"
python3 -B "$d/screen.py" --report "$out/fixed.gz"
```

If a launch fails, the script stops with a partial capture. Keep it
and exclude that mode from comparisons. To reproduce the separate
fixed-rate repeat, use the same `--fixed` command with a fresh
`--output "$out/repeat-fixed.gz"` path. Use [check.py](check.py) to
inspect the two saved failures.

Each mode rotates four arms through four positions in each cell.
Each arm follows every other arm once within a cell. Every launch
uses fresh processes, two Tokio workers per process, one plaintext
loopback connection and up to eight concurrent RPCs. Both peers use
Prost, identity compression and deterministic 1 KiB noise bodies with seed
7. The fixture checks request and response content, four messages per RPC
and final status. Every offered RPC must finish successfully. Failures,
timeouts, queue overflows or incomplete samples invalidate the comparison.

| Per launch, at depths 1 and 8 | Burst | 10 ms between replies |
| --- | ---: | ---: |
| Closed loop | 2,048 RPCs | 64 RPCs |
| Socket probe, closed loop | 128 RPCs | 32 RPCs |
| Constant rate | 512 RPCs at 2,000/s | 32 RPCs at 100/s |

Use the median within-block ratio for each metric. Higher is better
for the arm named first. Compare both native baselines to check noise.
Throughput is completed successes divided by measured duration, including
drain. Fixed-rate runs match offered load. Check achieved rates before
interpreting the first-response and completion p99 values in µs.
The fixed-rate latencies include scheduling lag. The paced p99 for each
launch is the largest of 32 or second largest of 64 samples. These short
runs only screen for regressions.

The separate socket probe counts positive server socket writes, including
control frames, and nonempty HTTP/2 DATA frames per completed RPC.
`multiple` is the fraction of first nonempty DATA frames containing at
least two whole messages. The probe checks each stream's framing and
byte totals. Its timings are excluded from the latency comparison.
