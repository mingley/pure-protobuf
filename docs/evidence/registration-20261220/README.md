# Final response registration in the HTTP/2 client

[Cases and costs](cases.md) · [Raw summaries](samples.jsonl.gz) · [Checks and replay](checks.md) · [Test counts](tests.csv) · [Interoperability](interop.csv)

A custom `Waker` can run caller code when cloned. Cloning it while
holding the stream mutex lets a callback that uses the same connection
deadlock. The [regression](https://github.com/mingley/pure-protobuf/commit/dca271e6795af0841bcd87945b6dc733ccdb8be5)
checks both locks without blocking. Three probes [observed the held
mutex](red.txt) before the fix. A ready response and request admission
passed.

The [fix](https://github.com/mingley/pure-protobuf/commit/a2841fe7f559081aa1056f7f935ffb218e414952)
checks for final HEADERS or a terminal state first. A pending reader
with the same waker also needs just one lock and no clone. For a new or
migrating reader the client removes the previous registration, unlocks,
drops the old waker and clones the new one. This ordering keeps the old
task from receiving a notification during the clone. The counted stream
reference keeps the key live. The second lock acquisition resolves the
key again, rechecks the response and installs a waiter only if still
pending. An unused replacement drops after unlocking.

The [focused tests](focus.txt) deliver the only response or reset from
the clone itself, on both first use and migration. The same poll must
return the result. A remote CANCEL must preserve the stream ID and
reason. Repeating a pending poll on the same task uses one clone in total.

This path covers the final response head. Informational responses, push,
DATA, trailers, send capacity, drain and the connection driver still
need independent checks. In particular, `PendingDrainWakes::note_key`
uses the presence of `drain_task` to track retiring frames. A gap in
that registration could lose the notification.

## Fixed-peer experiment

Local dev-loop on a shared AMD EPYC 9V74, Linux x86-64, four CPUs of
quota, Rust 1.100.0, thin LTO and one codegen unit. The
[harness](load.py) starts a fresh Tonic 0.14.6 / Prost 0.14.4 server
from [06244643](https://github.com/mingley/pure-protobuf/commit/06244643ff29899f0a89cb8417359b8b3e1ee195)
for each arm. `before` and `repeat` run that exact native executable.
`tonic` uses its Tonic client. `after` runs the corrected native client.
Only `generated` uses the generated pbrs codec on the native clients.
All other arms use Prost.

The [interrupted run](interrupted.jsonl.gz) contains 14 four-arm groups
from before a machine restart. All 56 summaries passed the same per-run
checks. The tables use a fresh set of 80 groups from December 22 on the
same executable hashes. They exclude all earlier groups. When the
runner stopped again after 23 complete groups, we verified the group
contents, CPU masks and hashes before continuing with group 24 on the
same machine. No partial group contributes to a result.

Each process has two Tokio workers and two CPUs. Swap the pairs each
block. Shuffle cases and rotate the four client positions in balanced
order. Use one loopback connection, eight warmups and a 1.25 s window
per arm. Each four-arm group holds the exclusive benchmark lock. Check
the full noise reply, or the aggregate uploaded size for client streams.
The archive retains successful and failed counts, overflows and latency
summaries for each window. It omits individual latency samples.

| Case | Request and response body bytes | In flight | Schedule |
|---|---|---:|---|
| empty | 0 → 0 | 1 | Closed |
| unary, generated, tls | 1,024 → 1,024 | 8 | Closed |
| stream | 64 → 4 × 64 | 32 | Closed |
| upload | 8 × 1,024 → aggregate size | 8 | Closed |
| ping | 8 rounds of 1,024 → 1,024 | 8 | Closed |
| constant | 1,024 → 1,024 | 64 | 10,000/s |
| delayed | 0 → 2 × 64, 10 ms apart | 512 | 6,500/s |
| overload | 0 → 2 × 64, 10 ms apart | 512 | 25,000/s |

Use paired ratios and both identical controls to assess the extra lock.
Client CPU includes startup and warmup. Server CPU uses Linux process
ticks and excludes startup. Both divide by successful measured calls.
End-to-end latency includes generator lag. An offer rejected at the
client contributes to the drop count and has no successful latency.
A scheduled window needs every offer to succeed and maximum lag at
most 10% of median latency. Short windows on this host cannot qualify
a performance lead.

Separate [diagnostic CPU profiles](profiles.json.gz) contain run
summaries and folded stacks for `empty`, `unary` and `stream` on each
native executable. The client used [gperftools](https://github.com/gperftools/gperftools/commit/94fb7079614bcefff23be52b4988c2381a9c31bc)
at 500 Hz for 1.6 s with libgcc unwinding. Sample counts range from
148 to 513. Inlining and sparse samples preclude a direct estimate of
the lock cost.

## Results

Keep the change for correctness. The [paired results](cases.md#paired-ratios)
show no general speedup. In the seven closed workloads, throughput
relative to `before` ranged from 0.957× on uploads to 1.029× on server
streams. Upload and TLS throughput also trailed `repeat` at 0.930×
and 0.977×. Unary p99 was 1.080× `before`, worse in seven of eight
pairs, but 1.006× the identical repeat. Unary CPU per success was
1.067× and 0.953× respectively. A longer rerun should prioritize
upload, TLS and unary tails.

Against Tonic, the corrected client's paired median throughput ranged
from 1.061× to 1.751× in the closed cases. It lost individual blocks on
streaming, uploads and ping-pong. All 96 scheduled windows missed the
lag or delivery screen. The corrected client dropped 342 constant,
61 delayed and 39,120 overload offers. Overload p99 was 1.830× Tonic's
and delayed p99 was 1.021×. No dispatched RPC failed in this study.

## Reproduce

Run from a checkout containing this report. Keep the same CPU masks or
pass `--cpus` with two disjoint pairs. Set `PBRS_BENCH_LOCK` to the
shared lock path on a host with other workers.

```sh
set -eu
d=docs/evidence/registration-20261220
python3 -B "$d/report.py" | diff -u "$d/cases.md" -
out=$(mktemp -d)
export CARGO_TARGET_DIR="$out/build" CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
git worktree add --detach "$out/before" 06244643ff29899f0a89cb8417359b8b3e1ee195
git worktree add --detach "$out/after" a2841fe7f559081aa1056f7f935ffb218e414952
for side in before after; do
  (cd "$out/$side" && cargo build --locked --release --manifest-path rpc-bench/Cargo.toml)
  cp "$out/build/release/rpc-bench" "$out/$side.bin"
done
python3 -B "$d/load.py" "$out/before.bin" "$out/after.bin" "$out/results"
python3 -B "$d/report.py" "$out/results" --archive "$out/samples.jsonl.gz"
```

To render a diagnostic graph with Brendan Gregg's FlameGraph, select
one of the six entries.

```sh
python3 -c 'import gzip,json,sys
print(json.load(gzip.open(sys.argv[1]))["after-unary"]["folded"],end="")' \
  "$d/profiles.json.gz" | flamegraph.pl > "$out/after-unary.svg"
```
