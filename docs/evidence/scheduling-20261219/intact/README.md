# Rejoining a queued prefix

[All cells](cases.md) · [Zero-filled](zero.csv) · [Noise](noise.csv) ·
[Fixed-client throughput](fixed.csv) · [Patch](intact.patch)

The trial reduced median bytes appended from 144.3 MB to 31.0 MB for
zeros and 135.7 MB to 29.3 MB for verified noise. Tonic used 1.05 MB
and 1.18 MB. With counters off, server throughput rose 10.3% with
the fixed native client and 5.9% with Tonic. The native client used
17.2% less CPU. Tonic first-response p50 rose 0.3%. Only eight of the
twelve Tonic blocks gained throughput. These results cover large replies
on d8cc6f77. The [repeat with newer wakeups](repeat/) lost all four
128 KiB comparisons. Both versions stay disabled.

The [original experiment](../../recovered-comparison-20261219/) waited
for enough capacity to submit a whole message. This version sends the
available prefix immediately. When the next grant covers the remainder,
the server can substitute the original contiguous payload if the first
frame is still intact at the queue tail. It checks the stream, length,
address and end flag. The writer owns the original buffer throughout.
An advanced prefix or a partial second grant takes the ordinary path.
HTTP/2 frame and window limits still apply.

The 8f99002b build passed 1,086 library tests and strict all-feature
library Clippy. Six focused tests cover wakeup, cancellation, owner
release, identity and progress with partial credit. Rejoining changes
later queue and frame boundaries. The earlier [queue observation](../rejoin/)
counts potential matches in an unchanged run. It cannot predict how
many bytes a different sequence of frames will copy.

## Method

`before` is d8cc6f77 and `native` is the same source with only this patch.
Prost 0.14.4, Tonic 0.14.6, two workers per endpoint on separate CPU
pairs, one plaintext connection, identity encoding and four calls in
flight. Each call requests 64 replies of 128 KiB. The counter run uses
one [fixed client](https://github.com/mingley/pure-protobuf/commit/8b9cd665556cab53712d79c20551779702a84075)
with 36 calls per block and no warmup. Six blocks rotate the three
servers. Each cell accounts for 302,008,320 payload bytes plus any
split five-byte prefixes appended to the reassembly buffer. Internal
copies when that buffer grows are outside the counter.

For throughput, [fixed.py](../../recovered-comparison-20261219/fixed.py)
issues 24 warmups and 432 measured calls per cell, with zero-filled
payloads and counters disabled. Both clients come from the unmodified
binary. Each sees every permutation of the three servers at both CPU
placements. Ratios and changes use the median of within-block comparisons
to `before` for the same client. CPU includes warmup. First and end
latency report p50. Each cell has too few calls for tail claims.

| Frozen executable | SHA-256 |
| --- | --- |
| d8cc6f77 | `ff15c4ad617c2c854dbc5c36b907357c50bdfdc0fe4995f0600ef390eac0a0be` |
| 8f99002b | `2f19515eed59b5fc71566e513e98f6a9d54b2a074b5cd833fa42a691d663f48d` |
| 8b9cd665 counters | `e600f23f12ff1c797c1af9db1b0a3cf56c0e4bdcb221ff36ac42264a9c9c3a89` |

## Replay

Use a new `run` directory and the [build function](../../../benchmarks/running.md#grpc).
Run each measurement on an otherwise idle host.

```bash
d="$PWD/docs/evidence/scheduling-20261219/intact"
base=d8cc6f77c91c7b6f93bbe11356d5a727e0c28da2
build_rpc "$base" before
build_rpc 8b9cd665556cab53712d79c20551779702a84075 copy --features copy-counts
git worktree add --detach "$run/src-intact" "$base"
git -C "$run/src-intact" apply "$d/intact.patch"
cargo build --locked --release --manifest-path "$run/src-intact/rpc-bench/Cargo.toml" \
  --target-dir "$run/target-intact"
cp "$run/target-intact/release/rpc-bench" "$run/intact"
for mode in zero noise; do
  opts=()
  if [[ $mode == noise ]]; then opts+=(--noise); fi
  python3 -B bench/rpc.py "$run/intact" "$run/$mode" --before "$run/before" \
    --cpus 1,2 3,4 --blocks 6 --copy-client "$run/copy" --first-response \
    --bytes 131072 --replies 64 --in-flight 4 --calls 36 "${opts[@]}"
done
python3 -B docs/evidence/recovered-comparison-20261219/fixed.py \
  "$run/before" "$run/intact" "$run/fixed"
for mode in zero noise fixed; do cp "$run/$mode/samples.csv" "$run/$mode.csv"; done
python3 -B "$d/report.py" "$run"
```
